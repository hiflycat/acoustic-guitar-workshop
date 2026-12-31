//! Metric spelling. Only the printed part is quantized. A pinch or a strum
//! has one attack, even when the player sounds its strings at different times.

use super::Mode;
use crate::chart::{Chart, TUNING, parts};
use crate::plan::{Frets, Plan};
use anyhow::{Context, Result, ensure};
use std::cmp::Reverse;
use std::collections::BTreeMap;

pub(super) const Q: usize = 16; // ticks in a quarter note
pub(super) const LEAD: usize = 0;
pub(super) const BACKING: usize = 1;

#[derive(Debug)]
pub(super) struct Hit {
    start: f64, // fractional beats, before quantization
    end: f64,
    pub frets: Frets,
    pub art: String,
}

impl Hit {
    pub fn midi(&self) -> i32 {
        let (string, fret) = self.frets[0];
        TUNING[string] + fret
    }

    pub fn double_digit(&self) -> bool {
        self.frets.iter().any(|&(_, fret)| fret > 9)
    }
}

#[derive(Debug)]
pub(super) struct Mark<'a> {
    pub tick: usize,
    pub dur: usize,
    pub base: usize,
    pub hit: Option<&'a Hit>,
    pub tied: bool,
}

impl Mark<'_> {
    pub fn whole_rest(&self) -> bool {
        self.hit.is_none() && self.base == 64
    }

    pub fn flags(&self) -> usize {
        Q.ilog2().saturating_sub(self.base.ilog2()) as usize
    }

    pub fn dotted(&self) -> bool {
        self.dur != self.base && !self.whole_rest()
    }
}

pub(super) struct Measure<'a> {
    pub start: usize,
    pub end: usize,
    pub number: usize,
    pub parts: [Vec<Mark<'a>>; 2],
    pub changes: Vec<usize>,
}

pub(super) fn performance(chart: &Chart, plan: &Plan) -> Result<[Vec<Hit>; 2]> {
    let beats = &chart.beats;
    ensure!(!beats.is_empty(), "编配中没有节拍。");
    ensure!(
        chart.melody.len() == plan.lead.len(),
        "旋律音符与演奏数量不一致。"
    );
    let beat = |t: f64| {
        let i = beats.partition_point(|b| b.t <= t).saturating_sub(1);
        let start = beats[i].t;
        let end = beats.get(i + 1).map_or(chart.duration, |b| b.t);
        i as f64 + ((t - start) / (end - start)).clamp(0., 1.)
    };
    // Follow source onsets but use the player's actual pitch and fingering.
    let mut lead = Vec::with_capacity(plan.lead.len());
    for (m, p) in chart.melody.iter().zip(&plan.lead) {
        lead.push(Hit {
            start: beat(m.t),
            end: beat(m.end),
            frets: vec![(p.string, p.midi - TUNING[p.string])],
            art: p.art.clone(),
        });
    }
    let mut backing = BTreeMap::new();
    for p in plan.backing.iter().filter(|p| p.kind == 'p') {
        ensure!(p.slot >= 0, "伴奏缺少节拍位置。");
        let end = beat(p.stop);
        let h = backing.entry(p.slot).or_insert_with(|| Hit {
            start: f64::from(p.slot) / 4.,
            end,
            frets: vec![],
            art: String::new(),
        });
        ensure!(
            !h.frets.iter().any(|&(s, _)| s == p.string),
            "同一根弦上有两个同时拨奏的音。"
        );
        h.frets.push((p.string, p.midi - TUNING[p.string]));
        h.end = h.end.max(end);
    }
    for b in &plan.brushes {
        ensure!(
            b.slot >= 0 && !b.frets.is_empty(),
            "扫弦缺少节拍位置或弦号。"
        );
        let h = Hit {
            start: f64::from(b.slot) / 4.,
            end: beat(b.end),
            frets: b.frets.clone(),
            art: ["D", "d", "u"]
                .get(b.mode)
                .context("扫弦方向有误。")?
                .to_string(),
        };
        ensure!(
            backing.insert(b.slot, h).is_none(),
            "拨弦和扫弦发生在同一拍点。"
        );
    }
    Ok([lead, backing.into_values().collect()])
}

