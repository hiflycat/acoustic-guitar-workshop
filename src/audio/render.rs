//! A performance uses only the planned events and the instrument library.

use std::f64::consts::PI;
use std::path::Path;

use anyhow::{Context, Result};
use serde_json::{Value, json};

use super::bank::{Bank, releases, treble};
use super::{
    Buses, Frame, RATE, db, fade, frames, gain, mastering, pan, position, rms, scale, touch,
};
use crate::arranger::{Random, usable};
use crate::chart::{Chart, TUNING};
use crate::plan::{Brush, Pick, Plan};

fn put(bus: &mut [Frame], at: isize, wave: &[Frame], balance: Frame, energy: f64) {
    // Pre-roll and releases can cross opposite ends of the song.
    let Some(dst) = bus.get_mut(at.max(0) as usize..) else {
        return;
    };
    let Some(src) = wave.get(at.min(0).unsigned_abs()..) else {
        return;
    };
    let energy = energy as f32;
    for (out, sample) in dst.iter_mut().zip(src) {
        out[0] += sample[0] * energy * balance[0];
        out[1] += sample[1] * energy * balance[1];
    }
}

fn hann(i: usize, len: usize) -> f64 {
    if len <= 1 {
        return 1.0;
    }
    (PI * i as f64 / (len - 1) as f64).sin().powi(2)
}

// Find a phase-compatible join in the first period of the ringing fret.
// The offset penalty favors earlier matches on highly periodic waveforms.
fn align(tail: &[Frame], head: &[Frame]) -> usize {
    if tail.is_empty() || head.len() <= tail.len() {
        return 0;
    }
    let mono = |&[l, r]: &Frame| (l + r) * 0.5;
    let mut energy = 0.0;
    let weighted: Vec<_> = tail
        .iter()
        .map(mono)
        .enumerate()
        .map(|(i, x)| {
            let w = hann(i, tail.len()).powf(0.51);
            energy += f64::from(x * x) * w;
            (w * f64::from(x), w)
        })
        .collect();
    let samples: Vec<_> = head.iter().map(mono).collect();
    let penalty = 0.18 / (head.len() - tail.len()) as f64;
    let mut best = f64::NEG_INFINITY;
    let mut at = 0;
    for (offset, window) in samples.windows(tail.len()).enumerate() {
        let (mut dot, mut power) = (0.0, 0.0);
        for (&b, &(a, w)) in window.iter().zip(&weighted) {
            dot += f64::from(b) * a;
            power += f64::from(b * b) * w;
        }
        let score = dot / (energy * power).max(1e-15).sqrt() - penalty * offset as f64;
        if score > best {
            at = offset;
            best = score;
        }
    }
    at
}

fn decay(wave: &mut [Frame], start: usize, loss_per_second: f64) {
    let step = gain(-loss_per_second / RATE);
    let mut level = 1.0;
    for frame in wave.iter_mut().skip(start) {
        scale(frame, level);
        level *= step;
    }
}

struct Session {
    bank: Bank,
    buses: Buses,
    rng: Random,
    instrumental: bool,
    hands: f64,
    lifts: usize,
    // Lead events are ordered. A backing pick must never replace this tail.
    tail: Vec<Frame>,
}

impl Session {
    fn add(&mut self, lead: bool, at: isize, wave: &[Frame], energy: f64) {
        if lead {
            put(&mut self.buses.lead, at, wave, pan(-0.163), energy);
        } else {
            put(&mut self.buses.backing, at, wave, pan(0.138), energy);
        }
    }

    fn travel(&mut self, from: &Pick, to: &Pick, wave: &mut [Frame], end: usize) -> Result<()> {
        let first = end
            .saturating_sub(frames((to.smove * 0.78).min(0.086)))
            .max(1);
        if end < first + frames(0.008) || end >= wave.len() {
            return Ok(());
        }
        let span = (end - first) as f64;
        let tail = (wave.len() - end) as f64;
        for (i, frame) in wave[first..].iter_mut().enumerate() {
            let t = i as f64 / span;
            let weight = if t < 0.43 {
                1.0 - 0.39 * t / 0.43
            } else if t < 1.0 {
                0.61 - 0.33 * (t - 0.43) / 0.57
            } else {
                0.28 - 0.10 * (i as f64 - span) / tail
            };
            scale(frame, weight);
        }

        // Interleave a uniform take choice with the start-time draw at each
        // fret, including those whose recorded tail is too short to use.
        let delta = to.midi - from.midi;
        let n = delta.abs();
        let radius = (0.79 * span / (n as f64 - 0.60)).round_ties_even() as usize;
        for j in 1..n {
            let midi = from.midi + j * delta.signum();
            let (sample, offset) = self.bank.slide_take(midi, &mut self.rng)?;
            let at = offset + frames(self.rng.uniform(0.055, 0.123));
            let center =
                first + (span * (j as f64 - 0.36) / (n as f64 - 0.55)).round_ties_even() as usize;
            let lo = center.saturating_sub(radius).max(first);
            let hi = (center + radius).min(wave.len());
            if hi < lo + frames(0.003) {
                continue;
            }
            let Some(part) = sample.get(at..at + (hi - lo)) else {
                continue;
            };
            let volume = (0.016 / rms(part).max(0.01)).clamp(0.26, 1.18);
            for (i, (out, input)) in wave[lo..hi].iter_mut().zip(part).enumerate() {
                let level = (volume * hann(i, part.len())) as f32;
                out[0] += input[0] * level;
                out[1] += input[1] * level;
            }
        }
        Ok(())
    }

