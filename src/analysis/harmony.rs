//! Pulse, tuning, key and beat-synchronous major/minor triad analysis.

mod chroma;
mod dsp;
mod rhythm;
#[cfg(test)]
mod tests;

use super::{Stems, round_to};
use crate::chart::{Beat, NAMES};
use chroma::{Chroma, chromagram, samples};
use dsp::{Edge, argmax, gaussian, quantile, stddev};

pub use chroma::pitched_beats;
pub use dsp::{downsample, mono};
pub use rhythm::{flux, pulse};

// Keep the 12 major triads followed by the 12 minor triads. Seventh chords
// are chart edits, not additional states in the decoder.
fn triad(index: usize) -> [usize; 3] {
    let third = if index < 12 { 4 } else { 3 };
    [index % 12, (index + third) % 12, (index + 7) % 12]
}

struct Profile {
    notes: Chroma,
    reliability: f64,
}

fn normalized(x: Chroma) -> Chroma {
    let sum = x.iter().sum::<f64>() + 1e-10;
    x.map(|v| v / sum)
}

fn profiles(mut raw: Vec<Chroma>, pitched: &[bool], strength: f64) -> Vec<Profile> {
    for (row, &valid) in raw.iter_mut().zip(pitched) {
        if !valid {
            row.fill(0.0);
        }
    }
    let amplitudes: Vec<f64> = raw.iter().map(|row| row.iter().sum()).collect();
    let reference = 0.13 * quantile(&amplitudes, 0.8) + 1e-8;
    raw.into_iter()
        .zip(amplitudes)
        .map(|(row, amp)| Profile {
            notes: normalized(row),
            reliability: (amp / reference).min(1.0) * strength,
        })
        .collect()
}

fn key(music: &[Profile], bass: &[Profile]) -> usize {
    const FAMILY: Chroma = [
        1.0, -0.45, 0.45, -0.38, 0.73, 0.67, -0.39, 0.88, -0.42, 0.65, -0.16, 0.28,
    ];
    let distribution = |data: &[Profile]| {
        normalized(std::array::from_fn(|pc| {
            data.iter().map(|p| p.notes[pc] * p.reliability).sum()
        }))
    };
    let upper = distribution(music);
    let low = distribution(bass);
    let scores: Chroma = std::array::from_fn(|k| {
        (0..12)
            .map(|pc| (upper[pc] + 0.68 * low[pc]) * FAMILY[(pc + 12 - k) % 12])
            .sum()
    });
    argmax(&scores)
}

/// Infer the change phase from the track, including three-beat groups when
/// they explain substantially more of the changes than two-beat groups.
fn grouping(music: &[Profile], bass: &[Profile]) -> (usize, usize) {
    let mut pairs = [0.0; 2];
    let mut triples = [0.0; 3];
    for i in 1..music.len() {
        let upper: f64 = (0..12)
            .map(|pc| (music[i].notes[pc] - music[i - 1].notes[pc]).abs())
            .sum();
        let low: f64 = (0..12)
            .map(|pc| {
                (bass[i].notes[pc] * bass[i].reliability
                    - bass[i - 1].notes[pc] * bass[i - 1].reliability)
                    .abs()
            })
            .sum();
        let change = 0.47 * upper + 0.53 * low;
        pairs[i % 2] += change;
        triples[i % 3] += change;
    }
    let total = triples.iter().sum::<f64>();
    let (two, three) = (argmax(&pairs), argmax(&triples));
    if music.len() > 11 && triples[three] > 0.49 * total && pairs[two] < 0.61 * total {
        (3, three)
    } else {
        (2, two)
    }
}

