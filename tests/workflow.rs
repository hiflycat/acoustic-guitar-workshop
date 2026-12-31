mod common;

use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use common::exercise;
use guitar_workshop::{chart::Chart, edit::load, media::binary};
use serde_json::{Value, json};

fn command(root: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_guitar"));
    c.env("GUITAR_ROOT", root).arg("--gui");
    c
}

fn write_chart(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut data = json!(exercise());
    data["engine"] = json!("2.1");
    data["custom"] = json!({"original":true});
    data["lyrics"] = json!([{"t":1.0, "text":"甲乙", "words":[[1.0,"甲"],[1.5,"乙"]]}]);
    fs::write(path, serde_json::to_vec(&data).unwrap()).unwrap();
}

fn records(output: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn success(output: Output) -> (Value, Chart) {
    assert!(output.status.success(), "{output:?}");
    let last = records(&output).pop().unwrap();
    assert_eq!(last["percent"], 100);
    let folder = Path::new(last["folder"].as_str().unwrap());
    let chart = load(&folder.join("编配.json")).unwrap();
    let song = last["song"].as_str().unwrap();
    assert_eq!(last["audio"], false);
    assert_eq!(last["tab"], true);
    let doc = fs::read(folder.join(format!("{song}-吉他谱.pdf"))).unwrap();
    assert!(doc.starts_with(b"%PDF-") && doc.len() > 2048);
    assert!(!folder.join(format!("{song}-木吉他演奏.mp3")).exists());
    (last, chart)
}

#[test]
fn preflight_distinguishes_unconfigured_resources() {
    let tmp = tempfile::tempdir().unwrap();
    let output = command(tmp.path()).arg("--check").output().unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    for feature in ["ffmpeg", "ffprobe", "samples", "stems", "mps"] {
        assert!(report[feature].is_boolean(), "{report}");
    }
    assert_eq!(report["samples"], false);
    assert_eq!(report["stems"], false);
}

#[test]
fn invalid_options_never_start_a_job() {
    let tmp = tempfile::tempdir().unwrap();
    for flags in [
        vec!["--bpm", "NaN", "tone.wav"],
        vec!["--preview", "14", "tone.wav"],
        vec!["--start", "2", "tone.wav"],
        vec!["--note", "1=44", "tone.wav"],
        vec!["--tab-only", "--flac", "test.json"],
        vec!["--only-index", "2", "test.json"],
        vec!["test.lrc"],
    ] {
        let output = command(tmp.path()).args(flags).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
    }
    assert!(!tmp.path().join("exports").exists());
}

#[test]
fn invalid_edits_and_invalid_json_do_not_publish() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("input.json");
    write_chart(&source);
    for (flag, spec) in [
        ("--note", "1=79"),
        ("--chord", "3=G9"),
        ("--note", "0=64"),
        ("--chord", "2-1=F"),
    ] {
        let output = command(tmp.path())
            .args(["--tab-only", flag, spec])
            .arg(&source)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(records(&output).last().unwrap()["error"], true);
    }
    let mut malformed = json!(exercise());
    malformed["beats"][0]["group"] = json!(1);
    fs::write(&source, malformed.to_string()).unwrap();
    assert!(load(&source).is_err());
    fs::File::create(&source)
        .unwrap()
        .set_len(9_000_001)
        .unwrap();
    assert!(load(&source).is_err());
    assert!(!tmp.path().join("exports").exists());
}