/// Two-beat accompaniment groups are half bars. The first downbeat can
/// follow a pickup, even when the first beat already has a chord.
fn infer_meter(chart: &Chart) -> Result<(usize, usize)> {
    let beats = &chart.beats;
    let accents: Vec<_> = beats
        .iter()
        .enumerate()
        .filter_map(|(i, b)| b.group.then_some(i))
        .collect();
    let mut counts = BTreeMap::new();
    for (i, pair) in accents.windows(2).enumerate() {
        // On a tie, prefer the spacing heard first.
        counts.entry(pair[1] - pair[0]).or_insert((0, Reverse(i))).0 += 1;
    }
    let triple = counts
        .iter()
        .max_by_key(|(_, count)| *count)
        .is_some_and(|(&step, _)| step == 3);
    let custom = chart.notation.as_ref();
    ensure!(
        custom.is_none_or(|v| v.is_object()),
        "编配中的 notation 必须是对象。"
    );
    let n = match custom.and_then(|v| v.get("numerator")) {
        Some(v) => v
            .as_u64()
            .filter(|n| (2..=4).contains(n))
            .context("谱面每小节拍数只支持 2、3 或 4。")? as usize,
        None if triple => 3,
        None => 4,
    };
    if let Some(v) = custom.and_then(|v| v.get("pickup")) {
        let p = v
            .as_u64()
            .filter(|&p| p < n as u64)
            .context("弱起拍数必须大于等于 0 且小于每小节拍数。")?;
        return Ok((n, p as usize));
    }
    let mut scores = [0.; 4];
    let mut lengths = [0usize; 4];
    let root = chart.major_scale.as_str();
    let mut last = "-";
    let mut entered = false;
    for (i, b) in beats.iter().enumerate() {
        let phase = i % n;
        lengths[phase] += 1;
        scores[phase] += if b.group { 0.61 } else { 0. } + 0.22 * b.groove.map_or(0.5, |g| g[0][0]);
        if b.chord != "-" && b.chord != last {
            scores[phase] += 1.0
                + if parts(&b.chord).0 == root { 0.72 } else { 0. }
                + if last == "-" { 0.45 } else { 0. };
            if !entered {
                scores[phase] += (beats.len() as f64 * 0.06).min(4.);
                entered = true;
            }
        }
        last = &b.chord;
    }
    // A vocal entrance on the tonic can distinguish the two halves of a bar.
    if n == 4
        && let Some(v) = chart.melody.iter().find(|m| m.source == "voice")
    {
        let delta = |i: usize| (beats[i].t - v.t).abs();
        if let Some(j) = (0..beats.len()).min_by(|&a, &b| delta(a).total_cmp(&delta(b)))
            && j > 3
            && delta(j) < 0.12
            && beats[j].group
            && parts(&beats[j].chord).0 == root
            && beats[j - 1].chord != beats[j].chord
        {
            scores[j % n] += (beats.len() as f64 * 0.027).min(7.);
        }
    }
    let strength = |i: usize| scores[i] / lengths[i].max(1) as f64;
    let p = (1..n.min(beats.len())).fold(0, |p, i| if strength(i) > strength(p) { i } else { p });
    Ok((n, p))
}

const DENSE: &str = "旋律过于密集，无法在当前拍速下排谱。请检查编配中的节拍。";

/// Minimum-cost strictly increasing tick sequence. At most a beat either
/// side of each onset is considered. A prefix minimum makes each row linear.
fn snap(notes: &[Hit], limit: usize) -> Result<Vec<usize>> {
    ensure!(notes.len() <= limit, DENSE);
    let mut path = Vec::with_capacity(notes.len());
    let mut prev = Vec::<f64>::new();
    let mut start = 0;
    for (i, h) in notes.iter().enumerate() {
        let raw = h.start * Q as f64;
        let center = raw.round_ties_even() as usize;
        let lo = center
            .saturating_sub(Q)
            .max(if i == 0 { 0 } else { start + 1 });
        let hi = (center + Q).min(limit - notes.len() + i);
        ensure!(lo <= hi, DENSE);
        let mut costs = Vec::with_capacity(hi - lo + 1);
        let mut back = Vec::with_capacity(hi - lo + 1);
        let mut best = if i == 0 { 0. } else { f64::INFINITY };
        let (mut j, mut from) = (0, 0);
        for tick in lo..=hi {
            while j < prev.len() && start + j < tick {
                if prev[j] < best {
                    best = prev[j];
                    from = start + j;
                }
                j += 1;
            }
            let penalty = match tick % Q {
                0 => 0.,
                8 => 0.12,
                4 | 12 => 0.7,
                x if x % 2 == 0 => 5.45,
                _ => 15.,
            };
            costs.push(best + (tick as f64 - raw).powi(2) + penalty);
            back.push(from);
        }
        path.push((lo, back));
        prev = costs;
        start = lo;
    }
    let mut tick = start
        + (0..prev.len())
            .min_by(|&a, &b| prev[a].total_cmp(&prev[b]))
            .unwrap_or(0);
    let mut output = vec![0; notes.len()];
    for (i, (lo, row)) in path.into_iter().enumerate().rev() {
        output[i] = tick;
        tick = row[tick - lo];
    }
    Ok(output)
}

struct Span<'a> {
    start: usize,
    end: usize,
    hit: Option<&'a Hit>,
}

