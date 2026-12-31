//! Synthetic exercises and seeded decisions from the original planner.

use super::*;
use crate::chart::{Beat, Lyric, Note, TUNING};
use crate::plan::Pick;
use serde_json::json;
use std::collections::BTreeSet;

const STYLES: [&str; 3] = ["auto", "pick", "strum"];

fn grid(count: usize, intensity: f64, bpm: f64) -> Chart {
    let dt = 60.0 / bpm;
    Chart {
        version: 1,
        title: "节拍练习".into(),
        bpm,
        duration: count as f64 * dt,
        major_scale: "C".into(),
        notation: Some(json!({"numerator": 4, "pickup": 0})),
        beats: (0..count)
            .map(|i| Beat {
                t: i as f64 * dt,
                chord: "C".into(),
                level: -7.0,
                group: i % 4 == 0,
                intensity,
                ..Beat::default()
            })
            .collect(),
        ..Chart::default()
    }
}

fn tones(count: usize) -> Vec<Note> {
    (0..count)
        .map(|i| Note {
            t: i as f64 * 0.25,
            end: (i + 1) as f64 * 0.25,
            midi: if i % 2 == 0 { 62 } else { 60 },
            source: "voice".into(),
            attack: Some(0.12),
            velocity: 0.7,
            ..Note::default()
        })
        .collect()
}

fn exercise() -> Chart {
    let mut chart = grid(8, 0.72, 120.0);
    chart.major_scale = "E".into();
    for (i, b) in chart.beats.iter_mut().enumerate() {
        b.chord = if i < 4 { "E" } else { "A" }.into();
        b.group = i % 2 == 0;
        chart.melody.push(Note {
            t: b.t,
            end: b.t + 0.4,
            midi: 64,
            source: "voice".into(),
            velocity: 0.7,
            ..Note::default()
        });
    }
    chart
}

fn play(chart: &Chart, style: &str) -> Plan {
    plan(chart, style, 7712)
}

fn textures(p: &Plan) -> Vec<(usize, &str)> {
    p.textures
        .iter()
        .map(|t| (t.beat, t.pattern.as_str()))
        .collect()
}

fn brush_slots(p: &Plan) -> Vec<i32> {
    p.brushes.iter().map(|b| b.slot).collect()
}

fn backing_slots(p: &Plan) -> BTreeSet<i32> {
    let mut slots: BTreeSet<_> = p
        .backing
        .iter()
        .filter(|n| n.kind == 'p')
        .map(|n| n.slot)
        .collect();
    for b in &p.brushes {
        assert!(slots.insert(b.slot), "conflicting gesture at {}", b.slot);
    }
    slots
}

fn check_links(notes: &[Pick]) -> usize {
    let mut count = 0;
    for pair in notes.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if b.art.is_empty() {
            continue;
        }
        count += 1;
        assert_eq!(a.string, b.string);
        if b.art == "S" {
            assert!(a.midi.min(b.midi) > TUNING[b.string]);
            assert!(b.smove > 0.0 && b.smove <= 0.51 * (b.t - a.t));
        } else {
            assert_eq!(b.art, if a.midi < b.midi { "H" } else { "P" });
        }
    }
    count
}

#[test]
fn title_lyrics_meter_and_other_runs_do_not_change_playing() {
    let mut c = grid(12, 0.25, 80.0);
    c.melody = tones(21);
    let first = play(&c, "auto");
    play(&grid(32, 0.25, 80.0), "pick");
    c.title = "另一个文件名".into();
    c.lyrics.push(Lyric {
        t: 1.2,
        text: "练习".into(),
        ..Lyric::default()
    });
    c.notation = Some(json!({"numerator": 3, "pickup": 2}));
    let second = play(&c, "auto");
    assert_eq!(format!("{first:?}"), format!("{second:?}"));
}

#[test]
fn strokes_follow_cell_intensity_and_textures_report_the_actual_gestures() {
    let mut c = grid(48, 0.25, 80.0);
    c.beats[6].intensity = 1.0;
    for beat in &mut c.beats[24..] {
        beat.intensity = 0.95;
    }
    let p = play(&c, "auto");
    assert_eq!(
        &textures(&p)[..3],
        &[(0, "pick"), (6, "brush"), (8, "pick")]
    );
    assert_eq!(&brush_slots(&p)[..4], &[24, 26, 28, 30]);
    assert_eq!(p.brushes.len(), 34);
    assert!(p.brushes.iter().filter(|b| b.slot >= 96).count() > p.brushes.len() / 2);
    assert_eq!(p.backing.iter().filter(|n| n.kind == 'p').count(), 65);
    assert!(backing_slots(&p).contains(&19)); // slow sixteenth-note ornament
}

