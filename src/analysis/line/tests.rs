use super::*;
use crate::analysis::harmony::{pulse, triad_path};
use std::f64::consts::TAU;

fn wave(seconds: usize, mut sample: impl FnMut(f64) -> f64) -> Vec<f32> {
    (0..seconds * SR)
        .map(|i| sample(i as f64 / SR as f64) as f32)
        .collect()
}

fn beats(seconds: usize, chord: &str, level: f64) -> Vec<Beat> {
    (0..seconds * 2)
        .map(|i| Beat {
            t: i as f64 / 2.0,
            chord: chord.into(),
            group: i % 2 == 0,
            intensity: 0.4,
            level,
            ..Beat::default()
        })
        .collect()
}

fn detect(samples: Vec<f32>, vocal: bool) -> Vec<Note> {
    let seconds = samples.len() / SR;
    let mut stems = Stems::default();
    if vocal {
        stems.vocals = samples.clone();
    } else {
        stems.guitar = samples.clone();
    }
    let notes = extract(
        &samples,
        Some(&stems),
        &beats(seconds, "A", -4.0),
        9,
        0.0,
        seconds as f64,
    );
    for n in &notes {
        assert!((LOW..=TOP_NOTE).contains(&n.midi));
        assert!(n.t >= 0.0 && n.end > n.t && n.end <= seconds as f64);
        assert!(n.velocity.is_finite() && n.attack.unwrap().is_finite());
    }
    assert!(notes.windows(2).all(|w| w[0].end <= w[1].t));
    notes
}

fn phrase(pitches: &[i32], detune: f64) -> Vec<f32> {
    let mut phase = 0.0;
    wave(pitches.len(), |t| {
        let f = 440.0 * ((pitches[t as usize] as f64 + detune - 69.0) / 12.0).exp2();
        phase += f * TAU / SR as f64;
        phase.sin() + 0.24 * (2.0 * phase).sin() + 0.15 * (3.0 * phase).sin()
    })
}

fn pitches(notes: &[Note]) -> Vec<i32> {
    notes.iter().map(|n| n.midi).collect()
}

fn sources(notes: &[Note]) -> Vec<&str> {
    notes.iter().map(|n| n.source.as_str()).collect()
}

fn onsets(notes: &[Note], expected: &[f64], tolerance: f64) {
    assert_eq!(notes.len(), expected.len(), "{notes:?}");
    for (n, t) in notes.iter().zip(expected) {
        assert!((n.t - t).abs() <= tolerance, "expected {t}, got {n:?}");
    }
}

fn event(midi: i32, end: f64) -> Event {
    Event {
        t: 0.0,
        end,
        midi,
        velocity: 1.0,
        voice: true,
        attack: 0.8,
    }
}

#[test]
fn sung_phrase_keeps_its_onsets_and_smooths_the_octave() {
    let notes = detect(phrase(&[62, 53, 55, 57, 58, 60], 0.0), true);
    assert_eq!(pitches(&notes), [50, 53, 55, 57, 58, 60]);
    onsets(&notes, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0], 0.06);
}

#[test]
fn instrumental_descending_sixth_keeps_its_direction() {
    let played = [62, 53, 55, 57, 58, 60];
    let notes = detect(phrase(&played, 0.0), false);
    assert_eq!(pitches(&notes), played);
    onsets(&notes, &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0], 0.06);
}

#[test]
fn high_instrumental_run_folds_once_without_flipping_intervals() {
    let played = [80, 81, 83, 85, 83, 81];
    let notes = detect(phrase(&played, 0.0), false);
    assert_eq!(pitches(&notes), played.map(|p| p - 12));
}

#[test]
fn high_vocal_phrase_stays_in_the_vocal_part() {
    let notes = detect(phrase(&[80, 81, 83, 85, 83, 81], 0.0), true);
    assert_eq!(sources(&notes), ["voice"; 6]);
    assert_eq!(pitches(&notes), [68, 69, 71, 73, 71, 69]);
}

#[test]
fn quiet_vowel_changes_rearticulate_one_pitch() {
    let samples = wave(5, |t| {
        let p = TAU * 220.0 * t;
        let dark = p.sin() + 0.28 * (2.0 * p).sin() + 0.21 * (3.0 * p).sin();
        let bright = 0.72 * p.sin() + 0.68 * (3.0 * p).sin() + 0.24 * (4.0 * p).sin();
        let vowel = if t % 1.0 >= 0.5 { bright } else { dark };
        vowel * (0.78 + 14.0 * ((t + 0.25) % 0.5 - 0.25).abs()).min(1.0)
    });
    let notes = detect(samples, true);
    assert_eq!(pitches(&notes), [57; 10]);
    onsets(
        &notes,
        &[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5],
        0.055,
    );
    assert!((notes[1].velocity - 0.927).abs() < 0.002);
    assert!((notes[1].attack.unwrap() - 0.400).abs() < 0.003);
}

