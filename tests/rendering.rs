//! Exercise the real CLI, sampler and encoders without the private instrument.
mod common;

use anyhow::Result;
use guitar_workshop::{arranger::strum_sets, edit, media};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

fn synthetic_bank(root: &Path) -> Result<()> {
    let bank = root.join("work/studio/library");
    fs::create_dir_all(bank.join("keys"))?;
    fs::create_dir(bank.join("strokes"))?;
    let sample = bank.join("room-Master-test.wav");
    let mut wav = hound::WavWriter::create(
        &sample,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..38_400 {
        let t = f64::from(i) / 48_000.0;
        let tone = (std::f64::consts::TAU * 220.0 * t).sin() * (-4.0 * t).exp();
        wav.write_sample((tone * 8000.0) as i16)?;
    }
    wav.finalize()?;
    for name in ["finger.wav", "shatter.wav"] {
        fs::hard_link(&sample, bank.join(name))?;
    }
    let mut notes = vec![];
    for midi in 40..=78 {
        let name = format!("dummy-L1A_{midi}");
        fs::hard_link(&sample, bank.join(format!("keys/{name}.wav")))?;
        notes.push(
            json!({"name":name,"n":midi,"on":51,"c":0.0,"cent":1715,"bands":[0,0,0,0,0,-14]}),
        );
    }
    for k in 1..=34 {
        fs::hard_link(&sample, bank.join(format!("keys/A_Rel_{k:02}.wav")))?;
    }
    let mut strokes = vec![];
    for ch in ["E", "B", "A", "C#m", "G#m"] {
        let ids: BTreeSet<_> = strum_sets(ch).unwrap().into_iter().flatten().collect();
        for id in ids {
            let name = format!("{ch}-{id}");
            fs::hard_link(&sample, bank.join(format!("strokes/{name}.wav")))?;
            strokes.push(json!({"name":name,"ch":ch,"attack":70,"tuning":0,"avg":0}));
        }
    }
    fs::write(bank.join("notes.json"), serde_json::to_vec(&notes)?)?;
    fs::write(bank.join("strums.json"), serde_json::to_vec(&strokes)?)?;
    Ok(())
}

#[test]
fn audio_is_invariant_to_score_lyrics_and_lossless_output() -> Result<()> {
    if media::binary("ffmpeg").is_err() || media::binary("ffprobe").is_err() {
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    synthetic_bank(tmp.path())?;
    let source = tmp.path().join("original.json");
    let mut chart = json!(common::exercise());
    chart["lyrics"] = json!([{"t":0.5, "text":"甲乙"}]);
    fs::write(&source, serde_json::to_vec(&chart)?)?;

    let mut reference = None;
    for flags in [
        &["--no-lyrics"][..],
        &["--tab", "--score", "duo", "--flac"],
        &["--tab", "--score", "lead"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_guitar"))
            .env("GUITAR_ROOT", tmp.path())
            .args(["--gui", "--hands", "0"])
            .args(flags)
            .arg(&source)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let records: Vec<Value> = serde_json::Deserializer::from_slice(&output.stdout)
            .into_iter()
            .collect::<Result<_, _>>()?;
        let last = records.last().unwrap();
        let folder = Path::new(last["folder"].as_str().unwrap());
        let song = last["song"].as_str().unwrap();
        let mp3 = fs::read(folder.join(format!("{song}-木吉他演奏.mp3")))?;
        let saved = edit::load(&folder.join("编配.json"))?;
        assert_eq!(last["audio"], true);
        assert_eq!(last["tab"], flags.contains(&"--tab"));
        assert_eq!(saved.lyrics.is_empty(), flags.contains(&"--no-lyrics"));
        assert_eq!(saved.performance.as_ref().unwrap()["melody"], 8);
        assert_eq!(
            folder.join(format!("{song}-吉他谱.pdf")).exists(),
            flags.contains(&"--tab")
        );
        assert_eq!(
            folder.join(format!("{song}-木吉他演奏.flac")).exists(),
            flags.contains(&"--flac")
        );
        assert!(mp3.len() > 100_000);
        if let Some((audio, performance)) = &reference {
            assert!(*audio == mp3, "改变谱式或 FLAC 选项影响了演奏");
            assert_eq!(performance, &saved.performance);
        } else {
            reference = Some((mp3, saved.performance));
        }
    }
    Ok(())
}