#[test]
fn quiet_rhythm_and_style_overrides() {
    let mut c = grid(32, 0.12, 80.0);
    c.melody = tones(24);
    for (i, beat) in c.beats.iter_mut().enumerate() {
        if i % 4 >= 2 {
            beat.chord = "G".into();
        }
    }
    let auto = play(&c, "auto");
    let strummed = play(&c, "strum");
    let picked = play(&c, "pick");
    assert_eq!((auto.brushes.len(), strummed.brushes.len()), (5, 18));
    assert!(
        strummed
            .brushes
            .iter()
            .any(|b| b.mode == 2 && b.frets.iter().map(|f| f.0).eq([1, 2, 3]))
    );
    assert!(picked.brushes.is_empty());
    assert!(
        picked
            .lead
            .iter()
            .map(|n| n.midi)
            .eq(strummed.lead.iter().map(|n| n.midi))
    );
    assert!(textures(&picked).contains(&(6, "roll")));
    assert_eq!(picked.backing.iter().filter(|n| n.slot == 24).count(), 2);
}

#[test]
fn fast_harmonic_walks_silence_and_cadence() {
    let mut c = grid(32, 0.25, 80.0);
    for (b, chord) in c
        .beats
        .iter_mut()
        .zip(["C", "G", "Am", "Em", "-", "-", "-", "-"])
    {
        b.chord = chord.into();
    }
    for style in STYLES {
        let p = play(&c, style);
        let slots = backing_slots(&p);
        assert!(slots.range(..32).copied().eq((0..16).step_by(2)));
        assert!(
            p.backing
                .iter()
                .filter(|n| n.slot < 32)
                .all(|n| n.stop <= 3.0)
        );
        assert!(
            p.brushes
                .iter()
                .filter(|b| b.slot < 32)
                .all(|b| b.end <= 3.0)
        );
        assert!(textures(&p).contains(&(4, "rest")));
        if style != "pick" {
            assert!(slots.range(120..).copied().eq([120]));
            assert_eq!(p.brushes.last().unwrap().mode, 0);
        }
        for b in &p.brushes {
            let grip = shape(&c.beats[b.slot as usize / 4].chord);
            assert!(b.frets.iter().all(|f| grip.contains(f)));
        }
    }
}

#[test]
fn fast_tempos_use_eighths_for_every_pickup_and_meter() {
    for meter in 2..=4 {
        for pickup in 0..meter {
            let mut c = grid(25, 0.8, 155.0);
            c.notation = Some(json!({"numerator": meter, "pickup": pickup}));
            for (i, beat) in c.beats.iter_mut().enumerate() {
                beat.group = i % meter == pickup;
            }
            for style in STYLES {
                let slots = backing_slots(&play(&c, style));
                assert!(!slots.is_empty());
                assert!(slots.iter().all(|s| s % 2 == 0));
            }
        }
    }
}

#[test]
fn unaccompanied_voice_keeps_the_resting_backing_part() {
    let mut c = grid(32, 0.25, 80.0);
    c.notation = None;
    for beat in &mut c.beats {
        beat.chord = "-".into();
    }
    c.melody = tones(8);
    let p = play(&c, "auto");
    assert!(p.backing.is_empty() && p.brushes.is_empty());
    assert_eq!(textures(&p), [(0, "rest")]);
    assert_eq!(p.lead.len(), c.melody.len());
}

#[test]
fn linked_fingering_survives_all_keys_and_responds_to_syllable_attack() {
    let mut links = 0;
    for (i, key) in NAMES.iter().enumerate() {
        let mut c = grid(32, 0.25, 80.0);
        c.major_scale = key.to_string();
        for b in &mut c.beats {
            b.chord = key.to_string();
        }
        c.beats[0].chord = format!("{}m7", NAMES[(i + 2) % 12]);
        c.beats[1].chord = format!("{}7", NAMES[(i + 7) % 12]);
        c.melody = tones(60);
        for note in &mut c.melody {
            note.midi += (i as i32 + 6) % 12 - 6;
        }
        let p = play(&c, "auto");
        assert_eq!(p.lead.len(), c.melody.len());
        links += check_links(&p.lead);
    }
    assert!(links > 0);
    let mut c = grid(32, 0.25, 80.0);
    c.melody = tones(60);
    let soft = check_links(&play(&c, "auto").lead);
    for note in &mut c.melody {
        note.attack = Some(1.0);
    }
    assert!(check_links(&play(&c, "auto").lead) < soft);
}