#[test]
fn vibrato_is_not_a_row_of_plucks() {
    let samples = wave(5, |t| {
        let p = TAU * 220.0 * t + 0.55 * (TAU * 5.4 * t).sin();
        (p.sin() + 0.28 * (2.0 * p).sin() + 0.21 * (3.0 * p).sin())
            * (0.9 + 0.09 * (TAU * 4.8 * t).sin())
    });
    assert_eq!(pitches(&detect(samples, true)), [57]);
}

#[test]
fn octave_glitch_is_removed_before_splitting_syllables() {
    for jump in [12, -12] {
        let mut seq = [vec![60; 30], vec![60 + jump; 7], vec![60; 30]].concat();
        deglitch(&mut seq, true);
        assert_eq!(seq, [60; 67]);
        let mut seq = [vec![60; 30], vec![60 + jump; 30], vec![60; 30]].concat();
        let original = seq.clone();
        deglitch(&mut seq, true);
        assert_eq!(seq, original);
    }
}

#[test]
fn repeated_pitch_after_a_breath_keeps_its_attack() {
    let samples = wave(4, |t| {
        if (1.5..=2.5).contains(&t) {
            0.0
        } else {
            (TAU * 220.0 * t).sin()
        }
    });
    let notes = detect(samples, true);
    assert_eq!(pitches(&notes), [57, 57]);
    assert!((notes[0].end - 1.5).abs() <= 0.045);
    assert!((notes[1].t - 2.5).abs() <= 0.045);
}

#[test]
fn turn_needs_a_continuous_voiced_arc() {
    let trace = |peak| {
        let mut pitch = [60.0; 70];
        for j in 0..11 {
            pitch[25 + j] = interp(j as f64, &[0., 3., 7., 10.], &[60., peak, peak, 60.]);
        }
        vocal_turns(vec![event(60, 1.0)], &pitch, 0)
            .iter()
            .map(|n| n.midi)
            .collect::<Vec<_>>()
    };
    assert_eq!(trace(64.0), [60, 64, 60]);
    assert_eq!(trace(61.0), [60]);
    assert_eq!(trace(72.0), [60]);
}

#[test]
fn weak_octave_break_does_not_split_register() {
    let mut notes: Vec<_> = [61, 54, 65, 64, 66]
        .into_iter()
        .enumerate()
        .map(|(i, m)| Event {
            t: i as f64 * 0.3,
            velocity: 0.6,
            attack: 0.13,
            ..event(m, (i + 1) as f64 * 0.3)
        })
        .collect();
    register(&mut notes);
    assert_eq!(
        notes.iter().map(|n| n.midi).collect::<Vec<_>>(),
        [61, 66, 65, 64, 66]
    );
}

#[test]
fn chordal_instrument_serializes_with_numeric_velocities() {
    let samples = wave(4, |t| {
        [220.0, 277.18, 329.63]
            .iter()
            .map(|f| (TAU * f * t).sin())
            .sum()
    });
    let notes = detect(samples, false);
    assert!(!notes.is_empty());
    let json = serde_json::to_value(notes).unwrap();
    assert!(
        json.as_array()
            .unwrap()
            .iter()
            .all(|n| n["velocity"].is_number())
    );
}

fn with_fill(resume: f64) -> (Vec<f32>, Stems) {
    let vocals = wave(6, |t| {
        if (2.0..resume).contains(&t) {
            0.0
        } else {
            0.25 * (TAU * 220.0 * t).sin()
        }
    });
    let guitar = wave(6, |t| {
        let f = if t < 3.0 { 440.0 } else { 493.883 };
        if (2.0..resume).contains(&t) {
            0.25 * (TAU * f * t).sin()
        } else {
            0.0
        }
    });
    let mix = vocals.iter().zip(&guitar).map(|(a, b)| a + b).collect();
    let silence = vec![0.0; vocals.len()];
    (
        mix,
        Stems {
            vocals,
            guitar,
            bass: silence.clone(),
            piano: silence.clone(),
            drums: silence.clone(),
            other: silence,
        },
    )
}

