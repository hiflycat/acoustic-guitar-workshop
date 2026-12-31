use super::*;
use crate::chart::{Beat, Note};
use tempfile::tempdir;

fn exercise() -> Chart {
    Chart {
        title: "节拍测试".into(),
        duration: 4.0,
        bpm: 120.0,
        beats: (0..8)
            .map(|i| Beat {
                t: i as f64 / 2.0,
                ..Beat::default()
            })
            .collect(),
        melody: (0..8)
            .map(|i| Note {
                t: i as f64 / 2.0,
                end: i as f64 / 2.0 + 0.4,
                source: "voice".into(),
                ..Note::default()
            })
            .collect(),
        ..Chart::default()
    }
}

fn row(t: f64, text: &str) -> Lyric {
    Lyric {
        t,
        text: text.into(),
        words: vec![],
    }
}

#[test]
fn batch_does_not_steal_another_charts_lyrics() -> Result<()> {
    let tmp = tempdir()?;
    let a = tmp.path().join("甲");
    let b = tmp.path().join("乙");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    let sidecars = [a.join("编配.lrc")];
    fs::write(&sidecars[0], "[00:00.0]甲")?;
    fs::write(b.join("编配.lrc"), "[00:00.0]乙")?;
    let source = b.join("编配.json");
    let mut chart = exercise();
    chart.title = "乙".into();
    chart.lyrics = vec![row(0.0, "内嵌")];
    let names = HashSet::new();
    attach(&mut chart, &source, &sidecars, false, &names)?;
    assert_eq!(chart.lyrics, [row(0.0, "乙")]);
    fs::remove_file(b.join("编配.lrc"))?;
    attach(&mut chart, &source, &sidecars, false, &names)?;
    assert_eq!(chart.lyrics, [row(0.0, "乙")]);
    attach(&mut chart, &source, &sidecars, true, &names)?;
    assert_eq!(chart.lyrics, [row(0.0, "甲")]);
    Ok(())
}

#[test]
fn retry_does_not_reassign_a_duplicate_titles_lyrics() -> Result<()> {
    let tmp = tempdir()?;
    let first = tmp.path().join("甲/编配.json");
    let second = tmp.path().join("乙/编配.json");
    fs::create_dir(directory(&first))?;
    fs::create_dir(directory(&second))?;
    let mut chart = exercise();
    chart.lyrics = vec![row(0.0, "内嵌")];
    let selected = [first.with_file_name("节拍测试.lrc")];
    fs::write(&selected[0], "[00:00.00]第一份")?;
    let ambiguous =
        &song_names(&first, Some(&chart.title)) & &song_names(&second, Some(&chart.title));
    assert_eq!(ambiguous, HashSet::from(["编配".into(), "节拍测试".into()]));
    attach(&mut chart, &second, &selected, false, &ambiguous)?;
    assert_eq!(chart.lyrics, [row(0.0, "内嵌")]);
    attach(&mut chart, &first, &selected, false, &ambiguous)?;
    assert_eq!(chart.lyrics, [row(0.0, "第一份")]);
    Ok(())
}

#[test]
fn ambiguous_remote_matches_require_an_explicit_local_pair() -> Result<()> {
    let tmp = tempdir()?;
    let source = tmp.path().join("本地/练习.wav");
    fs::create_dir(directory(&source))?;
    let selected = [
        tmp.path().join("甲/练习.lrc"),
        tmp.path().join("乙/练习.LRC"),
    ];
    for path in &selected {
        fs::create_dir(directory(path))?;
        fs::write(path, "[00:01]外部")?;
    }
    let names = HashSet::new();
    let mut chart = exercise();
    let error = attach(&mut chart, &source, &selected, false, &names).unwrap_err();
    assert!(error.to_string().contains("有多份同名歌词"));
    attach(&mut chart, &source, &selected[..1], false, &names)?;
    assert_eq!(chart.lyrics, [row(1.0, "外部")]);
    fs::write(source.with_extension("lrc"), "[00:01]旁边")?;
    attach(&mut chart, &source, &selected, false, &names)?;
    assert_eq!(chart.lyrics, [row(1.0, "旁边")]);
    Ok(())
}

#[test]
fn title_is_a_basename_and_auto_discovery_skips_symlinks() -> Result<()> {
    let tmp = tempdir()?;
    let source = tmp.path().join("Cafe\u{301}（Bb调）/编配.JSON");
    fs::create_dir(directory(&source))?;
    let mut chart = exercise();
    chart.title = "../Straße".into();
    assert_eq!(
        song_names(&source, Some(&chart.title)),
        HashSet::from(["编配".into(), "café".into(), "strasse".into()])
    );
    assert_eq!(
        song_names(Path::new("练习 (C#)/编配.json"), None),
        HashSet::from(["编配".into(), "练习".into()])
    );
    assert_eq!(
        song_names(Path::new("文件.wav"), Some("另一个名字")),
        HashSet::from(["文件".into()])
    );
    let outside = tmp.path().join("Straße.lrc");
    fs::write(&outside, "[00:00]外部")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside, source.with_extension("lrc"))?;
    let names = HashSet::new();
    attach(&mut chart, &source, &[], true, &names)?;
    assert!(chart.lyrics.is_empty());
    fs::write(source.with_file_name("CAFÉ.LRC"), "[00:00]本地")?;
    attach(&mut chart, &source, &[], true, &names)?;
    assert_eq!(chart.lyrics, [row(0.0, "本地")]);
    let selected = [source.with_file_name("STRASSE.lrc")];
    fs::write(&selected[0], "[00:00]指定")?;
    attach(&mut chart, &source, &selected, false, &names)?;
    assert_eq!(chart.lyrics, [row(0.0, "指定")]);
    Ok(())
}

