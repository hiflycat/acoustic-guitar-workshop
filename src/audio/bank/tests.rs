use super::*;
use crate::plan::Pick;
use hound::{SampleFormat, WavSpec, WavWriter};
use serde_json::{Value, json};
use tempfile::tempdir;

fn write_wav(path: &Path, rate: u32, bits: u16, x: &[Frame]) -> Result<()> {
    let spec = WavSpec {
        channels: 2,
        sample_rate: rate,
        bits_per_sample: bits,
        sample_format: if bits == 32 {
            SampleFormat::Float
        } else {
            SampleFormat::Int
        },
    };
    let mut writer = WavWriter::create(path, spec)?;
    for &v in x.iter().flatten() {
        if bits == 32 {
            writer.write_sample(v)?;
        } else {
            writer.write_sample((v * (1 << (bits - 1)) as f32) as i32)?;
        }
    }
    writer.finalize()?;
    Ok(())
}

fn note(key: &str, midi: i32) -> Value {
    json!({"name":format!("dummy-{key}"),"n":midi,"on":51,"c":6.25,
        "cent":1715,"bands":[0,0,0,0,0,-14]})
}

fn indexes(root: &Path, notes: &[Value]) -> Result<()> {
    fs::create_dir_all(root.join("keys"))?;
    fs::create_dir_all(root.join("strokes"))?;
    fs::write(root.join("notes.json"), serde_json::to_vec(notes)?)?;
    fs::write(
        root.join("strums.json"),
        r#"[{"name":"E-11","ch":"E","attack":72,"tuning":21,"avg":20.1}]"#,
    )?;
    Ok(())
}

#[test]
fn preflight_checks_indexes_and_every_file_without_decoding() -> Result<()> {
    let tmp = tempdir()?;
    let root = &tmp.path().join("练习 琴");
    assert!(!samples_available(root));
    indexes(root, &[json!({"name":"test"})])?;
    for file in [
        "finger.wav",
        "shatter.wav",
        "room-Master 1.wav",
        "keys/test.wav",
    ] {
        fs::write(root.join(file), [])?;
    }
    for id in (40..=TOP_NOTE).flat_map(releases) {
        fs::write(root.join(format!("keys/A_Rel_{id:02}.wav")), [])?;
    }
    let mut strokes = Vec::new();
    for ch in ["E", "B", "A", "C#m", "G#m"] {
        for id in strum_sets(ch).unwrap().into_iter().flatten() {
            let name = format!("{ch}-{id}");
            fs::write(root.join(format!("strokes/{name}.wav")), [])?;
            strokes.push(json!({"name":name}));
        }
    }
    assert!(!samples_available(root));
    fs::write(root.join("strums.json"), serde_json::to_vec(&strokes)?)?;
    assert!(samples_available(root));
    for file in [
        "keys/A_Rel_34.wav",
        "strokes/C#m-19.wav",
        "keys/test.wav",
        "room-Master 1.wav",
    ] {
        fs::remove_file(root.join(file))?;
        assert!(!samples_available(root));
        fs::write(root.join(file), [])?;
    }
    for bad in ["[", "[]", "[{}]", r#"[{"name":"../finger"}]"#] {
        fs::write(root.join("notes.json"), bad)?;
        assert!(!samples_available(root));
    }
    Ok(())
}

#[test]
fn malformed_indexes_and_paths_do_not_escape_the_library() -> Result<()> {
    let tmp = tempdir()?;
    let root = &tmp.path().join("library");
    assert!(Bank::open(root).is_err());
    for key in ["", "L", "LxA_01", "L1A_音", "L1A_../track", "L1A_\\track"] {
        indexes(root, &[note(key, 40)])?;
        assert!(Bank::open(root).is_err());
    }
    let mut invalid = note("L1A_01", 40);
    invalid["bands"] = json!([1.0]);
    indexes(root, &[invalid])?;
    assert!(Bank::open(root).is_err());

    #[cfg(unix)]
    {
        indexes(root, &[note("L1A_01", 40)])?;
        let external = tmp.path().join("outside.wav");
        write_wav(&external, 48_000, 16, &[[0.5; 2]])?;
        std::os::unix::fs::symlink(&external, root.join("keys/dummy-L1A_01.wav"))?;
        std::os::unix::fs::symlink(&external, root.join("finger.wav"))?;
        let resolved = root.canonicalize()?;
        assert!(recording(&resolved, "keys", "dummy-L1A_01").is_err());
        assert!(read(&root.join("finger.wav")).is_err());
        write_wav(&root.join("local.wav"), 48_000, 16, &[[0.125; 2]])?;
        std::os::unix::fs::symlink("local.wav", root.join("shatter.wav"))?;
        assert_eq!(read(&root.join("shatter.wav"))?, [[0.125; 2]]);
    }
    Ok(())
}