// Relax the global key prior only for quiet passages with all three local
// chord tones. A single quiet overtone should not trigger a modulation.
fn local_evidence(upper: &Profile, low: &Profile) -> f64 {
    if upper.reliability >= 0.8 || low.reliability >= 0.8 {
        return 0.0;
    }
    let mut evidence = 0.0_f64;
    for v in 0..24 {
        let [r, t, f] = triad(v).map(|pc| upper.notes[pc]);
        let clear = ((r.min(t).min(f) - 0.12) / 0.06).clamp(0.0, 1.0);
        evidence = evidence.max(clear * ((r + t + f - 0.68) / 0.20).clamp(0.0, 1.0));
    }
    evidence * ((upper.reliability - 0.08) / 0.14).clamp(0.0, 1.0)
}

fn decode(
    music: &[Profile],
    bass: &[Profile],
    key: usize,
    groups: &[bool],
    separated: bool,
) -> Vec<usize> {
    let prior: [f64; 24] = std::array::from_fn(|v| {
        let chord = triad(v);
        let diatonic = chord
            .iter()
            .filter(|&&pc| matches!((pc + 12 - key) % 12, 0 | 2 | 4 | 5 | 7 | 9 | 11))
            .count();
        0.115 * (diatonic as f64 - 3.0) + if chord[0] == key { 0.022 } else { 0.0 }
    });
    let mut score = [0.0; 24];
    let mut back = vec![[0; 24]; music.len()];
    for i in 0..music.len() {
        let local = local_evidence(&music[i], &bass[i]);
        let ca = music[i].reliability.max(0.80 * local);
        let cb = bass[i].reliability;
        let h = &music[i].notes;
        let lo = &bass[i].notes;
        let previous = score;
        let best = argmax(&previous);
        let change = previous[best] - if groups[i] { 0.19 } else { 0.76 };
        for v in 0..24 {
            let [r, t, f] = triad(v);
            let mut base = (1.26 * h[r] + 1.26 * h[t] + 0.96 * h[f]) * ca;
            let root_weight = if separated { 1.10 } else { 0.67 };
            base += (root_weight * lo[r] + 0.18 * lo[f] + 0.12 * lo[t]) * cb;
            base += (1.0 - 0.8 * local) * prior[v];
            if separated {
                // A passing bass note is less likely to be the new root.
                base += (if groups[i] { 0.59 } else { -0.42 }) * cb * lo[r];
            }
            // Every transition except staying put has the same cost. Compare
            // against the best predecessor once, breaking ties by state index.
            if change > previous[v] || (change == previous[v] && best < v) {
                back[i][v] = best;
                score[v] = change + base;
            } else {
                back[i][v] = v;
                score[v] = previous[v] + base;
            }
        }
    }
    let mut state = argmax(&score);
    let mut path = vec![0; music.len()];
    for i in (0..music.len()).rev() {
        path[i] = state;
        state = back[i][state];
    }
    path
}

fn energy(wave: &[f32], edges: &[f64]) -> Vec<f64> {
    edges
        .windows(2)
        .map(|t| {
            let x = samples(wave, t[0], t[1]);
            x.iter().map(|&v| f64::from(v * v)).sum::<f64>() / x.len().max(1) as f64
        })
        .collect()
}

fn intensity(power: &[f64]) -> Vec<f64> {
    let mut db = gaussian(power, 2.1, Edge::Reflect);
    for value in &mut db {
        *value = 10.0 * (*value + 1e-11).log10();
    }
    let left = quantile(&db, 0.18);
    let width = (quantile(&db, 0.86) - left).max(3.0);
    db.iter_mut()
        .for_each(|v| *v = ((*v - left) / width).clamp(0.0, 1.0));
    db
}

fn pickup(bass: &[f32], edges: &[f64]) -> usize {
    let power = energy(bass, edges);
    let threshold = 0.013 * quantile(&power, 0.85);
    power
        .iter()
        .position(|&p| p > threshold)
        .filter(|&i| i <= 4.min(edges.len() / 5))
        .unwrap_or(0)
}