#[test]
fn short_vocal_rest_does_not_admit_a_guitar_fill() {
    let (mix, stems) = with_fill(4.0);
    let (times, _, _) = pulse(&mix, Some(&stems), 6.0, Some(120.0));
    let (beats, key, offset) = triad_path(&times, 6.0, &mix, Some(&stems));
    let notes = extract(&mix, Some(&stems), &beats, key, offset, 6.0);
    assert_eq!(sources(&notes), ["voice", "voice"]);
    assert_eq!(pitches(&notes), [57, 57]);
    onsets(&notes, &[0.01971, 4.01064], 0.003);
    assert!((notes[0].end - 2.01).abs() <= 0.01);
}

#[test]
fn long_instrumental_break_still_has_a_lead() {
    let (mix, stems) = with_fill(5.2);
    let notes = extract(&mix, Some(&stems), &beats(6, "E", -12.0), 9, 0.0, 6.0);
    assert_eq!(
        sources(&notes),
        ["voice", "instrument", "instrument", "voice"]
    );
    assert!(notes[1..3].iter().all(|n| 2.0 < n.t && n.t < 5.2));
    assert_eq!(pitches(&notes), [57, 57, 59, 57]);
}

#[test]
fn sung_octave_placement_and_onsets_match_the_original_phrase() {
    let samples = phrase(&[60, 60, 67, 67, 60, 60], 0.0);
    let stems = Stems {
        vocals: samples.clone(),
        ..Stems::default()
    };
    let notes = extract(&samples, Some(&stems), &beats(6, "E", -12.0), 9, 0.0, 6.0);
    assert_eq!(pitches(&notes), [60, 55, 60]);
    onsets(&notes, &[0.0077, 2.00595, 4.0042], 0.003);
}

#[test]
fn low_register_and_breaths_survive_a_stronger_second_harmonic() {
    let played = [40, 43, 45, 50, 56, 59, 63, 68, 71, 75];
    let times: Vec<_> = (0..20).map(|i| i as f64 * 0.5).collect();
    for strength in [0.0, 1.35, 2.0] {
        let samples = wave(10, |t| {
            let f = 440.0 * ((played[t as usize] as f64 - 69.0) / 12.0).exp2();
            let phase = TAU * f * t.fract();
            (phase.sin() + strength * (2.0 * phase).sin() + 0.23 * (3.0 * phase).sin())
                * ((0.86 - t.fract()) * 30.0).clamp(0.0, 1.0)
                * 0.13
        });
        let (beats, key, offset) = triad_path(&times, 10.0, &samples, None);
        let notes = extract(&samples, None, &beats, key, offset, 10.0);
        assert_eq!(pitches(&notes), played, "second harmonic {strength}");
        for (i, n) in notes.iter().enumerate() {
            assert!(
                (n.t - i as f64).abs() <= 0.04 && n.end < i as f64 + 0.91,
                "{n:?}"
            );
        }
    }
}

#[test]
fn repeated_instrument_notes_keep_the_gap() {
    let samples = wave(4, |t| {
        if t.fract() < 0.86 {
            0.2 * (TAU * 220.0 * t).sin()
        } else {
            0.0
        }
    });
    let times: Vec<_> = (0..8).map(|i| i as f64 * 0.5).collect();
    let (beats, key, offset) = triad_path(&times, 4.0, &samples, None);
    let notes = extract(&samples, None, &beats, key, offset, 4.0);
    assert_eq!(pitches(&notes), [57; 4]);
    assert!(notes.windows(2).all(|w| w[1].t - w[0].end > 0.08));
}

#[test]
fn moderate_hold_needs_no_renewal_without_a_chord_change() {
    let n = Event {
        voice: false,
        velocity: 0.8,
        attack: 0.6,
        ..event(60, 2.6)
    };
    assert_eq!(
        sustain_solo(vec![n], &[0.0; 270], &beats(4, "C", -12.0)),
        [n]
    );
}

#[test]
fn sustained_solo_renews_on_a_beat_without_retriggering_the_singer() {
    let mut beats = beats(4, "E", -12.0);
    for b in &mut beats[2..4] {
        b.chord = "G".into();
    }
    for b in &mut beats[4..] {
        b.chord = "A".into();
    }
    let mut n = Event {
        voice: false,
        velocity: 0.84,
        attack: 0.55,
        ..event(67, 3.8)
    };
    let notes = sustain_solo(vec![n], &[-4.0; 270], &beats);
    assert_eq!(notes[0].end, 1.0);
    assert_eq!(notes.last().unwrap().end, 3.8);
    assert!(
        notes
            .iter()
            .all(|n| n.midi == 67 && beats.iter().any(|b| b.t == n.t))
    );
    assert!(notes.windows(2).all(|w| w[0].end == w[1].t));
    assert_eq!(sustain_solo(vec![n], &[-29.0; 270], &beats), [n]);
    n.voice = true;
    assert_eq!(sustain_solo(vec![n], &[-4.0; 270], &beats), [n]);
}

