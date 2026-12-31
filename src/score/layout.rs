//! One rhythmic grid per system, shared by both parts, the chord diagrams
//! and the lyrics. Systems break at bar lines; pages break between systems.

use super::Mode;
use super::notation::{BACKING, LEAD, Measure, Q};
use super::pdf::{Font, W};
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

pub(super) const L: f64 = 30.;
pub(super) const R: f64 = W - L;
pub(super) const LEFT: f64 = 47.;

pub(super) type Word = (f64, String, usize); // tick, syllable, phrase
pub(super) type Page = Vec<(usize, f64)>; // system index, top

pub(super) struct Label<'a> {
    pub x: f64,
    pub font: Font,
    pub word: &'a Word,
}

pub(super) struct Row<'a> {
    pub start: usize, // first bar index
    pub bars: Vec<Placed<'a>>,
    pub labels: Vec<Vec<Label<'a>>>,
}

pub(super) struct Placed<'a> {
    pub bar: &'a Measure<'a>,
    pub left: f64,
    pub right: f64,
    pub x: BTreeMap<usize, f64>,
    pub figures: Vec<Figure>,
}

#[derive(Clone, Copy)]
pub(super) enum Figure {
    Hold,
    Digit {
        step: u8,
        octave: i32,
        accidental: Option<i8>,
    },
}

/// Spell accidentals once per bar so measurement and drawing agree. The
/// tonic stays in the same octave throughout the piece.
fn figures(bar: &Measure<'_>, tonic: i32) -> Vec<Figure> {
    const DEGREES: [(u8, i8); 12] = [
        (1, 0),
        (1, 1),
        (2, 0),
        (3, -1),
        (3, 0),
        (4, 0),
        (4, 1),
        (5, 0),
        (6, -1),
        (6, 0),
        (7, -1),
        (7, 0),
    ];
    let mut carried = BTreeMap::new();
    let marks = &bar.parts[LEAD];
    marks
        .iter()
        .enumerate()
        .map(|(j, m)| {
            if m.tied && m.dur == Q && j > 0 && marks[j - 1].dur == Q {
                return Figure::Hold;
            }
            let Some(h) = m.hit else {
                return Figure::Digit {
                    step: 0,
                    octave: 0,
                    accidental: None,
                };
            };
            let interval = h.midi() - tonic;
            let octave = interval.div_euclid(12);
            let (step, alter) = DEGREES[interval.rem_euclid(12) as usize];
            let last = carried.insert((step, octave), alter).unwrap_or(0);
            Figure::Digit {
                step,
                octave,
                accidental: (last != alter).then_some(alter),
            }
        })
        .collect()
}

struct Column {
    tick: usize,
    natural: f64,
    minimum: f64,
}

struct Spacing<'a> {
    columns: Vec<Column>,
    natural: f64,
    minimum: f64,
    pad: f64,
    figures: Vec<Figure>,
    words: &'a [Word],
    text_width: f64,
}