/// Estimate chords, key and fractional-semitone tuning for a pulse grid.
/// Missing or very weak separated instruments fall back to the original mix.
pub fn triad_path(
    times: &[f64],
    duration: f64,
    mix: &[f32],
    stems: Option<&Stems>,
) -> (Vec<Beat>, usize, f64) {
    if times.is_empty() {
        return (Vec::new(), 0, 0.0);
    }
    let mut edges = times.to_vec();
    edges.push(duration);
    let mix_sd = if stems.is_some() { stddev(mix) } else { 0.0 };
    let instruments = stems.map(|s| {
        let mut sum = vec![0.0; mix.len()];
        for source in [&s.guitar, &s.piano, &s.other] {
            for (v, x) in sum.iter_mut().zip(source) {
                *v += x;
            }
        }
        sum
    });
    let music = instruments
        .as_deref()
        .filter(|x| stddev(x) >= 0.04 * mix_sd)
        .unwrap_or(mix);
    let bass_sd = stems.map_or(0.0, |s| stddev(&s.bass));
    let bass = stems
        .filter(|_| bass_sd >= 0.02 * mix_sd)
        .map_or(mix, |s| s.bass.as_slice());
    let drums = stems
        .filter(|s| stddev(&s.drums) > 0.025 * mix_sd)
        .map(|s| s.drums.as_slice());

    let ((a, b, offset), groove) = rayon::join(
        || chromagram(&edges, music, bass),
        || rhythm::groove(&edges, music, drums),
    );
    let mut pitched = pitched_beats(music, &edges);
    if stems.is_some() && !std::ptr::eq(music, bass) && pitched.contains(&false) {
        for (valid, low) in pitched.iter_mut().zip(pitched_beats(bass, &edges)) {
            *valid |= low;
        }
    }
    let upper = profiles(a, &pitched, 1.0);
    let low = profiles(b, &pitched, if stems.is_some() { 1.0 } else { 0.6 });
    let key = key(&upper, &low);
    let (hop, phase) = grouping(&upper, &low);
    let groups: Vec<_> = (0..times.len()).map(|i| i % hop == phase).collect();
    let path = decode(&upper, &low, key, &groups, stems.is_some());

    // Smooth the large-scale intensity independently of the per-beat level,
    // retaining sharp boundaries for genuinely silent passages.
    let power = energy(mix, &edges);
    let reference = quantile(&power, 0.90) + 1e-12;
    let mut dynamics = intensity(&power);
    if let Some(s) = stems {
        let drum = intensity(&energy(&s.drums, &edges));
        for (v, d) in dynamics.iter_mut().zip(drum) {
            *v = 0.68 * *v + 0.32 * d;
        }
    }
    let start = if bass_sd > 0.09 * mix_sd {
        pickup(bass, &edges)
    } else {
        0
    };
    let beats = (0..times.len())
        .map(|i| {
            let level = 10.0 * (1e-12 + power[i] / reference).log10();
            let state = path[i];
            let [r, t, f] = triad(state);
            let play = pitched[i] && level > -47.0 && i >= start;
            let chord = if !play {
                "-".to_owned()
            } else if state < 12 {
                NAMES[r].to_owned()
            } else {
                format!("{}m", NAMES[r])
            };
            let mut inversion = None;
            if stems.is_some() && play && low[i].reliability > 0.68 {
                let notes = &low[i].notes;
                let pc = argmax(notes);
                if (pc == t || pc == f) && notes[pc] > 0.52 && notes[pc] > 2.0 * notes[r] {
                    inversion = Some(NAMES[pc].to_owned());
                }
            }
            Beat {
                t: round_to(times[i], 100_000.0),
                chord,
                group: groups[i],
                level: round_to(level, 100.0),
                intensity: round_to(dynamics[i], 1_000.0),
                groove: Some(groove[i]),
                bass: inversion,
                unpitched: !pitched[i],
                ..Beat::default()
            }
        })
        .collect();
    (beats, key, offset)
}