#[test]
fn reads_pcm_with_extra_format_bytes_and_extensible_float() -> Result<()> {
    let tmp = tempdir()?;
    let path = &tmp.path().join("stereo.wav");
    let x = [[-1.0, 0.5], [0.125, -0.25]];
    for bits in [16, 24, 32] {
        write_wav(path, 48_000, bits, &x)?;
        assert_eq!(read(path)?, x);
    }
    // A 20-byte PCM fmt chunk, followed by odd-sized metadata, then mono.
    let bytes = b"RIFF\x36\0\0\0WAVEfmt \x14\0\0\0\x01\0\x01\0\x80\xbb\0\0\0\x77\x01\0\
        \x02\0\x10\0\0\0\0\0JUNK\x01\0\0\0X\0data\x04\0\0\0\0\x40\0\x80";
    fs::write(path, bytes)?;
    assert_eq!(read(path)?, [[0.5; 2], [-1.0; 2]]);
    Ok(())
}

#[test]
fn corrupt_wav_headers_and_non_finite_audio_are_errors() -> Result<()> {
    let tmp = tempdir()?;
    let path = &tmp.path().join("bad.wav");
    assert!(read(path).is_err());
    write_wav(path, 48_000, 32, &[[f32::NAN, 0.0]])?;
    assert!(read(path).is_err());
    write_wav(path, 44_100, 32, &[[f32::MAX, 0.0]])?;
    assert!(read(path).is_err());
    write_wav(path, 48_000, 16, &[[0.5, 0.25]])?;
    let valid = fs::read(path)?;
    for n in 0..valid.len() {
        fs::write(path, &valid[..n])?;
        assert!(read(path).is_err());
    }
    for offset in [4, 16, 22, 24, 32, 34, 40] {
        let mut bytes = valid.clone();
        bytes[offset..offset + 4].fill(0xff);
        fs::write(path, bytes)?;
        assert!(read(path).is_err());
    }
    Ok(())
}

fn impulses() -> [Frame; 24] {
    let mut x = [[0.0; 2]; 24];
    x[0][0] = 1.0;
    x[7][1] = -0.625;
    x[23][0] = 0.125;
    x
}

fn close(actual: Frame, expected: Frame) {
    for ch in 0..2 {
        assert!(
            (actual[ch] - expected[ch]).abs() < 2e-6,
            "{actual:?} vs {expected:?}"
        );
    }
}

// Reference values from scipy.signal on the stereo impulse pair above.
#[test]
fn sample_rate_conversion_matches_centered_polyphase_fir() -> Result<()> {
    let tmp = tempdir()?;
    let path = &tmp.path().join("impulses.wav");
    for (rate, count, at_seven, last) in [
        (44_100, 27, [0.017323548, -0.33943173], [0.015256491, 0.0]),
        (
            96_000,
            12,
            [0.00275289, 0.021462612],
            [0.039587542, 0.0030592715],
        ),
        (32_000, 36, [0.03542291, -0.06532751], [0.1031804, 0.0]),
    ] {
        write_wav(path, rate, 32, &impulses())?;
        let x = read(path)?;
        assert_eq!(x.len(), count);
        close(x[7], at_seven);
        close(x[count - 1], last);
    }
    Ok(())
}

#[test]
fn filters_match_causal_and_zero_phase_stereo_references() {
    let mut x = impulses();
    lowpass(&mut x, 2240.0);
    close(x[7], [0.097137176, -0.011074327]);
    close(x[23], [-0.0013151142, 0.0018981973]);
    let mut x = impulses();
    highpass(&mut x, 2240.0);
    close(x[7], [-0.011740727, -0.50786644]);
    close(x[23], [0.101206936, -0.009273793]);
    let mut x = impulses();
    equalize(&mut x, 2240.0, -3.5, 1.9);
    close(x[7], [0.02176055, -0.6073561]);
    close(x[23], [0.114529185, 0.000524296]);
    let mut x = impulses();
    treble(&mut x, 2240.0, -4.12);
    close(x[0], [1.0000246, 0.00000065]);
    close(x[7], [0.008940624, -0.41417646]);
    close(x[23], [0.12487256, 0.001111217]);
    for len in 0..=9 {
        let mut constant = vec![[0.25, -0.75]; len];
        treble(&mut constant, 1640.0, -50.0);
        assert_eq!(constant, vec![[0.25, -0.75]; len]);
    }
}