fn spacing<'a>(bar: &Measure<'_>, mode: Mode, tonic: i32, words: &'a [Word]) -> Spacing<'a> {
    let figures = if mode == Mode::Song {
        figures(bar, tonic)
    } else {
        vec![]
    };
    let mut widths: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    widths.insert(bar.start, (4., 4.));
    for &tick in &bar.changes {
        widths.insert(tick, (4., 4.));
    }
    // A single column reserves the largest footprint across both staves.
    for (part, marks) in bar.parts.iter().enumerate() {
        if mode == Mode::Lead && part == BACKING {
            continue;
        }
        for (i, m) in marks.iter().enumerate() {
            let (mut a, mut b) = (4.5, 4.5);
            if mode == Mode::Song && part == LEAD {
                if matches!(
                    figures[i],
                    Figure::Digit {
                        accidental: Some(_),
                        ..
                    }
                ) {
                    a += 5.;
                }
                if m.dotted() {
                    b += 3.7;
                }
            } else if let Some(h) = m.hit {
                if mode != Mode::Song {
                    if h.double_digit() {
                        (a, b) = (6.6, 6.6);
                    }
                    if part == BACKING && !h.art.is_empty() {
                        a += 6.5;
                    }
                }
                if m.flags() > 0 {
                    b += 0.5;
                }
                if m.dotted() {
                    b += 3.3;
                }
            }
            let prev = widths.entry(m.tick).or_default();
            prev.0 = prev.0.max(a);
            prev.1 = prev.1.max(b);
        }
    }
    let pad = 9_f64.max(widths[&bar.start].0 + 3.25);
    widths.insert(bar.end, (3.25, 0.));
    let widths: Vec<_> = widths.into_iter().collect();
    let mut columns: Vec<_> = widths
        .windows(2)
        .map(|p| {
            let [(tick, (_, right)), (end, (left, _))] = [p[0], p[1]];
            let mut minimum = right + left + 1.25;
            if end == bar.end {
                minimum = minimum.max(10.);
            }
            let natural = minimum.max(23.5 * ((end - tick) as f64 / Q as f64).sqrt());
            Column {
                tick,
                natural,
                minimum,
            }
        })
        .collect();
    // Leave room for a new diagram even on a run of single-beat chords.
    let chord_width = if mode == Mode::Song { 35.5 } else { 22. };
    let mut i = 0;
    for &end in bar.changes.iter().chain([&bar.end]) {
        let j = columns.partition_point(|c| c.tick < end);
        if i == j {
            continue;
        }
        let group = &mut columns[i..j];
        let used =
            group.iter().map(|c| c.minimum).sum::<f64>() + if end == bar.end { pad } else { 0. };
        let extra = (chord_width - used).max(0.) / (j - i) as f64;
        for c in group {
            c.minimum += extra;
            c.natural = c.natural.max(c.minimum);
        }
        i = j;
    }
    Spacing {
        natural: pad + columns.iter().map(|c| c.natural).sum::<f64>(),
        minimum: pad + columns.iter().map(|c| c.minimum).sum::<f64>(),
        pad,
        columns,
        figures,
        words,
        text_width: words
            .iter()
            .map(|(_, w, _)| Font::word(w, 9.5).width(w) + 1.3)
            .sum(),
    }
}

fn row_left(start: usize) -> f64 {
    LEFT + if start == 0 { 33. } else { 16. }
}

/// Minimize the total stretch and compression over the score, allowing a
/// shorter last line. The first system needs more room for the time signature.
fn breaks(plans: &[Spacing<'_>], bars: &[Measure<'_>]) -> Result<Vec<usize>> {
    let count = plans.len();
    let mut cost = vec![f64::INFINITY; count + 1];
    cost[count] = 0.;
    let mut next = vec![0; count];
    for a in (0..count).rev() {
        let avail = R - row_left(a);
        let (mut natural, mut minimum, mut words) = (0., 0., 0.);
        for b in a..count.min(a + 5) {
            natural += plans[b].natural;
            minimum += plans[b].minimum;
            words += plans[b].text_width;
            if minimum > avail || (words > avail && b > a) {
                break;
            }
            let ratio = natural / avail;
            let mut bad = (ratio - 1.).powi(2) * if ratio > 1. { 3.5 } else { 2.3 };
            if b + 1 == count && ratio < 1. {
                bad *= 0.42;
            }
            if b == a && count > 1 {
                bad += 0.75;
            }
            if b - a >= 4 && bars[a].number > 0 {
                bad += 0.46;
            }
            let total = cost[b + 1] + 0.175 + bad;
            if total < cost[a] {
                cost[a] = total;
                next[a] = b + 1;
            }
        }
        ensure!(
            next[a] > 0,
            "单个小节过密，无法清晰排在一行。请检查节拍设置。"
        );
    }
    Ok(next)
}