#[test]
fn automatic_failure_preserves_embedded_rows_but_selected_failure_is_fatal() -> Result<()> {
    let tmp = tempdir()?;
    let source = tmp.path().join("练习.json");
    let sidecar = source.with_extension("lrc");
    fs::write(&sidecar, "无时间信息")?;
    let mut chart = exercise();
    chart.lyrics = vec![row(1.0, " 内嵌  ")];
    let notice = attach(&mut chart, &source, &[], true, &HashSet::new())?;
    assert_eq!(notice, "同名 LRC 无法读取");
    assert_eq!(chart.lyrics, [row(1.0, "内嵌")]);
    let error = attach(&mut chart, &source, &[sidecar], true, &HashSet::new()).unwrap_err();
    assert!(error.to_string().contains("无法载入所选 LRC"));
    assert_eq!(chart.lyrics, [row(1.0, "内嵌")]);
    Ok(())
}

#[test]
fn an_instrumental_excerpt_can_use_the_songs_lrc() -> Result<()> {
    let tmp = tempdir()?;
    let source = tmp.path().join("练习.json");
    let selected = [tmp.path().join("原词.lrc")];
    fs::write(&selected[0], "[00:24.00]后")?;
    let mut chart = exercise();
    chart.excerpt_start = Some(0.0);
    chart.lyrics = vec![row(0.0, "先前")];
    let notice = attach(&mut chart, &source, &selected, true, &HashSet::new())?;
    assert_eq!(notice, "片段内没有歌词");
    assert!(chart.lyrics.is_empty());
    fs::write(&selected[0], "无时间信息")?;
    let error = attach(&mut chart, &source, &selected, true, &HashSet::new()).unwrap_err();
    assert!(error.to_string().contains("无法载入"));
    Ok(())
}

#[test]
fn reapplying_original_lrc_after_two_tempo_changes() -> Result<()> {
    let tmp = tempdir()?;
    let source = tmp.path().join("练习.json");
    let selected = [tmp.path().join("原词.lrc")];
    fs::write(
        &selected[0],
        "[00:16.00]<00:16.00>甲<00:17.00>乙\n[00:19.50]后",
    )?;
    let mut chart = exercise();
    chart.excerpt_start = Some(15.0);
    chart.source_bpm = Some(chart.bpm);
    for tempo in [96.0, 80.0] {
        chart.duration *= chart.bpm / tempo;
        chart.bpm = tempo;
    }
    attach(&mut chart, &source, &selected, true, &HashSet::new())?;
    assert_eq!(
        chart.lyrics,
        [Lyric {
            words: vec![(1.5, "甲".into()), (3.0, "乙".into())],
            ..row(1.5, "甲乙")
        }]
    );
    Ok(())
}

#[test]
fn repeated_notes_follow_the_local_lrc() -> Result<()> {
    let tmp = tempdir()?;
    let source = tmp.path().join("exercise.json");
    fs::write(
        source.with_extension("lrc"),
        "[00:00.00]一二三四\n[00:02.00]二二三四\n",
    )?;
    let mut chart = exercise();
    let notice = attach(&mut chart, &source, &[], true, &HashSet::new())?;
    assert!(notice.is_empty());
    assert_eq!(chart.lyrics, [row(0.0, "一二三四"), row(2.0, "二二三四")]);
    let notes: Vec<_> = (0..8).map(|i| i * 16).collect();
    let placed = align(&chart, &notes, 128);
    assert_eq!(placed.len(), notes.len());
    for (i, (tick, _, line)) in placed.iter().enumerate() {
        assert_eq!((*tick, *line), (notes[i] as f64, i / 4));
    }
    Ok(())
}

#[test]
fn validation_normalizes_text_and_discards_unsorted_word_timing() -> Result<()> {
    let mut rows = [
        row(0.0, "\u{feff}\tCafe\u{301} \u{200b}\u{3000}\x1f甲\u{e001} "),
        Lyric {
            words: vec![(1.5, "甲".into()), (1.0, "乙".into())],
            ..row(1.0, "甲乙")
        },
        Lyric {
            words: vec![(2.0, " 甲 ".into()), (2.0, "乙".into())],
            ..row(2.0, "甲 乙")
        },
    ];
    validate(&mut rows, 4.0)?;
    assert_eq!(rows[0], row(0.0, "Café 甲"));
    assert_eq!(rows[1], row(1.0, "甲乙"));
    assert_eq!(rows[2].words, [(2.0, "甲".into()), (2.0, "乙".into())]);
    Ok(())
}

#[test]
fn validation_rejects_invalid_times_lengths_and_word_content() {
    for t in [-1.0, 4.0, f64::NAN, f64::INFINITY] {
        assert!(validate(&mut [row(t, "甲")], 4.0).is_err());
    }
    assert!(validate(&mut [row(1.0, ""), row(1.0, "乙")], 4.0).is_err());
    assert!(validate(&mut [row(0.0, &"甲".repeat(600))], 4.0).is_ok());
    assert!(validate(&mut [row(0.0, &"甲".repeat(601))], 4.0).is_err());
    let mut rows: Vec<_> = (0..109).map(|i| row(i as f64, &"甲".repeat(600))).collect();
    assert!(validate(&mut rows, 110.0).is_err());
    let mut rows: Vec<_> = (0..6001).map(|i| row(i as f64 / 10.0, "")).collect();
    assert!(validate(&mut rows, 900.0).is_err());
    for (t, text) in [(0.0, "乙"), (-1.0, "甲"), (86400.0, "甲"), (f64::NAN, "甲")] {
        let mut line = row(0.0, "甲");
        line.words.push((t, text.into()));
        assert!(validate(&mut [line], 4.0).is_err());
    }
}
