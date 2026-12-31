//! Synthetic regression cases from the original workshop, quality and
//! pipeline suites, plus numerical checks against the reference analysis.

use super::*;
use crate::analysis::SR;
use crate::chart::Chart;
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::f64::consts::TAU;

fn grid(seconds: usize) -> Vec<f64> {
    (0..2 * seconds).map(|i| i as f64 * 0.5).collect()
}

fn synth(seconds: usize, sample: impl Fn(f64) -> f64) -> Vec<f32> {
    (0..seconds * SR)
        .map(|i| sample(i as f64 / SR as f64) as f32)
        .collect()
}

fn sine(midi: f64, t: f64) -> f64 {
    (TAU * 440.0 * ((midi - 69.0) / 12.0).exp2() * t).sin()
}

fn major(root: f64, t: f64) -> f64 {
    0.12 * (sine(root, t)
        + 0.55 * sine(root + 4.0, t)
        + 0.9 * sine(root + 7.0, t)
        + 0.3 * sine(root + 12.0, t))
}

#[test]
fn centered_resampling_and_phase_inverted_stereo() {
    // scipy.signal.resample_poly(arange(32, dtype=float32), 1, 4)
    let ramp: Vec<_> = (0..32).map(|i| i as f32).collect();
    let expected = [
        0.31846368, 4.078662, 7.8121157, 12.335792, 15.490252, 20.83072, 22.661371, 30.694593,
    ];
    let down = downsample(&ramp);
    assert_eq!(down.len(), expected.len());
    for (&v, want) in down.iter().zip(expected) {
        assert!((v - want).abs() < 5e-6);
    }
    let inverted: Vec<_> = ramp.iter().map(|&v| [v, -v]).collect();
    assert_eq!(mono(&inverted), down);
    let stereo: Vec<_> = ramp.iter().map(|&v| [v, 0.0]).collect();
    assert_eq!(
        mono(&stereo),
        down.iter().map(|v| v * 0.5).collect::<Vec<_>>()
    );
    assert_eq!(downsample(&ramp[..29]).len(), 8);
}

fn noisy_input(seed: u64, sample: impl Fn(f64, f64) -> f64) -> Vec<f32> {
    let mut rng = StdRng::seed_from_u64(seed);
    let stereo: Vec<_> = (0..6 * 44100)
        .map(|i| {
            let radius = (-2.0 * (1.0 - rng.random::<f64>()).ln()).sqrt();
            let noise = radius * (TAU * rng.random::<f64>()).cos();
            [sample(i as f64 / 44100.0, noise) as f32; 2]
        })
        .collect();
    mono(&stereo)
}

#[test]
fn noise_and_unpitched_clicks_are_rejected_even_with_a_pulse() {
    for clicks in [false, true] {
        let wave = noisy_input(11, |t, noise| {
            if !clicks || t % 0.5 < 0.03 {
                noise * 0.04
            } else {
                0.0
            }
        });
        assert_eq!(pitched_beats(&wave, &[0.0, 6.0]), [false]);
        let (times, _, _) = pulse(&wave, None, 6.0, Some(120.0));
        let (beats, _, _) = triad_path(&times, 6.0, &wave, None);
        assert!(beats.iter().all(|b| b.unpitched && b.chord == "-"));
    }
}

#[test]
fn audible_tone_survives_noise_and_unpitched_intro() {
    let wave = noisy_input(12, |t, noise| {
        noise * 0.03 + if t >= 2.0 { 0.25 * sine(57.0, t) } else { 0.0 }
    });
    assert_eq!(pitched_beats(&wave, &[0.0, 6.0]), [true]);
    let (times, _, _) = pulse(&wave, None, 6.0, Some(120.0));
    let (beats, _, _) = triad_path(&times, 6.0, &wave, None);
    assert!(
        beats
            .iter()
            .filter(|b| b.t < 1.4)
            .all(|b| b.unpitched && b.chord == "-")
    );
    assert!(
        beats
            .iter()
            .filter(|b| b.t > 2.1)
            .all(|b| !b.unpitched && b.chord != "-")
    );
}

#[test]
fn clear_quiet_modulation_outweighs_the_louder_opening_key() {
    let roots = [0, 5, 7, 0, 6, 11, 1, 6, 8, 1, 6, 11];
    let wave = synth(12, |t| {
        let root = 48.0 + roots[t as usize] as f64;
        major(root, t.fract()) * if t < 4.0 { 1.0 } else { 0.02 }
    });
    let (beats, _, _) = triad_path(&grid(12), 12.0, &wave, None);
    for (i, beat) in beats.iter().enumerate() {
        assert_eq!(beat.chord, NAMES[roots[i / 2]], "beat {i}");
        if i >= 8 {
            assert!(beat.level < -30.0);
        }
    }
}

#[test]
fn low_register_and_breaths_with_a_stronger_second_harmonic() {
    let pitches = [40, 43, 45, 50, 56, 59, 63, 68, 71, 75];
    for (strength, expected) in [(0.0, 0.00177248), (1.35, 0.00062299), (2.0, 0.00039898)] {
        let wave = synth(10, |t| {
            let pitch = f64::from(pitches[t as usize]);
            let phase = TAU * 440.0 * ((pitch - 69.0) / 12.0).exp2() * t.fract();
            let sound = phase.sin() + strength * (2.0 * phase).sin() + 0.23 * (3.0 * phase).sin();
            sound * ((0.86 - t.fract()) * 30.0).clamp(0.0, 1.0) * 0.13
        });
        let (beats, key, tune) = triad_path(&grid(10), 10.0, &wave, None);
        assert_eq!(NAMES[key], "D");
        assert!((tune - expected).abs() < 1e-6);
        assert!(beats.iter().all(|beat| !beat.unpitched));
        assert_eq!(beats[0].chord, "Em");
        assert_eq!(beats[19].chord, "B");
    }
}