#[test]
fn calibrated_attacks_match_reference_and_reuse_processed_audio() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    indexes(root, &[note("L1B_14", 61), note("L1B_04", 45)])?;
    let mut bank = Bank::open(root)?;
    // Exact binary fractions, two different synthetic sawtooths. The values
    // below are the output of wood.py for these same samples and index rows.
    let x: Vec<_> = (0..28_800)
        .map(|i| {
            [
                ((i * 7) % 251 - 125) as f32 / 1024.0,
                ((i * 13) % 223 - 111) as f32 / 1024.0,
            ]
        })
        .collect();
    for name in [
        "keys/dummy-L1B_14.wav",
        "keys/dummy-L1B_04.wav",
        "strokes/E-11.wav",
        "keys/A_Rel_07.wav",
    ] {
        write_wav(&root.join(name), 48_000, 16, &x)?;
    }
    let (high, on) = bank.take(61, "L1B_14")?;
    assert_eq!((high.len(), on), (28625, 2212));
    close(high[on], [-0.04215098, 0.017960824]);
    close(high[on + 10001], [0.020456322, -0.015948057]);
    assert!(Arc::ptr_eq(&high, &bank.take(61, "L1B_14")?.0));

    let (low, on) = bank.take(44, "L1B_04")?;
    assert_eq!((low.len(), on), (30307, 2324));
    close(low[on], [-0.03724264, 0.046908945]);
    close(low[on + 403], [0.067036845, 0.07522993]);
    let (stroke, on) = bank.brush("E-11", 2)?;
    assert_eq!((stroke.len(), on), (27579, 1360));
    close(stroke[on], [-0.016755892, 0.009667622]);
    close(stroke[on + 10001], [-0.10495976, -0.041923825]);
    assert!(Arc::ptr_eq(&stroke, &bank.brush("E-11", 2)?.0));
    let release = bank.cutoff(7)?;
    assert_eq!(release.len(), 11088);
    close(release[150], [-0.043584537, 0.017368352]);
    close(release[7001], [-0.059515916, -0.081563294]);
    assert!(Arc::ptr_eq(&release, &bank.cutoff(7)?));
    Ok(())
}

#[test]
fn room_omits_direct_arrival_and_normalizes_each_channel() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    indexes(root, &[note("L1A_01", 40)])?;
    let mut bank = Bank::open(root)?;
    let mut x = vec![[0.0; 2]; 12_000];
    x[833] = [0.9, -0.5];
    x[833 + 571] = [0.2, 0.0];
    x[833 + 959] = [0.0, -0.08];
    write_wav(&root.join("room-Master-test.wav"), 48_000, 32, &x)?;
    let h = bank.room()?;
    assert_eq!(h.len(), 8928);
    assert!(h[..144].iter().flatten().all(|v| v.abs() < 1e-8));
    for (ch, peak) in [571, 959].into_iter().enumerate() {
        let energy: f64 = h.iter().map(|frame| f64::from(frame[ch]).powi(2)).sum();
        assert!((energy - 1.0).abs() < 1e-6);
        assert!(h[peak][ch].abs() > 0.5);
    }
    Ok(())
}

#[test]
fn bad_samples_fail_on_demand_without_panicking() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    let mut invalid = note("L1B_01", 40);
    invalid["on"] = json!(1e200);
    indexes(root, &[note("L1A_01", 40), invalid])?;
    let mut bank = Bank::open(root)?;
    assert!(bank.take(40, "missing").is_err());
    assert!(bank.take(i32::MIN, "L1A_01").is_err());
    assert!(bank.take(42, "L1A_01").is_err());
    assert!(bank.brush("E-11", 3).is_err());
    assert!(bank.brush("../finger", 1).is_err());
    for size in [0, 1, 48, 28_800] {
        if size != 0 {
            let silence = vec![[0.0; 2]; size];
            for file in [
                "keys/dummy-L1A_01.wav",
                "keys/dummy-L1B_01.wav",
                "keys/A_Rel_01.wav",
                "strokes/E-11.wav",
                "room-Master.wav",
            ] {
                write_wav(&root.join(file), 48_000, 16, &silence)?;
            }
        }
        assert!(bank.take(40, "L1A_01").is_err());
        assert!(bank.take(40, "L1B_01").is_err());
        assert!(bank.brush("E-11", 1).is_err());
        assert!(bank.cutoff(1).is_err());
        assert!(bank.room().is_err());
    }
    Ok(())
}