#[test]
fn a_clean_vocal_tone_remains_one_note() {
    let notes = detect(wave(6, |t| (TAU * 220.0 * t).sin()), true);
    assert_eq!(sources(&notes), ["voice"]);
    assert_eq!(pitches(&notes), [57]);
}

#[test]
fn repeating_phrase_retains_a_local_pitch_change_and_singer_tuning() {
    let played = [57, 59, 61, 57, 59, 61, 57, 59, 62, 57, 59, 61];
    let notes = detect(phrase(&played, 0.18), true);
    assert_eq!(pitches(&notes), played);
    for (i, n) in notes.iter().enumerate() {
        assert!((n.t - i as f64).abs() < 0.04);
    }
}

#[test]
fn repeating_phrase_stabilizes_a_brief_detour() {
    let played = [57, 59, 61].repeat(4);
    let mut phase = 0.0;
    let samples = wave(12, |t| {
        let bend = if (8.3..8.55).contains(&t) { 0.9 } else { 0.0 };
        let midi = played[t as usize] as f64 + 0.18 + bend;
        phase += TAU * 440.0 * ((midi - 69.0) / 12.0).exp2() / SR as f64;
        phase.sin() + 0.24 * (2.0 * phase).sin() + 0.15 * (3.0 * phase).sin()
    });
    assert_eq!(pitches(&detect(samples, true)), played);
}

#[test]
fn noisy_vibrato_keeps_its_period_at_frame_midpoints() {
    let mut state = 9_u32;
    let samples = wave(12, |t| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = state as f64 / 4_294_967_296.0 - 0.5;
        let p = TAU * (110.0 * t + 8.0 * t * t) + 0.9 * (TAU * 4.7 * t).sin();
        p.sin() + 0.65 * (2.0 * p).sin() + 0.3 * (3.0 * p).sin() + 0.5 * noise
    });
    let trace = voice::trace(&samples, &[1.0; 800], 0.0);
    // Original corrected pitch and autocorrelation strength on 15 ms frames
    // that fall midway between two consecutive 10 ms pitch estimates.
    for (i, midi, strength) in [
        (67, 47.126015, 0.971022),
        (83, 48.052996, 0.962444),
        (103, 48.561921, 0.970441),
        (225, 52.136185, 0.971408),
        (327, 54.678297, 0.970074),
        (703, 60.783657, 0.969138),
    ] {
        assert!(
            (trace[i].midi - midi).abs() < 0.001,
            "frame {i}: {}",
            trace[i].midi
        );
        assert!((trace[i].strength - strength).abs() < 0.0001);
    }
}

#[test]
fn autocorrelation_tracks_a_sweep_and_its_breath() {
    let samples = wave(1, |t| {
        let p = TAU * (105.0 * t + 180.0 * t * t) + 0.9 * (TAU * 4.7 * t).sin();
        if (0.4..=0.6).contains(&t) {
            0.0
        } else {
            p.sin() + 0.65 * (2.0 * p).sin() + 0.3 * (3.0 * p).sin()
        }
    });
    let trace = voice::trace(&samples, &[1.0; 67], 0.0);
    // Frequency and normalized strength from the original AC tracker.
    for (i, hz, strength) in [
        (1, 115.6610, 0.99439),
        (6, 133.7064, 0.99339),
        (15, 188.2958, 0.99611),
        (26, 247.0634, 0.94896),
        (27, 249.4784, 0.69469),
        (40, 325.3026, 0.79489),
        (50, 370.8774, 0.99862),
        (59, 424.5349, 0.99948),
        (66, 454.5285, 0.99878),
    ] {
        let measured = 440.0 * ((trace[i].midi - 69.0) / 12.0).exp2();
        assert!(
            (measured - hz).abs() < 0.08,
            "frame {i}: {measured} Hz instead of {hz}"
        );
        assert!(
            (trace[i].strength - strength).abs() < 0.002,
            "frame {i}: {}",
            trace[i].strength
        );
    }
    assert!(trace[28..40].iter().all(|p| p.strength == 0.0));
}

#[test]
fn unpitched_beats_block_instrument_notes_even_after_smoothing() {
    let samples = wave(4, |t| (TAU * 220.0 * t).sin());
    let mut grid = beats(4, "A", -4.0);
    for b in &mut grid[..4] {
        b.unpitched = true;
    }
    let notes = extract(&samples, None, &grid, 9, 0.0, 4.0);
    assert_eq!(pitches(&notes), [57]);
    assert!(notes[0].t > 1.95);
    assert!(extract(&[0.0; SR], None, &grid[..2], 9, 0.0, 1.0).is_empty());
}