pub(super) fn systems<'a>(
    bars: &'a [Measure<'a>],
    mode: Mode,
    tonic: i32,
    mut words: &'a [Word],
) -> Result<Vec<Row<'a>>> {
    let mut plans = Vec::with_capacity(bars.len());
    for bar in bars {
        let split = words.partition_point(|w| w.0 < bar.end as f64);
        plans.push(spacing(bar, mode, tonic, &words[..split]));
        words = &words[split..];
    }
    let next = breaks(&plans, bars)?;
    let mut rows = Vec::new();
    let mut a = 0;
    while a < bars.len() {
        let b = next[a];
        let row = &mut plans[a..b];
        let mut left = row_left(a);
        let natural: f64 = row.iter().map(|p| p.natural).sum();
        let floor: f64 = row.iter().map(|p| p.minimum).sum();
        let mut avail = R - left;
        if b == bars.len() && natural < avail * 0.69 {
            avail = avail.min((natural * 1.28).max(avail * 0.42));
        }
        let total: f64 = row
            .iter()
            .map(|p| p.columns.iter().map(|c| c.natural).sum::<f64>())
            .sum();
        let mut placed = Vec::with_capacity(b - a);
        let mut requests = Vec::new();
        for (bar, p) in bars[a..b].iter().zip(row) {
            let mut right = left + p.pad;
            let mut x = BTreeMap::new();
            for c in &p.columns {
                x.insert(c.tick, right);
                right += if natural > avail {
                    c.minimum
                        + (c.natural - c.minimum) * (avail - floor).max(0.)
                            / (natural - floor).max(0.0001)
                } else {
                    c.natural + (avail - natural) * c.natural / total
                };
            }
            x.insert(bar.end, right);
            // Timed lyrics can fall between notes or under a tie. Interpolate
            // in the printed grid, including the last column before a barline.
            for word in p.words {
                let t = word.0;
                let (&i, &u) = x.range(..=t as usize).next_back().unwrap();
                let (&j, &v) = x.range(i + 1..).next().unwrap();
                requests.push((u + (v - u) * (t - i as f64) / (j - i) as f64, word));
            }
            placed.push(Placed {
                bar,
                left,
                right,
                x,
                figures: std::mem::take(&mut p.figures),
            });
            left = right;
        }
        let labels = fit_words(&requests, row_left(a) + 1., left - 2.)?;
        rows.push(Row {
            start: a,
            bars: placed,
            labels,
        });
        a = b;
    }
    Ok(rows)
}

/// Isotonic regression on the desired centers minus the minimum space each
/// word needs. Only overlapping groups move, keeping nearby syllables aligned.
fn pack<'a>(items: &[(f64, &'a Word)], size: f64, left: f64, right: f64) -> Vec<Label<'a>> {
    let mut labels = Vec::new();
    let mut groups = Vec::<(f64, usize)>::new();
    let mut used = 0.;
    for (i, &(x, word)) in items.iter().enumerate() {
        let gap = if i == 0 {
            0.
        } else {
            let prev = items[i - 1].1;
            if word.2 != prev.2 {
                4.3
            } else if word.1.is_ascii() || prev.1.is_ascii() {
                2.5
            } else {
                0.85
            }
        };
        let font = Font::word(&word.1, size);
        let width = font.width(&word.1);
        if used + gap + width > right - left {
            break;
        }
        let offset = used + gap + width * 0.5;
        used += gap + width;
        labels.push(Label {
            x: offset,
            word,
            font,
        });
        let (mut sum, mut count) = (x - offset, 1);
        while let Some(&(v, c)) = groups.last() {
            if v / c as f64 <= sum / count as f64 {
                break;
            }
            groups.pop();
            sum += v;
            count += c;
        }
        groups.push((sum, count));
    }
    let mut i = 0;
    for (sum, count) in groups {
        let shift = (sum / count as f64).min(right - used).max(left);
        for label in &mut labels[i..i + count] {
            label.x += shift;
        }
        i += count;
    }
    labels
}

fn fit_words<'a>(
    mut items: &[(f64, &'a Word)],
    left: f64,
    right: f64,
) -> Result<Vec<Vec<Label<'a>>>> {
    if items.is_empty() {
        return Ok(vec![]);
    }
    for size in [10.7, 10.2, 9.7, 9.2, 8.7, 8.2] {
        let labels = pack(items, size, left, right);
        if labels.len() == items.len() {
            return Ok(vec![labels]);
        }
    }
    let mut lines = vec![];
    while !items.is_empty() {
        let line = pack(items, 9., left, right);
        ensure!(
            !line.is_empty() && lines.len() < 8,
            "单个小节的歌词过长，请检查歌词时间戳。"
        );
        items = &items[line.len()..];
        lines.push(line);
    }
    Ok(lines)
}