#[test]
fn pools_and_seeded_selection_preserve_pitch_order_and_recent_history() -> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path();
    indexes(
        root,
        &[
            note("L2B_01", 40),
            note("L1A_01", 40),
            note("L3A_01", 40),
            note("L1A_02", 42),
            note("L1B_02_1", 42),
            note("L2A_24", 78),
        ],
    )?;
    let bank = Bank::open(root)?;
    assert_eq!(bank.patches[&40], ["L1A_01", "L2B_01"]);
    assert_eq!(bank.patches[&41], ["L2B_01", "L1A_01", "L1A_02"]);
    assert_eq!(bank.patches[&42], ["L1A_02"]);
    assert!(bank.patches[&44].is_empty());
    let pick = |midi, t| Pick {
        t,
        stop: t + 0.3,
        midi,
        strength: 0.7,
        ..Pick::default()
    };
    let plan = Plan {
        backing: vec![pick(78, 1.0), pick(40, 0.0), pick(42, 0.5)],
        lead: vec![pick(40, 0.02), pick(40, 0.7), pick(40, 1.3)],
        ..Plan::default()
    };
    let mut rng = Random::new(-7712);
    let (backing, lead) = bank.select(&plan, &mut rng);
    assert_eq!(
        (backing.clone(), lead.clone()),
        bank.select(&plan, &mut Random::new(7712))
    );
    assert_eq!(backing[0], "L2A_24");
    assert_eq!(backing[2], "L1A_02");
    assert_ne!(backing[1], lead[0]);
    assert_ne!(lead[0], lead[1]);
    assert_eq!(lead[0], lead[2]);
    Ok(())
}

#[test]
fn sung_exercise_continues_the_planner_stream_through_weighted_takes() -> Result<()> {
    use crate::arranger::plan_with_rng;
    use crate::chart::{Beat, Chart, Note as MelodyNote};

    // Original eight-note sung exercise, with synthetic layers for all
    // sounding pitches. The fallback pools for 60 and 62 retain index order.
    let mut chart = Chart {
        duration: 4.0,
        ..Chart::default()
    };
    for (i, midi) in [57, 57, 60, 59, 62, 59, 60, 57].into_iter().enumerate() {
        let t = i as f64 / 2.0;
        chart.beats.push(Beat {
            t,
            chord: if i < 4 { "E" } else { "A" }.into(),
            intensity: 0.72,
            group: i % 2 == 0,
            ..Beat::default()
        });
        chart.melody.push(MelodyNote {
            t,
            end: t + 0.5,
            midi,
            source: "voice".into(),
            attack: Some(0.16),
            velocity: 0.7,
            ..MelodyNote::default()
        });
    }
    let mut rows = Vec::new();
    for (pitch, keys) in [
        (40, "L1A_01 L1B_01 L2A_01 L2B_01"),
        (44, "L1A_04 L1B_04 L2A_04 L2B_04"),
        (51, "L1A_08 L2A_08"),
        (53, "L1A_09 L1B_09 L3A_09"),
        (56, "L1B_11"),
        (57, "L1B_12 L2A_12 L2B_12 L3A_12"),
        (58, "L1A_12"),
        (59, "L1A_13 L1B_13 L2A_13 L2B_13 L3A_13"),
        (60, "L1A_14 L2B_14 L1D_tone60 L2D_tone60"),
        (62, "L2B_15 L1D_tone62 L2D_tone62"),
    ] {
        rows.extend(keys.split_whitespace().map(|key| note(key, pitch)));
    }
    let tmp = tempdir()?;
    indexes(tmp.path(), &rows)?;
    let bank = Bank::open(tmp.path())?;
    let (plan, mut rng) = plan_with_rng(&chart, "auto", 7712);
    // Reference draws from Player.plan(score_only=True) and Player.plan().
    assert_eq!(rng.clone().random(), 0.11819838046924291);
    let (backing, lead) = bank.select(&plan, &mut rng);
    assert_eq!(
        backing,
        [
            "L1A_01", "L3A_09", "L2A_01", "L2B_04", "L2B_12", "L1A_08", "L1B_04"
        ]
    );
    assert_eq!(
        lead,
        [
            "L1B_12",
            "L1B_11",
            "L2D_tone60",
            "L1A_14",
            "L1D_tone62",
            "L1B_13",
            "L1A_14",
            "L2A_12"
        ]
    );
    assert_eq!(rng.random(), 0.4058266596306509);
    Ok(())
}
