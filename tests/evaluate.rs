mod common;
use common::exercise;
use guitar_workshop::evaluate::compare;

#[test]
fn octave_misses_and_timing_errors_are_independent() {
    let mut actual = exercise();
    actual.melody[0].midi -= 12;
    actual.melody[1].t += 0.035;
    actual.melody.pop();
    actual.beats[1].chord = "Em".into();
    actual.beats[2].t += 0.25;
    let r = compare(&exercise(), &actual).unwrap();
    assert_eq!(r["missed_notes"], 2);
    assert_eq!(r["extra_notes"], 1);
    assert_eq!(r["matched_notes"], 6);
    assert_eq!(r["octave_error_seconds"], 0.4);
    assert!((r["onset_mae_ms"].as_f64().unwrap() - 35.0 / 6.0).abs() < 1e-8);
    assert!((r["pitch_accuracy"].as_f64().unwrap() - (2.4 - 0.035) / 3.2).abs() < 1e-8);
    assert_eq!(r["chord_accuracy"], 1.0 - 0.75 / 4.0);
}

#[test]
fn silence_and_offset_recordings_do_not_inflate_accuracy() {
    let mut empty = exercise();
    empty.melody.clear();
    assert!(compare(&empty, &empty).unwrap()["pitch_accuracy"].is_null());
    assert_eq!(compare(&empty, &exercise()).unwrap()["extra_notes"], 8);
    let mut changed = empty.clone();
    changed.excerpt_start = Some(12.0);
    assert!(compare(&empty, &changed).is_err());
    changed.excerpt_start = None;
    changed.duration += 2.0;
    assert!(compare(&empty, &changed).is_err());
}

#[test]
fn an_attack_can_match_only_once() {
    let mut reference = exercise();
    reference.melody.truncate(2);
    reference.melody[1].t = 0.1;
    let mut actual = reference.clone();
    actual.melody.truncate(1);
    actual.melody[0].t = 0.05;
    assert_eq!(compare(&reference, &actual).unwrap()["missed_notes"], 1);
    assert_eq!(compare(&actual, &reference).unwrap()["extra_notes"], 1);
}