pub(super) fn lyric_baseline(mode: Mode) -> f64 {
    match mode {
        Mode::Song => 98.,
        Mode::Lead => 73.,
        Mode::Duo => 142.,
    }
}

pub(super) fn pages(rows: &[Row<'_>], mode: Mode) -> Result<Vec<Page>> {
    let n = rows.len();
    if rows.iter().all(|r| r.labels.is_empty()) {
        return Ok(instrumental_pages(n, mode));
    }
    let (before, first, later, below) = match mode {
        Mode::Song => (48., 143., 100., 88.),
        Mode::Lead => (34., 131., 84., 54.),
        Mode::Duo => (34., 132., 84., 126.),
    };
    let top = |i| if i == 0 { first } else { later };
    let heights: Vec<_> = rows
        .iter()
        .map(|r| match r.labels.len() {
            0 => below,
            lines => lyric_baseline(mode) + 2. + 13. * (lines - 1) as f64,
        })
        .collect();
    let mut cost = vec![f64::INFINITY; n + 1];
    cost[n] = 0.;
    let mut next = vec![0; n];
    for a in (0..n).rev() {
        let mut y = top(a);
        for b in a..n {
            y += heights[b];
            if y > 791. {
                break;
            }
            let mut value = 1. + cost[b + 1] + 0.9 * ((791. - y) / 690.).powi(2);
            if b + 1 < n
                && let Some(last) = rows[b].labels.last().and_then(|line| line.last())
                && let Some(first) = rows[b + 1].labels.first().and_then(|line| line.first())
                && last.word.2 == first.word.2
            {
                value += 0.11; // turn between phrases when possible
            }
            if a == 0 && y < 680. && b + 1 < n {
                value += 0.42;
            }
            if b == a && n > 1 {
                value += 0.7;
            }
            if value < cost[a] {
                cost[a] = value;
                next[a] = b + 1;
            }
            y += before + 8.;
        }
        ensure!(next[a] > 0, "一行歌词过长，无法排在同一页。");
    }
    let mut pages = Vec::new();
    let mut a = 0;
    while a < n {
        let b = next[a];
        let mut y = top(a);
        let space = ((789. - y - heights[a..b].iter().sum::<f64>()) / (b - a - 1).max(1) as f64
            - before)
            .min(78.);
        let page = (a..b)
            .map(|i| {
                let pos = (i, y);
                y += heights[i] + before + space;
                pos
            })
            .collect();
        pages.push(page);
        a = b;
    }
    Ok(pages)
}

fn instrumental_pages(n: usize, mode: Mode) -> Vec<Page> {
    let (first_slots, slots, first, other, last) = match mode {
        Mode::Song => (5, 5, 143., 101., 704.),
        Mode::Lead => (7, 8, 133., 82., 732.),
        Mode::Duo => (4, 4, 137., 85., 648.),
    };
    let mut sizes = vec![n.min(first_slots)];
    let mut remaining = n - sizes[0];
    while remaining > 0 {
        sizes.push(remaining.min(slots));
        remaining -= remaining.min(slots);
    }
    // Move a system from each previous page to avoid a lone final system.
    let last_page = sizes.len() - 1;
    for j in (0..last_page).rev() {
        if sizes[last_page] >= 4.min(slots - 1) || sizes[j] < 4 {
            break;
        }
        sizes[last_page] += 1;
        sizes[j] -= 1;
    }
    let mut start = 0;
    sizes
        .into_iter()
        .enumerate()
        .map(|(i, size)| {
            let (top, capacity) = if i == 0 {
                (first, first_slots)
            } else {
                (other, slots)
            };
            let gap = ((last - top) / (size - 1).max(1) as f64)
                .min((last - top) / (capacity - 1) as f64 * 1.16);
            let page = (0..size)
                .map(|k| (start + k, top + k as f64 * gap))
                .collect();
            start += size;
            page
        })
        .collect()
}