#[test]
fn chart_only_works_without_decoder_and_preserves_source() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("input.json");
    write_chart(&source);
    let before = fs::read(&source).unwrap();
    let mut previous = None;
    for mode in ["song", "lead", "duo"] {
        let output = command(tmp.path())
            .env("PATH", "")
            .args([
                "--tab-only",
                "--score",
                mode,
                "--chord",
                "1-4=G7",
                "--note",
                "2=66",
                "--tempo",
                "96",
            ])
            .arg(&source)
            .output()
            .unwrap();
        let (last, c) = success(output);
        assert!(
            Path::new(last["folder"].as_str().unwrap())
                .starts_with(tmp.path().canonicalize().unwrap().join("exports"))
        );
        assert_eq!((c.bpm, c.duration), (96.0, 5.0));
        assert_eq!(c.beats[4].t, 2.5);
        assert!(c.beats[..4].iter().all(|b| b.chord == "G7"));
        assert!(c.beats[4..].iter().all(|b| b.chord == "A"));
        assert_eq!((c.melody[1].midi, c.melody[1].t), (66, 0.625));
        assert_eq!(c.lyrics[0].words[1].0, 1.875);
        assert_eq!(c.extra["custom"]["original"], true);
        assert!(!c.extra.contains_key("engine"));
        if let Some(prev) = &previous {
            assert_eq!(prev, &c);
        }
        previous = Some(c);
    }
    assert_eq!(fs::read(source).unwrap(), before);
    assert_eq!(fs::read_dir(tmp.path().join("exports")).unwrap().count(), 3);
}

#[test]
fn same_name_lyrics_retimed_and_optional() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("exercise.json");
    write_chart(&source);
    fs::write(
        source.with_extension("lrc"),
        "[00:00.00]一二三四\n[00:02.00]二二三四\n",
    )
    .unwrap();
    let (_, c) = success(
        command(tmp.path())
            .args([
                "--tab-only",
                "--style",
                "strum",
                "--key",
                "G",
                "--tempo",
                "96",
            ])
            .arg(&source)
            .output()
            .unwrap(),
    );
    assert_eq!(c.major_scale, "G");
    assert_eq!(c.melody[0].midi, 67);
    assert!(c.performance.unwrap()["strums"].as_u64().unwrap() > 0);
    assert_eq!(
        (c.lyrics[1].text.as_str(), c.lyrics[1].t),
        ("二二三四", 2.5)
    );
    let (_, c) = success(
        command(tmp.path())
            .args(["--tab-only", "--no-lyrics"])
            .arg(&source)
            .output()
            .unwrap(),
    );
    assert!(c.lyrics.is_empty());
    assert_eq!(load(&source).unwrap().lyrics.len(), 1);
}

#[test]
fn original_lyrics_can_be_reapplied_after_two_tempo_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let mut source = tmp.path().join("exercise.json");
    let mut exercise = exercise();
    exercise.excerpt_start = Some(15.0);
    fs::write(&source, serde_json::to_vec(&exercise).unwrap()).unwrap();
    for tempo in ["96", "80"] {
        let (last, chart) = success(
            command(tmp.path())
                .args(["--tab-only", "--tempo", tempo])
                .arg(&source)
                .output()
                .unwrap(),
        );
        assert_eq!(chart.excerpt_start, Some(15.0));
        assert_eq!(chart.source_bpm, Some(120.0));
        source = Path::new(last["folder"].as_str().unwrap()).join("编配.json");
    }
    let original = tmp.path().join("original.lrc");
    fs::write(
        &original,
        "[00:16.00]<00:16.00>甲<00:17.00>乙\n[00:19.50]后",
    )
    .unwrap();
    let (_, actual) = success(
        command(tmp.path())
            .arg("--tab-only")
            .args([source, original])
            .output()
            .unwrap(),
    );
    assert_eq!(
        json!(actual.lyrics),
        json!([{"t":1.5,"text":"甲乙","words":[[1.5,"甲"],[3.0,"乙"]]}])
    );
}