    fn release(&mut self, pick: &Pick, lead: bool, next: Option<&Pick>) -> Result<()> {
        let choices = releases(pick.midi);
        if choices.is_empty() || TUNING.get(pick.string) == Some(&pick.midi) {
            return Ok(());
        }
        let linked = next.is_some_and(|note| !note.art.is_empty());
        let chance = match (lead, linked, pick.kind) {
            (true, true, _) => 0.30,
            (true, false, _) => 0.88,
            (false, _, 'p') => 0.59,
            _ => 0.29,
        };
        if self.rng.random() > chance {
            return Ok(());
        }
        let k = self.rng.choice(choices);
        let at = position(pick.rel + self.rng.uniform(-0.003, 0.004));
        let mut level = if lead {
            self.rng.uniform(-23.0, -16.2)
        } else {
            self.rng.uniform(-24.0, -17.0)
        };
        if self.instrumental
            && let Some(next) = next
        {
            // Keep a long release from masking the next fast solo attack.
            level -= 4.5 * ((0.25 - (next.t - pick.t)) / 0.15).clamp(0.0, 1.0);
        }
        if linked {
            level -= 3.0;
        }
        if matches!(k, 25 | 34) {
            level -= 2.9;
        }
        if matches!(pick.midi, 44 | 49 | 51) {
            level -= 4.0;
        }
        if self.hands > 0.0 {
            let audio = self.bank.cutoff(k)?;
            self.add(lead, at, &audio, gain(level) * pick.strength * self.hands);
        }
        self.lifts += 1;
        Ok(())
    }

    fn shade(&mut self, wave: &mut [Frame], offset: usize, pick: &Pick, lead: bool, key: &str) {
        let m = pick.midi;
        let color = if !pick.art.is_empty() {
            self.rng.uniform(-3.5, -1.3)
        } else if lead {
            self.rng.uniform(-2.0, 0.2)
        } else if pick.kind == '^' {
            self.rng.uniform(-2.6, -1.0)
        } else {
            self.rng.uniform(-1.35, 0.45)
        };
        treble(wave, 2350.0, color - if m >= 63 { 0.62 } else { 0.0 });
        if m >= 56 {
            let mut low = wave.to_vec();
            treble(&mut low, 1640.0, -50.0);
            let amount = if m < 66 {
                self.rng.uniform(0.125, 0.251)
            } else {
                self.rng.uniform(0.196, 0.34)
            };
            let step = (-1.0 / (RATE * 0.18)).exp();
            let mut remaining = 1.0;
            for (frame, dark) in wave.iter_mut().zip(low).skip(offset + frames(0.013)) {
                let mix = amount * (1.0 - remaining);
                for ch in 0..2 {
                    frame[ch] =
                        (f64::from(frame[ch]) + f64::from(dark[ch] - frame[ch]) * mix) as f32;
                }
                remaining *= step;
            }
        }
        let mut loss = match (lead, m) {
            (true, 65..) => self.rng.uniform(1.26, 2.75),
            (true, _) => self.rng.uniform(0.75, 1.67),
            (false, ..55) => self.rng.uniform(0.24, 1.25),
            (false, _) => self.rng.uniform(0.58, 1.86),
        };
        if lead && key.get(4..) == Some("13") {
            loss += 4.53;
        }
        decay(wave, offset + frames(0.114), loss);
    }