#[test]
fn all_48_voicings_spell_their_chords_with_the_root_in_the_bass() {
    for (i, name) in NAMES.iter().enumerate() {
        for suffix in ["", "m", "7", "m7"] {
            let grip = shape(&format!("{name}{suffix}"));
            let intervals: Vec<_> = grip
                .iter()
                .map(|&(s, f)| (TUNING[s] + f - i as i32).rem_euclid(12))
                .collect();
            let mut required = vec![0, if suffix.contains('m') { 3 } else { 4 }];
            if suffix.contains('7') {
                required.push(10);
            }
            assert_eq!(intervals[0], 0);
            assert!(required.iter().all(|v| intervals.contains(v)));
            assert!(intervals.iter().all(|v| required.contains(v) || *v == 7));
            assert!(grip.iter().map(|f| f.0).eq((1..=grip.len()).rev()));
        }
    }
}

#[test]
fn all_keys_and_styles_preserve_pitches_damping_and_stroke_direction() {
    let (mut sampled, mut individual) = (false, false);
    for (i, &key) in NAMES.iter().enumerate() {
        let mut c = grid(12, 0.9, 110.0);
        c.major_scale = key.into();
        for b in &mut c.beats {
            b.chord = key.into();
        }
        c.melody = tones(20);
        for (j, n) in c.melody.iter_mut().enumerate() {
            n.midi = 48 + 3 * (j as i32 % 9) + (i as i32 + 6) % 12 - 6;
        }
        for style in STYLES {
            let p = play(&c, style);
            assert!(
                p.lead
                    .iter()
                    .map(|n| n.midi)
                    .eq(c.melody.iter().map(|n| n.midi))
            );
            assert!(p.backing.windows(2).all(|w| w[0].t <= w[1].t));
            for n in &p.backing {
                individual |= n.kind == '^';
                assert!(n.t < n.rel && n.rel < n.stop && n.slot >= 0);
                assert!(shape(key).contains(&(n.string, n.midi - TUNING[n.string])));
            }
            for brush in &p.brushes {
                sampled |= brush.key.is_some();
                assert_eq!(brush.key.is_some(), strum_sets(key).is_some());
                let strings = brush.frets.iter().map(|f| f.0);
                assert!(match brush.mode {
                    0 => strings.eq((1..=shape(key).len()).rev()),
                    1 => strings.eq([4, 3, 2, 1]),
                    2 => strings.eq([1, 2, 3]),
                    _ => false,
                });
            }
            if i == 0 && style == "auto" {
                let shift = p.touches.iter().find(|t| t.what == "position").unwrap();
                assert!(shift.lead);
                assert_eq!(shift.duration, Some(0.08414045105126944));
            }
        }
    }
    assert!(sampled && individual);
}

#[test]
fn seeded_sung_phrase_preserves_links_releases_and_whole_stroke_history() {
    let mut c = exercise();
    for style in STYLES {
        let p = play(&c, style);
        assert!(p.lead.iter().map(|n| n.midi).eq([64; 8]));
        assert!(!backing_slots(&p).is_empty());
        assert_eq!(p.brushes.is_empty(), style == "pick");
    }
    for (n, midi) in c.melody.iter_mut().zip([57, 57, 60, 59, 62, 59, 60, 57]) {
        n.midi = midi;
        n.end = n.t + 0.5;
        n.attack = Some(0.16);
    }
    let p = play(&c, "auto");
    assert!(p.lead.iter().map(|n| n.string).eq([3, 3, 2, 2, 2, 2, 3, 3]));
    assert!(
        p.lead
            .iter()
            .map(|n| n.art.as_str())
            .eq(["", "", "", "", "H", "P", "", "P"])
    );
    assert!(p.lead.iter().all(|n| n.kind == 'p' && n.slot == -1));
    assert_eq!(p.lead[0].t, 0.0020432893740882137);
    assert_eq!(p.lead[0].rel, 0.4406709920904926);
    assert_eq!(p.lead[1].legato, 0.15);
    assert_eq!(brush_slots(&p), [0, 4, 6, 10, 12, 14, 16, 22, 24]);
    assert!(p.brushes.iter().filter_map(|b| b.key.as_deref()).eq([
        "E-20", "E-21", "E-11", "E-22", "E-21", "E-11", "A-1", "A-22", "A-11"
    ]));
    assert_eq!(p.brushes[0].weight, 0.8729343997804222);
    assert_eq!(p.backing[0].strength, 0.4367427451419185);
    assert!(p.touches.iter().map(|t| t.what.as_str()).eq([
        "hammer-tap",
        "pull-release",
        "pull-release"
    ]));
    assert_eq!(p.touches[0].db, -39.04655396614914);
}

#[test]
fn long_strokes_exclude_short_recordings() {
    for (bpm, key) in [(40.0, "B-12"), (140.0, "B-19")] {
        let mut c = grid(8, 0.8, bpm);
        for b in &mut c.beats {
            b.chord = "B".into();
        }
        let p = play(&c, "strum");
        assert_eq!(p.brushes[7].key.as_deref(), Some(key));
        for b in &p.brushes {
            if let Some(limit) = usable(b.key.as_ref().unwrap()) {
                assert!(limit > (b.end - b.t).min(0.84));
            }
        }
    }
}