#[test]
fn batch_continues_after_error_and_keeps_retry_lyric_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let first = tmp.path().join("one/编配.json");
    let second = tmp.path().join("two/编配.json");
    let lrc = tmp.path().join("one/节拍测试.lrc");
    write_chart(&first);
    write_chart(&second);
    fs::write(&lrc, "[00:00.00]第一份").unwrap();
    let output = command(tmp.path())
        .args(["--tab-only", "missing.json"])
        .arg(&first)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let updates = records(&output);
    assert!(
        updates
            .iter()
            .any(|u| u["current"] == 1 && u["error"] == true)
    );
    assert_eq!(updates.last().unwrap()["current"], 2);
    assert!(updates.last().unwrap()["folder"].is_string());
    let retry = command(tmp.path())
        .args(["--tab-only", "--only-index", "2"])
        .args([first, second, lrc])
        .output()
        .unwrap();
    assert!(
        records(&retry)
            .iter()
            .all(|r| r["current"] == 2 && r["total"] == 2)
    );
    let (_, c) = success(retry);
    assert_eq!(c.lyrics[0].text, "甲乙");
}

#[test]
fn stop_during_layout_cleans_stage_and_skips_remaining_jobs() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("test.json");
    write_chart(&source);
    let mut proc = command(tmp.path())
        .arg("--tab-only")
        .args([&source, &source])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    for line in BufReader::new(proc.stdout.take().unwrap()).lines() {
        let msg: Value = serde_json::from_str(&line.unwrap()).unwrap();
        assert_eq!(msg["current"], 1);
        if msg["percent"] == 97 {
            // SAFETY: the PID belongs to the child above and has not been reaped.
            assert_eq!(
                unsafe { libc::kill(proc.id() as libc::pid_t, libc::SIGTERM) },
                0
            );
        }
    }
    assert_eq!(proc.wait().unwrap().code(), Some(130));
    assert_eq!(fs::read_dir(tmp.path().join("exports")).unwrap().count(), 0);
}

fn synthetic(root: &Path, pitched: bool) -> PathBuf {
    let path = root.join("exercise.wav");
    let mut file = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    let mut state = 1024u32;
    for i in 0..44100 * 8 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let noise = ((state >> 16) as i16) as f64 * 0.05;
        let tone = if pitched && i >= 4 * 44100 {
            8000.0 * (220.0 * std::f64::consts::TAU * i as f64 / 44100.0).sin()
        } else {
            0.0
        };
        file.write_sample((noise + tone) as i16).unwrap();
    }
    file.finalize().unwrap();
    path
}

#[test]
fn quick_preview_uses_recording_clock_and_ignores_unpitched_intro() {
    if binary("ffmpeg").is_err() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let source = synthetic(tmp.path(), true);
    fs::write(
        source.with_extension("lrc"),
        "[00:01.00]前\n[00:05.00]中\n[00:10.00]后",
    )
    .unwrap();
    let (_, chart) = success(
        command(tmp.path())
            .args([
                "--quick",
                "--tab-only",
                "--preview",
                "15",
                "--start",
                "2",
                "--bpm",
                "120",
            ])
            .arg(source)
            .output()
            .unwrap(),
    );
    assert_eq!(chart.excerpt_start, Some(2.0));
    assert_eq!(chart.duration, 6.0);
    assert_eq!(chart.extra["analysis"], "quick");
    assert_eq!(chart.lyrics.len(), 1);
    assert_eq!(chart.lyrics[0].t, 3.0);
    assert!(
        chart
            .beats
            .iter()
            .filter(|b| b.t < 1.4)
            .all(|b| b.chord == "-")
    );
    assert!(chart.melody.iter().all(|n| n.t > 1.5));
    assert!(chart.melody.iter().any(|n| n.midi == 57));
}

#[test]
fn reject_noise_before_attempting_to_load_a_model() {
    if binary("ffmpeg").is_err() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let noise = synthetic(tmp.path(), false);
    for flags in [vec!["--tab-only"], vec!["--tab-only", "--quick"]] {
        let output = command(tmp.path())
            .args(flags)
            .arg(&noise)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(
            records(&output).last().unwrap()["text"]
                .as_str()
                .unwrap()
                .contains("音高")
        );
    }
}
