use super::*;
use crate::arranger;
use crate::chart::{Beat, Lyric, Note};
use crate::plan::{Brush, Pick};
use layout::Figure;
use notation::{measures, performance};
use objc2_core_foundation::CFURL;
use objc2_core_graphics::CGPDFDocument;
use serde_json::json;

fn grid(count: usize) -> Chart {
    Chart {
        version: 1,
        title: "节拍测试".into(),
        duration: count as f64 / 2.,
        bpm: 120.,
        major_scale: "C".into(),
        beats: (0..count)
            .map(|i| Beat {
                t: i as f64 / 2.,
                chord: "C".into(),
                group: i % 2 == 0,
                intensity: 0.72,
                level: -12.,
                ..Beat::default()
            })
            .collect(),
        ..Chart::default()
    }
}

fn melody(chart: &mut Chart, notes: &[(f64, f64, i32)]) -> Plan {
    let mut plan = Plan::default();
    for &(t, end, midi) in notes {
        chart.melody.push(Note {
            t,
            end,
            midi,
            velocity: 0.7,
            source: "voice".into(),
            ..Note::default()
        });
        // Deliberately shift playback onsets away from the notation grid.
        plan.lead.push(Pick {
            t: t + 0.12,
            stop: end,
            string: 2,
            midi,
            kind: 'p',
            ..Pick::default()
        });
    }
    plan
}

#[test]
fn inferred_meter_and_explicit_pickups() -> Result<()> {
    let mut chart = grid(25);
    let tracks = performance(&chart, &Plan::default())?;
    assert_eq!(measures(&chart, &tracks, Mode::Song)?.0, 4);
    for (i, beat) in chart.beats.iter_mut().enumerate() {
        beat.group = i % 3 == 0;
    }
    let (n, bars) = measures(&chart, &tracks, Mode::Duo)?;
    assert_eq!((n, bars[0].number, bars[0].end), (3, 1, 48));
    for n in 2..=4 {
        for pickup in 0..n {
            chart.notation = Some(json!({"numerator":n,"pickup":pickup}));
            let (meter, bars) = measures(&chart, &tracks, Mode::Song)?;
            assert_eq!(meter, n);
            let mut starts = if pickup == 0 { vec![] } else { vec![0] };
            starts.extend((pickup..25).step_by(n));
            assert_eq!(bars.iter().map(|b| b.start / Q).collect::<Vec<_>>(), starts);
            assert_eq!(bars[0].number, usize::from(pickup == 0));
            assert_eq!(bars.last().unwrap().end, 25 * Q);
        }
    }
    for invalid in [
        json!(false),
        json!({"numerator":3.0}),
        json!({"numerator":5}),
        json!({"pickup":-1}),
        json!({"numerator":2,"pickup":2}),
    ] {
        chart.notation = Some(invalid);
        assert!(measures(&chart, &tracks, Mode::Song).is_err());
    }
    Ok(())
}

#[test]
fn a_tied_attack_and_silent_bars_keep_their_meter() -> Result<()> {
    let mut chart = grid(7);
    chart.notation = Some(json!({"numerator":3,"pickup":1}));
    let plan = melody(&mut chart, &[(0., 1.5, 60)]);
    let tracks = performance(&chart, &plan)?;
    let (_, bars) = measures(&chart, &tracks, Mode::Duo)?;
    let a = &bars[0].parts[LEAD][0];
    let b = &bars[1].parts[LEAD][0];
    assert_eq!((a.tick, a.dur, a.tied), (0, 16, false));
    assert_eq!((b.tick, b.dur, b.tied), (16, 32, true));
    assert_eq!(b.hit.unwrap().midi(), 60);
    assert!(bars[1].parts[LEAD][1].hit.is_none());
    for part in &bars[2].parts {
        assert_eq!(part.len(), 1);
        assert!(part[0].whole_rest() && !part[0].dotted());
        assert_eq!(part[0].dur, 48);
    }
    let (_, bars) = measures(&chart, &tracks, Mode::Song)?;
    let rows = layout::systems(&bars, Mode::Song, 60, &[])?;
    let bar = &rows[0].bars[1];
    assert!(matches!(
        bar.figures.as_slice(),
        [
            Figure::Digit { step: 1, .. },
            Figure::Hold,
            Figure::Digit { step: 0, .. }
        ]
    ));
    Ok(())
}