#[test]
fn groove_bass_inversions_and_touches_share_one_seeded_stream() {
    let mut c = grid(16, 0.5, 80.0);
    c.melody = tones(44);
    for (i, b) in c.beats.iter_mut().enumerate() {
        b.groove = Some([
            [if i % 4 == 0 { 0.9 } else { 0.08 }, 0.025],
            [if i % 3 == 0 { 0.14 } else { 0.85 }, -0.04],
        ]);
        b.bass = Some(if i % 2 == 0 { "E" } else { "G" }.into());
        b.chord = ["C", "G", "A", "F", "E", "B", "C#m", "G#m"][i / 2].into();
    }
    let p = play(&c, "auto");
    assert_eq!(textures(&p), [(0, "mix"), (14, "brush")]);
    assert_eq!(brush_slots(&p), [6, 8, 10, 18, 22, 30, 34, 42, 46, 54, 56]);
    assert_eq!((p.backing[0].string, p.backing[0].midi), (4, 52));
    assert_eq!(p.backing[0].t, 0.008089150146550882);
    assert_eq!(p.backing.iter().filter(|n| n.kind == 'p').count(), 18);
    assert_eq!(p.touches.iter().filter(|t| t.what == "change").count(), 6);
    assert_eq!(
        p.touches.iter().filter(|t| t.what == "set-finger").count(),
        2
    );
    assert!(!p.touches[2].lead && p.touches[2].strong);
    assert_eq!(p.touches[2].db, -45.806181059665626);
    for (art, what, count) in [
        ("H", "hammer-tap", 14),
        ("P", "pull-release", 14),
        ("S", "slide-contact", 9),
    ] {
        assert_eq!(p.lead.iter().filter(|n| n.art == art).count(), count);
        assert_eq!(
            p.touches
                .iter()
                .filter(|t| t.lead && t.what == what)
                .count(),
            count
        );
    }
    assert_eq!(p.touches[8].duration, Some(p.lead[1].smove));
    assert_eq!(p.lead[1].smove, 0.09983706924441518);
}

fn fast_solo(pitches: &[i32]) -> Plan {
    let mut c = exercise();
    c.melody = pitches
        .iter()
        .enumerate()
        .map(|(i, &midi)| Note {
            midi,
            t: i as f64 * 0.095,
            end: (i + 1) as f64 * 0.095,
            source: "instrument".into(),
            velocity: 0.7,
            ..Note::default()
        })
        .collect();
    play(&c, "auto")
}

#[test]
fn fast_solo_damps_the_ringing_string_when_returning_after_a_skip() {
    let p = fast_solo(&[57, 61, 57]);
    let [a, b, c] = &p.lead[..] else {
        panic!("missing solo notes")
    };
    assert_eq!(a.string, c.string);
    assert_eq!(a.stop, c.t - 0.008);
    assert!(a.stop > b.t && a.t < a.rel && a.rel < a.stop);
}

#[test]
fn fast_solo_avoids_five_fret_shifts_without_changing_pitch() {
    let pitches = [70, 61, 60, 74, 68, 64];
    let p = fast_solo(&pitches);
    assert!(p.lead.iter().map(|n| n.midi).eq(pitches));
    assert!(p.lead.iter().map(|n| n.string).eq([1, 3, 4, 1, 2, 3]));
    for pair in p.lead.windows(2) {
        let a = pair[0].midi - TUNING[pair[0].string];
        let b = pair[1].midi - TUNING[pair[1].string];
        assert!(a == 0 || b == 0 || (a - b).abs() < 5);
    }
}

#[test]
fn fast_solo_reroutes_whole_links_and_leaves_sung_fingering_alone() {
    let mut c = grid(12, 0.25, 80.0);
    c.melody = tones(20);
    for (i, note) in c.melody.iter_mut().enumerate() {
        note.t = i as f64 * 0.2;
        note.end = (i + 1) as f64 * 0.2;
        note.midi = 48 + 3 * (i as i32 % 9);
    }
    let sung = play(&c, "auto");
    for note in &mut c.melody {
        note.source = "instrument".into();
    }
    let solo = play(&c, "auto");
    assert_eq!(sung.lead[18].string, 5);
    assert_eq!(solo.lead[18].string, 6);
    assert_eq!(solo.lead[19].art, "H");
    assert_eq!(solo.lead[7].art, "S");
    assert_eq!(check_links(&solo.lead), 9);
    for (a, b) in sung.lead.iter().zip(&solo.lead) {
        assert_eq!((a.midi, &a.art, a.smove), (b.midi, &b.art, b.smove));
    }
}