    fn pluck(&mut self, notes: &[Pick], index: usize, lead: bool, key: &str) -> Result<()> {
        let pick = &notes[index];
        let next = if lead { notes.get(index + 1) } else { None };
        let (sample, attack) = self.bank.take(pick.midi, key)?;
        let at = position(pick.t);
        let stop = position(pick.stop);
        let rel = position(pick.rel);
        let mut energy = pick.strength;
        let linked = !pick.art.is_empty();
        let (start, sample_start, join) = if linked {
            let prev = notes[..index].last().context("连音缺少起始音符。")?;
            let start = position(prev.rel);
            let join = (position(prev.stop) - start).max(0) as usize;
            let shift = match pick.art.as_str() {
                "H" => self.rng.uniform(0.021, 0.042),
                "P" => self.rng.uniform(0.011, 0.031),
                _ => self.rng.uniform(0.038, 0.064),
            };
            let i = (attack + frames(shift)).min(sample.len());
            let hz = 440.0 * 2.0_f64.powf((f64::from(pick.midi) - 69.0) / 12.0);
            let search_end = (i + join + frames(1.32 / hz)).min(sample.len());
            (start, i + align(&self.tail, &sample[i..search_end]), join)
        } else {
            if pick.legato > 0.25 {
                energy *= self.rng.uniform(0.935, 0.994);
            }
            (at - attack as isize, 0, 0)
        };
        let requested = (stop - start).max(0) as usize;
        let length = requested.min(sample.len() - sample_start);
        if length < 120 {
            if lead {
                self.tail.clear();
            }
            return Ok(());
        }
        let mut wave = sample[sample_start..sample_start + length].to_vec();
        let offset = (at - start).max(0) as usize;
        if linked {
            let onset = rms(&wave[..frames(0.11).min(length)]);
            energy *= gain((0.81 * (-27.9 - db(onset))).clamp(-2.0, 3.34));
            fade(&mut wave[..join.min(length)], true);
        }
        let mut until = (rel - start).max(1) as usize;
        if length < requested {
            until = until.min(length - frames(0.075).min(length / 4));
        }
        until = until.min(length - 1);
        if let Some(to) = next.filter(|n| n.art == "S") {
            self.travel(pick, to, &mut wave, until)?;
        }
        self.shade(&mut wave, offset, pick, lead, key);
        if next.is_some_and(|n| !n.art.is_empty()) {
            let expected = (stop - rel).max(0) as usize;
            self.tail.clear();
            self.tail
                .extend_from_slice(&wave[until..(until + expected).min(length)]);
            self.tail.resize(expected, [0.0; 2]);
        }
        fade(&mut wave[until..], false);
        if !linked && pick.legato > 0.12 {
            let step = (-1.0 / (RATE * 0.021)).exp();
            let mut attenuation = 0.11 * pick.legato;
            for (i, frame) in wave.iter_mut().enumerate() {
                scale(frame, 1.0 - attenuation);
                if i >= offset {
                    attenuation *= step;
                }
            }
        }
        self.add(lead, start, &wave, energy);
        self.release(pick, lead, next)
    }

    fn strum(&mut self, stroke: &Brush) -> Result<()> {
        let Some(key) = stroke.key.as_deref() else {
            // The individual strings of this chord are already in backing.
            return Ok(());
        };
        let (sample, offset) = self.bank.brush(key, stroke.mode)?;
        let at = stroke.t - self.rng.uniform(0.002, 0.011);
        let length = usable(key)
            .unwrap_or(1.8)
            .min(stroke.end - at + self.rng.uniform(0.022, 0.075));
        let n = (frames(length) + offset).min(sample.len());
        let mut wave = sample[..n].to_vec();
        let release = frames(self.rng.uniform(0.075, 0.139)).min((n as f64 * 0.42) as usize);
        fade(&mut wave[..frames(0.016).min(n)], true);
        fade(&mut wave[n - release..], false);
        let weight = stroke.weight
            * [0.982, 1.014, 1.003][stroke.mode]
            * self.rng.uniform(0.95, 1.049)
            * 1.06;
        if length > 0.60 {
            decay(&mut wave, offset + frames(0.275), 1.45);
        }
        treble(
            &mut wave,
            self.rng.uniform(1970.0, 3500.0),
            self.rng.uniform(-1.2, 1.05),
        );
        if matches!(key, "E-20" | "A-11" | "B-22") {
            let (mut peak, mut center) = (0.0, 0);
            for (i, &[l, r]) in wave.iter().enumerate() {
                let value = l.abs().max(r.abs());
                if value > peak {
                    (peak, center) = (value, i);
                }
            }
            // The attenuation rounds to unity beyond seven widths.
            let radius = 7 * frames(0.023);
            for (i, frame) in wave
                .iter_mut()
                .enumerate()
                .take(center + radius)
                .skip(center.saturating_sub(radius))
            {
                let t = (i as f64 - center as f64) / (RATE * 0.023);
                scale(frame, gain(-2.36 * (-t * t).exp()));
            }
        }
        put(
            &mut self.buses.backing,
            position(at) - offset as isize,
            &wave,
            pan(0.204),
            weight,
        );
        Ok(())
    }
}