#[test]
fn change_phase_detects_three_beat_groups() {
    let roots = [0, 5, 7, 0, 5, 7, 0, 5];
    let wave = synth(12, |t| {
        let root = 48.0 + roots[(t / 1.5) as usize] as f64;
        [0.0, 4.0, 7.0, 12.0]
            .iter()
            .map(|interval| 0.08 * sine(root + interval, t))
            .sum()
    });
    let (beats, key, _) = triad_path(&grid(12), 12.0, &wave, None);
    assert_eq!(key, 0);
    for (i, beat) in beats.iter().enumerate() {
        assert_eq!(beat.group, i % 3 == 0);
        assert_eq!(beat.chord, NAMES[roots[i / 3]]);
    }
}

#[test]
fn drums_refine_pulse_and_upbeat_accents_while_allowing_tempo_override() {
    let guitar = synth(12, |t| 0.1 * sine(57.0, t) * (-12.0 * (t % 0.5)).exp());
    let drums = synth(12, |t| {
        let phase = t % 0.5;
        let late = (phase - 0.25 - 0.032).rem_euclid(0.5);
        (TAU * 800.0 * t).cos() * ((-140.0 * phase).exp() + 0.4 * (-140.0 * late).exp())
    });
    let mix: Vec<_> = guitar.iter().zip(&drums).map(|(a, b)| a + b).collect();
    let s = Stems {
        guitar,
        drums,
        ..Stems::default()
    };
    let (times, bpm, quality) = pulse(&mix, Some(&s), 12.0, None);
    assert_eq!(times.len(), 24);
    assert!((bpm - 120.09428).abs() < 0.001);
    assert!((quality - 1.37668).abs() < 0.0001);
    let (beats, key, _) = triad_path(&times, 12.0, &mix, Some(&s));
    assert_eq!(NAMES[key], "A");
    assert_eq!(beats[0].groove, Some([[1.0, 0.0031], [0.370, 0.0057]]));
    let (times, bpm, score) = pulse(&mix, Some(&s), 12.0, Some(75.0));
    assert_eq!(times.len(), 15);
    assert!((bpm - 74.85867).abs() < 0.001);
    assert_eq!(score, quality);
}

#[test]
fn pickup_inversion_tuning_and_chart_metadata_round_trip() {
    let guitar = synth(6, |t| major(48.15, t));
    let bass = synth(6, |t| {
        if t < 0.5 {
            0.0
        } else {
            0.07 * sine(if t.fract() < 0.5 { 36.15 } else { 43.15 }, t)
        }
    });
    let mix: Vec<_> = guitar.iter().zip(&bass).map(|(a, b)| a + b).collect();
    let s = Stems {
        guitar,
        bass,
        ..Stems::default()
    };
    let (beats, key, tune) = triad_path(&grid(6), 6.0, &mix, Some(&s));
    assert_eq!(key, 0);
    assert!((tune - 0.15004186).abs() < 1e-6);
    assert_eq!(beats[0].chord, "-");
    assert!(!beats[0].unpitched);
    assert_eq!(beats[1].chord, "C");
    assert_eq!(beats[1].bass.as_deref(), Some("G"));
    assert_eq!(beats[2].bass, None);
    let mut chart = Chart {
        version: 1,
        duration: 6.0,
        major_scale: NAMES[key].to_owned(),
        bpm: 120.0,
        beats,
        ..Chart::default()
    };
    chart
        .extra
        .insert("tuning_cents".into(), serde_json::json!(tune * 100.0));
    chart.beats[1]
        .extra
        .insert("arc".into(), serde_json::json!([0.12, 0.7]));
    let data = serde_json::to_vec(&chart).unwrap();
    assert_eq!(chart, serde_json::from_slice(&data).unwrap());
}

#[test]
fn silent_instrument_stems_fall_back_to_vocals_without_nan() {
    let tone = synth(6, |t| sine(57.0, t));
    let zero = vec![0.0; tone.len()];
    let mut s = Stems {
        vocals: tone.clone(),
        other: zero.clone(),
        drums: zero.clone(),
        bass: zero.clone(),
        guitar: zero.clone(),
        piano: zero.clone(),
    };
    let (t, bpm, quality) = pulse(&tone, Some(&s), 6.0, Some(120.0));
    assert!(bpm.is_finite() && quality.is_finite());
    let (beats, key, tune) = triad_path(&t, 6.0, &tone, Some(&s));
    assert_eq!(NAMES[key], "A");
    assert!(tune.abs() < 0.01);
    assert!(beats.iter().all(|b| !b.unpitched && b.chord != "-"));

    s.vocals.fill(0.0);
    let (t, bpm, quality) = pulse(&zero, Some(&s), 6.0, None);
    assert_eq!(quality, 0.0);
    assert!((bpm - 96.20839).abs() < 1e-5);
    let (beats, key, tune) = triad_path(&t, 6.0, &zero, Some(&s));
    assert_eq!((beats.len(), key, tune), (10, 0, 0.0));
    for b in beats {
        assert!(b.unpitched && b.chord == "-");
        assert_eq!((b.level, b.intensity), (-120.0, 0.0));
        assert_eq!(b.groove, Some([[0.0; 2]; 2]));
        let saved = serde_json::to_vec(&b).unwrap();
        assert_eq!(b, serde_json::from_slice(&saved).unwrap());
    }
}
