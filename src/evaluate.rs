//! Offline comparison on the recording timeline. Silent agreement contributes
//! neither matching time nor reference time.
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::VecDeque;

use crate::{
    arranger,
    chart::{Chart, TUNING},
    edit,
};

fn labels(c: &Chart, t: f64) -> (Option<i32>, Option<&str>) {
    if t >= c.duration {
        return (None, None);
    }
    let pitch = c
        .melody
        .partition_point(|n| n.t <= t)
        .checked_sub(1)
        .map(|i| &c.melody[i])
        .filter(|n| t < n.end)
        .map(|n| n.midi);
    let chord = c
        .beats
        .partition_point(|b| b.t <= t)
        .checked_sub(1)
        .map(|i| c.beats[i].chord.as_str())
        .filter(|&name| name != "-");
    (pitch, chord)
}

#[derive(Default)]
struct Agreement {
    matched: f64,
    sounding: f64,
}

impl Agreement {
    fn add<T: PartialEq>(&mut self, a: Option<T>, b: Option<T>, span: f64) {
        if a.is_some() || b.is_some() {
            self.sounding += span;
            if a == b {
                self.matched += span;
            }
        }
    }

    fn ratio(&self) -> Option<f64> {
        if self.sounding == 0.0 {
            None
        } else {
            Some(self.matched / self.sounding)
        }
    }
}

fn timeline(reference: &Chart, actual: &Chart) -> (Agreement, Agreement, f64) {
    let mut times = vec![0.0];
    for c in [reference, actual] {
        times.push(c.duration);
        times.extend(c.beats.iter().map(|b| b.t));
        for n in &c.melody {
            times.extend([n.t, n.end.min(c.duration)]);
        }
    }
    times.sort_unstable_by(f64::total_cmp);
    times.dedup();
    let mut pitches = Agreement::default();
    let mut chords = Agreement::default();
    let mut octaves = 0.0;
    for pair in times.windows(2) {
        let span = pair[1] - pair[0];
        let (a, chord_a) = labels(reference, pair[0]);
        let (b, chord_b) = labels(actual, pair[0]);
        pitches.add(a, b, span);
        chords.add(chord_a, chord_b, span);
        if let (Some(a), Some(b)) = (a, b)
            && a != b
            && (a - b) % 12 == 0
        {
            octaves += span;
        }
    }
    (pitches, chords, octaves)
}

fn attacks(reference: &Chart, actual: &Chart) -> (usize, Option<f64>) {
    let mut times: [VecDeque<f64>; 128] = std::array::from_fn(|_| VecDeque::new());
    for n in &actual.melody {
        times[n.midi as usize].push_back(n.t);
    }
    let mut matched = 0;
    let mut errors = 0.0;
    let tolerance = 0.080 + 1e-9;
    for n in &reference.melody {
        let candidates = &mut times[n.midi as usize];
        while candidates.front().is_some_and(|&t| t < n.t - tolerance) {
            candidates.pop_front();
        }
        if let Some(t) = candidates.pop_front_if(|t| *t <= n.t + tolerance) {
            matched += 1;
            errors += (n.t - t).abs();
        }
    }
    let mae = if matched > 0 {
        Some(errors * 1000.0 / matched as f64)
    } else {
        None
    };
    (matched, mae)
}

fn playability(chart: &Chart) -> (usize, usize) {
    let settings = chart.performance.as_ref();
    let style = settings
        .and_then(|value| value["style"].as_str())
        .unwrap_or("auto");
    let seed = settings
        .and_then(|value| value["seed"].as_i64())
        .unwrap_or(7712);
    let mut plan = arranger::plan(chart, style, seed);
    let shifts = plan
        .lead
        .windows(2)
        .filter(|pair| {
            let a = pair[0].midi - TUNING[pair[0].string];
            let b = pair[1].midi - TUNING[pair[1].string];
            a != 0 && b != 0 && pair[1].t - pair[0].t < 0.25 && (a - b).abs() >= 5
        })
        .count();
    let mut conflicts = 0;
    for part in [&mut plan.lead, &mut plan.backing] {
        let mut ringing = [0.0f64; 7];
        part.sort_by(|a, b| a.t.total_cmp(&b.t));
        for note in part {
            let end = &mut ringing[note.string];
            conflicts += usize::from(*end > note.t + 0.025);
            *end = end.max(note.stop);
        }
    }
    (shifts, conflicts)
}

pub fn compare(reference: &Chart, actual: &Chart) -> Result<Value> {
    edit::validate(reference)?;
    edit::validate(actual)?;
    ensure!(
        (reference.duration - actual.duration).abs() <= 0.1
            && reference.excerpt_start.unwrap_or(0.0) == actual.excerpt_start.unwrap_or(0.0),
        "请使用同一起点、同一时长的参考编配和待测编配。"
    );
    let (pitches, chords, octave_errors) = timeline(reference, actual);
    let (matched, onset_error) = attacks(reference, actual);
    let (shifts, conflicts) = playability(actual);
    Ok(json!({
        "pitch_accuracy": pitches.ratio(),
        "chord_accuracy": chords.ratio(),
        "octave_error_seconds": octave_errors,
        "matched_notes": matched,
        "missed_notes": reference.melody.len() - matched,
        "extra_notes": actual.melody.len() - matched,
        "onset_mae_ms": onset_error,
        "rapid_fret_shifts": shifts,
        "string_overlaps": conflicts,
    }))
}
