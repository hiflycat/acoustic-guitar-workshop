mod common;

use common::exercise;
use guitar_workshop::{
    chart::{Chart, Lyric, NAMES},
    edit::{correct, parse_key, transpose, validate},
};

#[test]
fn missing_and_malformed_optional_fields_are_distinct() {
    let mut chart = serde_json::json!(exercise());
    chart["lyrics"] = serde_json::json!([{"t": 0, "text": "甲"}]);
    assert!(serde_json::from_value::<Chart>(chart.clone()).is_ok());
    chart["lyrics"][0]["words"] = serde_json::json!([]);
    assert!(serde_json::from_value::<Chart>(chart.clone()).is_err());
    chart["lyrics"] = serde_json::json!([]);
    chart["melody"][0]["octave_shift"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<Chart>(chart).is_err());
}

#[test]
fn every_key_round_trips_through_json_in_recorded_register() {
    for root in NAMES {
        let mut original = exercise();
        original.major_scale = root.into();
        original.beats[0].bass = Some("B".into());
        original.beats[1].chord = "Em7".into();
        for (n, midi) in original
            .melody
            .iter_mut()
            .zip([40, 43, 55, 64, 71, 73, 75, 78])
        {
            n.midi = midi;
        }
        for target in NAMES {
            let mut c = original.clone();
            for key in [target, "G", root] {
                c = serde_json::from_slice::<Chart>(&serde_json::to_vec(&c).unwrap()).unwrap();
                transpose(&mut c, key).unwrap();
            }
            assert_eq!(c.melody, original.melody, "{root} through {target}");
            assert_eq!(c.beats, original.beats);
            assert_eq!(c.transpose_semitones, Some(0));
        }
    }
}

#[test]
fn tritone_and_repeat_transposition_do_not_accumulate() {
    let mut c = exercise();
    transpose(&mut c, "Bb").unwrap();
    let rekeyed = c.clone();
    transpose(&mut c, "A#").unwrap();
    assert_eq!(c, rekeyed);
    transpose(&mut c, "E").unwrap();
    assert_eq!(c.melody, exercise().melody);
    assert_eq!(parse_key("原调").unwrap(), "auto");
    assert_eq!(parse_key("d♭调").unwrap(), "C#");
    assert!(parse_key("Gm").is_err());
}

#[test]
fn edit_in_current_key_clears_old_performance_hints() {
    let mut c = exercise();
    c.beats[0].bass = Some("B".into());
    c.beats[0].unpitched = true;
    c.melody[0].midi = 78;
    transpose(&mut c, "G").unwrap();
    assert_eq!(c.melody[0].octave_shift, Some(-12));
    correct(&mut c, &["1=Bbm7".into()], &["1=59".into()], None).unwrap();
    assert!(!c.beats[0].unpitched);
    assert!(c.beats[0].bass.is_none());
    assert!(c.melody[0].octave_shift.is_none());
    transpose(&mut c, "E").unwrap();
    assert_eq!(c.melody[0].midi, 56);
    transpose(&mut c, "G").unwrap();
    assert_eq!(c.melody[0].midi, 59);
    assert_eq!(c.beats[0].chord, "A#m7");
}

#[test]
fn tempo_tracks_original_clock_and_clamps_groove() {
    let mut c = exercise();
    c.excerpt_start = Some(15.0);
    c.beats[1].groove = Some([[0.1, -0.06], [0.9, 0.01]]);
    c.lyrics.push(Lyric {
        t: 1.0,
        text: "甲乙".into(),
        words: vec![(1.0, "甲".into()), (1.5, "乙".into())],
    });
    for bpm in [96.0, 80.0] {
        correct(&mut c, &[], &[], Some(bpm)).unwrap();
    }
    assert_eq!(c.excerpt_start, Some(15.0));
    assert_eq!(c.source_bpm, Some(120.0));
    assert_eq!(c.duration, 6.0);
    assert_eq!(c.beats[1].groove.unwrap()[0][1], -0.06);
    assert_eq!(c.melody[2].t, 1.5);
    assert_eq!(c.lyrics[0].t, 1.5);
    assert_eq!(c.lyrics[0].words[1].0, 2.25);
}

#[test]
fn reject_out_of_range_times_pitches_and_octave_metadata() {
    for (midi, shift) in [(40, 24), (78, -24), (79, 0), (48, i32::MIN)] {
        let mut c = exercise();
        c.melody[0].midi = midi;
        c.melody[0].octave_shift = Some(shift);
        assert!(validate(&c).is_err());
    }
    let mut c = exercise();
    c.beats[0].groove = Some([[1.0, 0.07], [0.5, 0.0]]);
    assert!(validate(&c).is_err());
    c.beats[0].groove = None;
    c.beats[1].t = 0.05;
    assert!(validate(&c).is_err());
    c.beats[1].t = 0.5;
    c.melody[4].end = c.melody[4].t;
    assert!(validate(&c).is_err());
}
