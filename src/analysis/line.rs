//! Trace a dominant pitch, then decide which attacks and brief turns make notes.
//! The two decisions stay separate so a repeated vowel can rearticulate a note
//! without turning every cycle of vibrato into another pluck.

use super::{FPS, SR, Stems, harmony::flux, round_to};
use crate::chart::{Beat, Note, TOP_NOTE};
use contour::follow;
use segments::{segments, vocal_turns};
use signal::{gaussian, interp, max_filter, quantile, std_dev};

mod contour;
mod segments;
mod signal;
#[cfg(test)]
mod tests;
mod voice;

const STEP: f64 = 0.015;
const LOW: i32 = 40;
const HIGH: i32 = 96;
const PITCHES: usize = (HIGH - LOW + 1) as usize;

fn time(i: usize) -> f64 {
    i as f64 * STEP
}

fn index(t: f64) -> usize {
    (t / STEP).round_ties_even() as usize
}

fn in_scale(midi: i32, key: usize) -> bool {
    matches!(
        (midi - key as i32).rem_euclid(12),
        0 | 2 | 4 | 5 | 7 | 9 | 11
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Voice,
    Fill,
    Solo,
}

struct Track {
    seq: Vec<i32>,
    loud: Vec<f64>,
    // Continuous voice pitch in semitones; zero means insufficient evidence.
    f0: Vec<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
struct Event {
    t: f64,
    end: f64,
    midi: i32,
    velocity: f64,
    voice: bool,
    attack: f64,
}

impl From<Event> for Note {
    fn from(e: Event) -> Self {
        Self {
            t: round_to(e.t, 1e5),
            end: round_to(e.end, 1e5),
            midi: e.midi,
            velocity: round_to(e.velocity, 1e3),
            source: if e.voice { "voice" } else { "instrument" }.into(),
            attack: Some(round_to(e.attack, 1e3)),
            ..Self::default()
        }
    }
}

fn runs<T: Copy + Eq>(seq: &[T]) -> Vec<(usize, usize, T)> {
    let mut end = 0;
    seq.chunk_by(|a, b| a == b)
        .map(|span| {
            let start = end;
            end += span.len();
            (start, end, span[0])
        })
        .collect()
}

// Bridge brief consonants, slides and octave errors. Each pass uses the
// boundaries as they were at its start, even when adjacent runs both change.
fn deglitch(seq: &mut [i32], voice: bool) {
    for _ in 0..2 {
        for &[(l, _, p), (a, b, n), (_, r, q)] in runs(seq).array_windows::<3>() {
            let short = match (n, voice) {
                (0, _) => 5,
                (_, true) => 6,
                (_, false) => 7,
            };
            if p == q && p != 0 && b - a <= short {
                seq[a..b].fill(p);
            } else if n != 0 && b - a < if voice { 8 } else { 7 } {
                seq[a..b].fill(if (a - l >= r - b && p != 0) || q == 0 {
                    p
                } else {
                    q
                });
            } else if (n == 0 && p != 0 && q != 0 && b - a <= 3)
                || (n != 0 && (p - n).abs() == 12 && b - a < 14)
            {
                seq[a..b].fill(p);
            }
        }
    }
}

fn register(notes: &mut [Event]) {
    if notes.is_empty() {
        return;
    }
    // An instrumental solo stays in its recorded octave whenever it fits.
    if notes.iter().all(|n| !n.voice)
        && let Some(drop) = [0, 12, 24].into_iter().find(|&drop| {
            notes
                .iter()
                .all(|n| (LOW..=TOP_NOTE).contains(&(n.midi - drop)))
        })
    {
        for n in notes {
            n.midi -= drop;
        }
        return;
    }

    // Minimise octave seams across each phrase, relaxing continuity after a rest.
    const SHIFTS: [i32; 5] = [-24, -12, 0, 12, 24];
    let intrinsic = |midi: i32| {
        SHIFTS.map(|shift| {
            let m = midi + shift;
            0.0018 * (m - 61).pow(2) as f64
                + if shift == 0 { 0.0 } else { 0.18 }
                + if (46..=75).contains(&m) { 0.0 } else { 15.0 }
                + if (49..=73).contains(&m) { 0.0 } else { 0.35 }
        })
    };
    let mut cost = intrinsic(notes[0].midi);
    let mut route = vec![[0; 5]; notes.len()];
    for i in 1..notes.len() {
        let factor = if notes[i].t - notes[i - 1].end > 0.50 {
            0.18
        } else {
            1.0
        };
        let mut next = intrinsic(notes[i].midi);
        for (j, &shift) in SHIFTS.iter().enumerate() {
            let mut best = f64::INFINITY;
            for (k, &previous) in SHIFTS.iter().enumerate() {
                let jump = (notes[i - 1].midi + previous - notes[i].midi - shift).abs();
                let seam = if previous == shift { 0.0 } else { 0.12 };
                let score = cost[k] + factor * (seam + 0.019 * (jump as f64).powf(1.7));
                if score < best {
                    best = score;
                    route[i][j] = k;
                }
            }
            next[j] += best;
        }
        cost = next;
    }
    let mut j = (0..5).min_by(|&a, &b| cost[a].total_cmp(&cost[b])).unwrap();
    for i in (0..notes.len()).rev() {
        notes[i].midi += SHIFTS[j];
        j = route[i][j];
    }
}

// Renew a still sounding solo on a chord change, or on the pulse for long
// holds. Use uncompensated level so a natural fade never causes a new pluck.
fn sustain_solo(notes: Vec<Event>, loud: &[f64], beats: &[Beat]) -> Vec<Event> {
    let mut result = Vec::with_capacity(notes.len());
    for mut n in notes {
        if !n.voice && n.end - n.t > 2.0 && n.velocity >= 0.54 {
            let initial = quantile(&loud[index(n.t)..index(n.t + 0.30)], 0.5);
            let velocity = n.velocity;
            while n.end - n.t > 2.0 {
                let start = beats.partition_point(|b| b.t < n.t + 0.86);
                let end = beats.partition_point(|b| b.t <= (n.end - 0.55).min(n.t + 2.55));
                let change = (start.max(1)..end).find(|&i| beats[i - 1].chord != beats[i].chord);
                let distance = |i: usize| (beats[i].t - n.t - 2.15).abs();
                let Some(i) = change.or_else(|| {
                    if n.end - n.t <= 3.10 {
                        return None;
                    }
                    (start..end).min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
                }) else {
                    break;
                };
                let at = beats[i].t;
                let k = index(at);
                if quantile(&loud[k - 5..k + 8], 0.5) < (-15.0_f64).max(initial - 8.0) {
                    break;
                }
                result.push(Event { end: at, ..n });
                n.t = at;
                n.velocity = 0.92 * velocity;
                n.attack = 0.35;
            }
        }
        result.push(n);
    }
    result
}

fn clean(mut notes: Vec<Event>, duration: f64) -> Vec<Event> {
    notes.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut result: Vec<Event> = Vec::with_capacity(notes.len());
    for (i, mut n) in notes.iter().copied().enumerate() {
        let next = notes.get(i + 1).map_or(duration, |next| next.t);
        n.end = n.end.min(next).min(duration);
        if n.end - n.t < 0.089 {
            continue;
        }
        if let Some(prev) = result.last_mut()
            && prev.midi == n.midi
            && prev.end - prev.t < 0.097
            && n.t - prev.end < 0.067
        {
            prev.end = n.end;
        } else {
            result.push(n);
        }
    }
    result
}

/// Find the sung line, filling longer breaks from the instrumental stems.
/// Without separated stems the mix is treated as a solo instrument.
pub fn extract(
    mix: &[f32],
    stems: Option<&Stems>,
    beats: &[Beat],
    key: usize,
    offset: f64,
    duration: f64,
) -> Vec<Note> {
    if mix.is_empty() || beats.is_empty() || !duration.is_finite() || duration <= 0.001 {
        return Vec::new();
    }
    let frames = ((duration - 0.001) / STEP).ceil() as usize;
    let mut grid: Vec<_> = beats.iter().map(|b| b.t).collect();
    grid.push(duration);
    let level: Vec<_> = beats.iter().map(|b| b.level).collect();
    let centers: Vec<_> = grid.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
    let floor: Vec<_> = level
        .iter()
        .map(|db| (-db - 3.0).clamp(0.0, 29.0))
        .collect();
    let floor = gaussian(&floor, 0.86);
    let compensation: Vec<_> = (0..frames)
        .map(|i| interp(time(i), &centers, &floor))
        .collect();

    let reference = std_dev(mix);
    let mut notes = Vec::new();
    let mut avoid = vec![false; frames];
    if let Some(s) = stems
        && std_dev(&s.vocals) > 0.035 * reference
    {
        let mut track = follow(&s.vocals, Part::Voice, key, offset, &grid, &compensation);
        deglitch(&mut track.seq, true);
        notes = segments(&s.vocals, &mut track, Part::Voice, &grid);
        notes = vocal_turns(notes, &track.f0, key);
        // Keep short internal breaths clear of incidental instrumental fills.
        for (a, b, n) in runs(&track.seq) {
            if n != 0 || (time(b - a) < 2.9 && a != 0 && b < frames) {
                avoid[a..b].fill(true);
            }
        }
        avoid = max_filter(&avoid, 12, 11);
    }

    let mut solo_level = None;
    if !avoid.iter().all(|&blocked| blocked) {
        let joined = stems.map(|s| {
            let mut inst = vec![0.0; mix.len()];
            for stem in [&s.other, &s.piano, &s.guitar] {
                for (out, sample) in inst.iter_mut().zip(stem) {
                    *out += sample;
                }
            }
            inst
        });
        let mut inst = joined.as_deref().unwrap_or(mix);
        let mut volume = joined.as_deref().map_or(reference, std_dev);
        if volume < 0.03 * reference && notes.is_empty() {
            inst = mix;
            volume = reference;
        }
        if volume > 0.018 * reference {
            let part = if notes.is_empty() {
                Part::Solo
            } else {
                Part::Fill
            };
            let mut track = follow(inst, part, key, offset, &grid, &compensation);
            let starts = &grid[..beats.len()];
            for (i, blocked) in avoid.iter_mut().enumerate() {
                let t = time(i);
                let beat = starts.partition_point(|&b| b <= t).saturating_sub(1);
                *blocked |= beats[beat].unpitched;
                if *blocked || interp(t, starts, &level) < -47.0 {
                    track.seq[i] = 0;
                }
            }
            deglitch(&mut track.seq, false);
            for (pitch, blocked) in track.seq.iter_mut().zip(avoid) {
                if blocked {
                    *pitch = 0;
                }
            }
            notes.extend(segments(inst, &mut track, part, &grid));
            if part == Part::Solo {
                for (loud, boost) in track.loud.iter_mut().zip(compensation) {
                    *loud -= boost;
                }
                solo_level = Some(track.loud);
            }
        }
    }
    let mut notes = clean(notes, duration);
    register(&mut notes);
    if let Some(loud) = solo_level {
        notes = sustain_solo(notes, &loud, beats);
    }
    notes.into_iter().map(Note::from).collect()
}