#[test]
fn rapid_attacks_remain_distinct_and_excess_density_fails() -> Result<()> {
    let mut chart = grid(4);
    let plan = melody(
        &mut chart,
        &[
            (0., 0.01, 60),
            (0.01, 0.02, 61),
            (0.02, 0.2, 60),
            (0.25, 0.5, 59),
            (0.5, 0.9, 60),
        ],
    );
    let tracks = performance(&chart, &plan)?;
    let (_, bars) = measures(&chart, &tracks, Mode::Song)?;
    let ticks: Vec<_> = bars[0].parts[LEAD]
        .iter()
        .filter(|m| m.hit.is_some() && !m.tied)
        .map(|m| m.tick)
        .collect();
    assert_eq!(ticks.len(), 5);
    assert!(ticks.windows(2).all(|t| t[0] < t[1]));
    assert_eq!((ticks[0], ticks[3], ticks[4]), (0, 8, 16));
    let rows = layout::systems(&bars, Mode::Song, 60, &[])?;
    let digits = &rows[0].bars[0].figures;
    assert!(matches!(
        digits[1],
        Figure::Digit {
            step: 1,
            accidental: Some(1),
            ..
        }
    ));
    assert!(matches!(
        digits[2],
        Figure::Digit {
            step: 1,
            accidental: Some(0),
            ..
        }
    ));
    assert!(matches!(
        digits[3],
        Figure::Digit {
            step: 7,
            octave: -1,
            ..
        }
    ));
    let mut chart = grid(1);
    let plan = melody(&mut chart, &[(0., 0.01, 60); 17]);
    let tracks = performance(&chart, &plan)?;
    assert!(measures(&chart, &tracks, Mode::Lead).is_err());
    Ok(())
}

#[test]
fn pinch_and_brush_each_print_one_attack() -> Result<()> {
    let chart = grid(4);
    let pick = |string, midi, kind, slot| Pick {
        string,
        midi,
        kind,
        slot,
        stop: 0.5,
        ..Pick::default()
    };
    let mut plan = Plan {
        backing: vec![
            pick(5, 48, 'p', 2),
            pick(2, 60, 'p', 2),
            pick(1, 64, '^', 4),
        ],
        brushes: vec![Brush {
            slot: 4,
            end: 1.0,
            mode: 2,
            frets: vec![(1, 0), (2, 1), (3, 0)],
            ..Brush::default()
        }],
        ..Plan::default()
    };
    let tracks = performance(&chart, &plan)?;
    let (_, bars) = measures(&chart, &tracks, Mode::Song)?;
    let part = &bars[0].parts[BACKING];
    assert!(part[0].hit.is_none());
    assert_eq!((part[1].tick, part[2].tick), (8, 16));
    assert_eq!(part[1].hit.unwrap().frets, [(5, 3), (2, 1)]);
    assert_eq!(part[2].hit.unwrap().art, "u");
    assert_eq!(
        part.iter().filter(|m| m.hit.is_some() && !m.tied).count(),
        2
    );
    plan.brushes[0].slot = 2;
    assert!(performance(&chart, &plan).is_err());
    plan.brushes.clear();
    plan.backing.push(pick(5, 48, 'p', 2));
    assert!(performance(&chart, &plan).is_err());
    Ok(())
}

#[test]
fn packed_words_stay_in_order_and_do_not_overlap() -> Result<()> {
    let chart = grid(4);
    let tracks = performance(&chart, &Plan::default())?;
    let (_, bars) = measures(&chart, &tracks, Mode::Song)?;
    let words: Vec<_> = (0..65).map(|i| (8.25, "拍".to_string(), i / 8)).collect();
    let rows = layout::systems(&bars, Mode::Song, 60, &words)?;
    let row = &rows[0];
    assert!(row.labels.len() > 1);
    assert!(row.labels.iter().flatten().map(|l| l.word).eq(&words));
    for line in &row.labels {
        let mut right = row.bars[0].left;
        for label in line {
            let radius = label.font.width(&label.word.1) / 2.;
            assert!(label.x - radius > right);
            right = label.x + radius;
        }
        assert!(right < row.bars[0].right);
    }
    Ok(())
}

#[test]
fn all_modes_write_readable_multipage_pdfs_with_lyrics() -> Result<()> {
    let mut chart = grid(160);
    chart.major_scale = "G".into();
    chart.source_scale = Some("E".into());
    for (i, beat) in chart.beats.iter_mut().enumerate() {
        let t = beat.t;
        if i % 8 < 4 {
            beat.chord = "G".into();
        }
        chart.melody.push(Note {
            t,
            end: t + 0.4,
            midi: 67,
            velocity: 0.7,
            source: "voice".into(),
            ..Note::default()
        });
        if i % 4 == 0 {
            chart.lyrics.push(Lyric {
                t,
                text: "一二三四".into(),
                words: vec![],
            });
        }
    }
    let plan = arranger::plan(&chart, "strum", 7712);
    assert!(!plan.brushes.is_empty());
    let dir = tempfile::tempdir()?;
    for mode in ["song", "lead", "duo"] {
        let file = dir.path().join(format!("节拍-{mode}.pdf"));
        let count = export(&file, &chart, &plan, "练习 - 节拍测试", mode)?;
        assert!(count > 1);
        let url = CFURL::from_file_path(&file).unwrap();
        let doc = CGPDFDocument::with_url(Some(&url)).unwrap();
        assert_eq!(CGPDFDocument::number_of_pages(Some(&doc)), count);
    }
    let file = dir.path().join("empty.pdf");
    assert!(export(&file, &grid(4), &Plan::default(), "", "lead").is_err());
    assert!(!file.exists());
    Ok(())
}