fn intervals(notes: &[Hit], limit: usize, lead: bool) -> Result<Vec<Span<'_>>> {
    let mut ticks = if lead {
        snap(notes, limit)?
    } else {
        notes
            .iter()
            .map(|h| (h.start * Q as f64).round_ties_even() as usize)
            .collect()
    };
    ticks.push(limit);
    let mut spans = Vec::new();
    let mut cursor = 0;
    for (i, h) in notes.iter().enumerate() {
        let (tick, next) = (ticks[i], ticks[i + 1]);
        ensure!(tick < next, "旋律或伴奏顺序有误。");
        if cursor < tick {
            spans.push(Span {
                start: cursor,
                end: tick,
                hit: None,
            });
        }
        // Join natural damping gaps, but leave room between phrases.
        let raw_end = h.end * Q as f64;
        let linked = lead && notes.get(i + 1).is_some_and(|n| !n.art.is_empty());
        let end = if linked || raw_end >= next as f64 - if lead { 4.4 } else { 4.9 } {
            next
        } else {
            let unit = if lead { 4 } else { 8 };
            let rounded = unit * (raw_end / unit as f64).round_ties_even() as usize;
            let end = rounded.max(tick + 4).min(next);
            if next - end < 4 { next } else { end }
        };
        spans.push(Span {
            start: tick,
            end,
            hit: Some(h),
        });
        cursor = end;
    }
    if cursor < limit {
        spans.push(Span {
            start: cursor,
            end: limit,
            hit: None,
        });
    }
    Ok(spans)
}

// (duration, undotted duration), from longest to shortest.
const DURATIONS: [(usize, usize); 12] = [
    (64, 64),
    (48, 32),
    (32, 32),
    (24, 16),
    (16, 16),
    (12, 8),
    (8, 8),
    (6, 4),
    (4, 4),
    (3, 2),
    (2, 2),
    (1, 1),
];

fn split<'a>(
    span: &Span<'a>,
    bar: &mut Measure<'a>,
    part: usize,
    numerator: usize,
    numbered: bool,
) {
    let mut tick = span.start.max(bar.start);
    let end = span.end.min(bar.end);
    if !numbered && span.hit.is_none() && end - tick == numerator * Q {
        bar.parts[part].push(Mark {
            tick,
            dur: end - tick,
            base: 64,
            hit: None,
            tied: false,
        });
        return;
    }
    while tick < end {
        let offset = tick % Q;
        let room = if numbered || offset != 0 {
            (Q - offset).min(end - tick)
        } else {
            end - tick
        };
        let (dur, base) = DURATIONS
            .into_iter()
            .find(|&(d, b)| {
                d <= room
                    && (offset.is_multiple_of(b) || d == room)
                    && (d == b || (span.hit.is_some() && (offset == 0 || d == room)))
            })
            .unwrap(); // one tick always fits
        bar.parts[part].push(Mark {
            tick,
            dur,
            base,
            hit: span.hit,
            tied: span.hit.is_some() && tick > span.start,
        });
        tick += dur;
    }
}

pub(super) fn measures<'a>(
    chart: &Chart,
    tracks: &'a [Vec<Hit>; 2],
    mode: Mode,
) -> Result<(usize, Vec<Measure<'a>>)> {
    let (n, p) = infer_meter(chart)?;
    let beats = &chart.beats;
    let limit = beats.len() * Q;
    let ranges = [
        intervals(&tracks[LEAD], limit, true)?,
        intervals(&tracks[BACKING], limit, false)?,
    ];
    let mut cursor = [0, 0];
    let mut bars = Vec::new();
    let mut i = 0;
    while i < beats.len() {
        let j = if i == 0 && p > 0 { p } else { i + n }.min(beats.len());
        let mut bar = Measure {
            start: i * Q,
            end: j * Q,
            number: bars.len() + usize::from(p == 0),
            parts: [vec![], vec![]],
            changes: (i..j)
                .filter(|&k| k == 0 || beats[k].chord != beats[k - 1].chord)
                .map(|k| k * Q)
                .collect(),
        };
        for (part, spans) in ranges.iter().enumerate() {
            while let Some(span) = spans.get(cursor[part]) {
                if span.start >= bar.end {
                    break;
                }
                split(span, &mut bar, part, n, part == LEAD && mode == Mode::Song);
                if span.end > bar.end {
                    break;
                }
                cursor[part] += 1;
            }
            let marks = &bar.parts[part];
            ensure!(
                marks.first().is_some_and(|m| m.tick == bar.start)
                    && marks.iter().map(|m| m.dur).sum::<usize>() == bar.end - bar.start,
                "小节时值与节拍不符。"
            );
        }
        bars.push(bar);
        i = j;
    }
    for (part, track) in tracks.iter().enumerate() {
        let attacks = bars
            .iter()
            .flat_map(|bar| &bar.parts[part])
            .filter(|m| !m.tied)
            .filter_map(|m| m.hit);
        ensure!(
            attacks
                .map(std::ptr::from_ref)
                .eq(track.iter().map(std::ptr::from_ref)),
            "谱面与实际演奏的起音不一致。"
        );
    }
    Ok((n, bars))
}