fn statistics(plan: &Plan, lifts: usize) -> Value {
    let count = |art: &str| plan.lead.iter().filter(|p| p.art == art).count();
    json!({
        "melody": plan.lead.len(),
        "strums": plan.brushes.len(),
        "picked": plan.backing.iter().filter(|p| p.kind == 'p').count(),
        "hammer": count("H"),
        "pull": count("P"),
        "slide": count("S"),
        "releases": lifts,
        "shifts": plan.touches.iter().filter(|t| t.what == "change").count(),
    })
}

/// Continue the stream from `arranger::plan_with_rng` through sample selection,
/// playing and strumming. Only hand noise starts a separate stream from `seed`.
pub fn render(
    library: &Path,
    chart: &Chart,
    plan: &Plan,
    seed: i64,
    mut rng: Random,
    hands: f64,
    emit: &mut dyn FnMut(u8, &str) -> Result<()>,
) -> Result<(Vec<Frame>, Value)> {
    let bank = Bank::open(library)?;
    let (backing, lead) = bank.select(plan, &mut rng);
    let mut session = Session {
        bank,
        buses: Buses::silent(frames(chart.duration)),
        rng,
        instrumental: chart.melody.iter().all(|note| note.source == "instrument"),
        hands,
        lifts: 0,
        tail: Vec::new(),
    };
    let mut events = Vec::with_capacity(backing.len() + lead.len());
    for (is_lead, notes, keys) in [(false, &plan.backing, backing), (true, &plan.lead, lead)] {
        for (index, key) in keys.into_iter().enumerate() {
            events.push((notes[index].t, is_lead, index, key));
        }
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total = events.len();
    for (j, (_, is_lead, index, key)) in events.into_iter().enumerate() {
        let notes = if is_lead { &plan.lead } else { &plan.backing };
        session.pluck(notes, index, is_lead, &key)?;
        if j % 90 == 0 {
            emit(
                52 + (18 * (j + 1) / total) as u8,
                "弹奏低音、分解和弦和旋律",
            )?;
        }
    }
    emit(70, "处理扫弦、连音与换把声")?;
    for stroke in &plan.brushes {
        session.strum(stroke)?;
    }
    let room = session.bank.room()?;
    drop(session.bank);
    touch::mix(library, &plan.touches, seed, hands, &mut session.buses)?;
    emit(77, "平衡旋律与低音，检查电平")?;
    let mix = mastering::master(session.buses, chart, &room)?;
    Ok((mix, statistics(plan, session.lifts)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Touch;

    #[test]
    fn preroll_and_release_clip_to_the_timeline() {
        let mut bus = [[0.0; 2]; 4];
        let wave = [[1.0; 2], [2.0; 2], [3.0; 2]];
        put(&mut bus, -1, &wave, [1.0, 0.0], 0.5);
        put(&mut bus, 3, &wave, [0.0, 1.0], 2.0);
        put(&mut bus, -8, &wave, [1.0; 2], 1.0);
        put(&mut bus, 8, &wave, [1.0; 2], 1.0);
        assert_eq!(bus, [[1.0, 0.0], [1.5, 0.0], [0.0; 2], [0.0, 2.0]]);
    }

    #[test]
    fn joined_attack_aligns_with_the_ringing_tail() {
        let tail = [0.0, 0.8, -0.2, -0.7, 0.5, 0.1, 0.0].map(|s| [s, s * 0.5]);
        let mut head = vec![[0.1; 2]; 4];
        head.extend(tail.map(|[l, r]| [l * 0.2, r * 0.2]));
        head.extend([[0.0; 2]; 8]);
        assert_eq!(align(&tail, &head), 4);
        assert_eq!(align(&[[0.0; 2]; 4], &head), 0);
    }

    #[test]
    fn statistics_count_every_brush_once_and_exclude_its_layers_from_picks() {
        let plan = Plan {
            backing: ['p', 'v', '^']
                .map(|kind| Pick {
                    kind,
                    ..Pick::default()
                })
                .to_vec(),
            lead: ["", "H", "P", "S"]
                .map(|s| Pick {
                    art: s.into(),
                    ..Pick::default()
                })
                .to_vec(),
            brushes: vec![
                Brush::default(),
                Brush {
                    key: Some("E-20".into()),
                    ..Brush::default()
                },
            ],
            touches: ["change", "position"]
                .map(|s| Touch {
                    what: s.into(),
                    ..Touch::default()
                })
                .to_vec(),
            ..Plan::default()
        };
        assert_eq!(
            statistics(&plan, 2),
            json!({
                "melody": 4, "strums": 2, "picked": 1, "hammer": 1, "pull": 1,
                "slide": 1, "releases": 2, "shifts": 1
            })
        );
    }
}
