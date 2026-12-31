//! Edits are in the current key. Octave folds are always relative to the recording.
use std::{fs::File, io::Read, ops::Range, path::Path};

use anyhow::{Context, Result, bail, ensure};

use crate::chart::{Chart, FLATS, NAMES, Note, TOP_NOTE, parts, spell};

const FOLDS: [i32; 5] = [-24, -12, 0, 12, 24];
const MAX_CHART_BYTES: u64 = 9_000_000;

pub fn parse_key(s: &str) -> Result<String> {
    let normalized = s.trim().replace('♭', "b").replace('♯', "#");
    let name = normalized.strip_suffix('调').unwrap_or(&normalized).trim();
    if matches!(
        name.to_lowercase().as_str(),
        "auto" | "original" | "原" | "原调"
    ) {
        return Ok("auto".into());
    }
    for (note, flat) in NAMES.into_iter().zip(FLATS) {
        if note.eq_ignore_ascii_case(name) || flat.eq_ignore_ascii_case(name) {
            return Ok(note.into());
        }
    }
    bail!("请指定原调或 12 个调之一，例如 G、E、D、F#、Bb。")
}

fn pitch(s: &str) -> Result<i32> {
    NAMES
        .iter()
        .position(|&n| n == s)
        .map(|i| i as i32)
        .context("编配的音名或调名有误。")
}

fn interval(source: &str, target: &str) -> Result<i32> {
    Ok((pitch(target)? - pitch(source)? + 6).rem_euclid(12) - 6)
}

fn valid_chord(chord: &str) -> bool {
    let (root, quality) = parts(chord);
    chord == "-" || NAMES.contains(&root) && matches!(quality, "" | "m" | "7" | "m7")
}

pub fn load(path: &Path) -> Result<Chart> {
    let file = File::open(path).with_context(|| format!("无法读取编配文件：{}", path.display()))?;
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.len() <= MAX_CHART_BYTES,
        "请选择大小不超过 9 MB 的编配文件。"
    );
    let mut data = Vec::with_capacity(info.len() as usize);
    file.take(MAX_CHART_BYTES + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= MAX_CHART_BYTES, "编配文件过大。");
    let chart: Chart = serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data))
        .context("请选择本工具生成的编配 JSON 文件。")?;
    validate(&chart)?;
    Ok(chart)
}

pub fn validate(chart: &Chart) -> Result<()> {
    let end = chart.duration;
    let original = chart.source_scale.as_deref().unwrap_or(&chart.major_scale);
    let shift = interval(original, &chart.major_scale)?;
    ensure!(
        chart.version == 1
            && (3.0..=900.0).contains(&end)
            && (0.0..=900.0).contains(&chart.excerpt_start.unwrap_or(0.0))
            && (20.0..=320.0).contains(&chart.bpm)
            && (20.0..=320.0).contains(&chart.source_bpm.unwrap_or(chart.bpm))
            && (2..7000).contains(&chart.beats.len())
            && chart.melody.len() <= 16000,
        "编配文件版本、时长、速度或音符数量有误。"
    );
    let mut prev = -1.0;
    for (i, b) in chart.beats.iter().enumerate() {
        ensure!(
            (0.0..=end - 0.025).contains(&b.t)
                && b.t - prev >= 0.09
                && valid_chord(&b.chord)
                && b.bass.as_deref().is_none_or(|name| NAMES.contains(&name))
                && (0.0..=1.0).contains(&b.intensity)
                && (-180.0..=120.0).contains(&b.level)
                && b.groove.is_none_or(|accents| accents
                    .iter()
                    .all(|[power, offset]| (0.0..=1.0).contains(power)
                        && (-0.06..=0.06).contains(offset))),
            "第 {} 拍的和弦、时间或力度有误。",
            i + 1
        );
        prev = b.t;
    }
    prev = -1.0;
    for (i, n) in chart.melody.iter().enumerate() {
        let fold = n.octave_shift.unwrap_or(0);
        ensure!(
            (0.0..=end).contains(&n.t)
                && n.t - prev >= 0.052
                && (n.t + 0.04..=end + 0.0001).contains(&n.end)
                && (40..=TOP_NOTE).contains(&n.midi)
                && FOLDS.contains(&fold)
                && (35..=TOP_NOTE + 6).contains(&(n.midi - shift - fold))
                && (0.05..=1.8).contains(&n.velocity)
                && (0.0..=1.0).contains(&n.attack.unwrap_or(0.43))
                && matches!(n.source.as_str(), "voice" | "instrument"),
            "第 {} 个旋律音符的音高、时间或力度有误。",
            i + 1
        );
        prev = n.t;
    }
    Ok(())
}

fn selection(spec: &str, len: usize) -> Result<(Range<usize>, &str)> {
    let format = "校正格式示例：--chord 1-4=G 或 --note 2=66。";
    let (range, value) = spec.split_once('=').context(format)?;
    let (first, last) = range.split_once('-').unwrap_or((range, range));
    let first = first.parse::<usize>().context(format)?;
    let last = last.parse::<usize>().context(format)?;
    ensure!(
        first > 0 && first <= last && last <= len,
        "校正序号超出范围，共 {len} 项，从 1 开始。"
    );
    Ok((first - 1..last, value))
}

pub fn correct(
    chart: &mut Chart,
    chords: &[String],
    notes: &[String],
    tempo: Option<f64>,
) -> Result<()> {
    for edit in chords {
        let (indices, value) = selection(edit, chart.beats.len())?;
        let chord = if value == "-" {
            value.to_owned()
        } else {
            let (root, quality) = parts(value);
            format!("{}{quality}", parse_key(root)?)
        };
        ensure!(valid_chord(&chord), "不支持的和弦：{value}");
        for beat in &mut chart.beats[indices] {
            if beat.chord != chord {
                beat.chord.clone_from(&chord);
                beat.bass = None;
                beat.unpitched = false;
            }
        }
    }
    for edit in notes {
        let (indices, value) = selection(edit, chart.melody.len())?;
        let midi = value.parse::<i32>().context("请用 MIDI 整数指定音高。")?;
        ensure!(
            (40..=TOP_NOTE).contains(&midi),
            "音高需要在 MIDI 40 至 {TOP_NOTE} 之间。"
        );
        for note in &mut chart.melody[indices] {
            if note.midi != midi {
                note.midi = midi;
                note.octave_shift = None;
            }
        }
    }
    if let Some(bpm) = tempo.filter(|b| *b != chart.bpm) {
        ensure!(
            (20.0..=320.0).contains(&bpm),
            "编配速度需要在 20 至 320 BPM 之间。"
        );
        let factor = chart.bpm / bpm;
        let duration = chart.duration * factor;
        ensure!(
            (3.0..=900.0).contains(&duration),
            "调整速度后歌曲时长超出 3 秒至 15 分钟的范围。"
        );
        chart.source_bpm.get_or_insert(chart.bpm);
        chart.bpm = bpm;
        chart.duration = duration;
        for beat in &mut chart.beats {
            beat.t *= factor;
            if let Some(groove) = &mut beat.groove {
                for [_, delay] in groove {
                    *delay = (*delay * factor).clamp(-0.06, 0.06);
                }
            }
        }
        for note in &mut chart.melody {
            note.t *= factor;
            note.end *= factor;
        }
        for line in &mut chart.lyrics {
            line.t *= factor;
            for (time, _) in &mut line.words {
                *time *= factor;
            }
        }
    }
    validate(chart)
}

/// Choose one of five octave displacements per note. A change in the middle
/// of a phrase costs more than one across a breath.
fn place_line(notes: &mut [Note]) {
    if notes.iter().all(|n| (40..=TOP_NOTE).contains(&n.midi)) {
        return;
    }
    let mut costs = [0.0; 5];
    let mut path = vec![[0; 5]; notes.len()];
    for (i, note) in notes.iter().enumerate() {
        let mut next = [f64::INFINITY; 5];
        for (j, fold) in FOLDS.into_iter().enumerate() {
            let midi = note.midi + fold;
            if !(40..=TOP_NOTE).contains(&midi) {
                continue;
            }
            if i == 0 {
                next[j] = 0.0;
            } else {
                let prev = &notes[i - 1];
                let gap = note.t - prev.end;
                let seam = if gap >= 0.45 {
                    0.25
                } else if gap > 0.16 {
                    2.0
                } else {
                    7.5
                };
                for (k, old) in FOLDS.into_iter().enumerate() {
                    let jump = (midi - prev.midi - old).abs();
                    let cost = costs[k]
                        + if k == j {
                            0.0
                        } else {
                            seam + 0.13 * jump as f64
                        };
                    if cost < next[j] {
                        next[j] = cost;
                        path[i][j] = k;
                    }
                }
            }
            next[j] += 0.025 * fold.abs() as f64 + 0.012 * (midi - 60).abs() as f64;
        }
        costs = next;
    }
    let mut j = (0..5)
        .min_by(|&a, &b| costs[a].total_cmp(&costs[b]))
        .unwrap();
    for (note, row) in notes.iter_mut().zip(path).rev() {
        note.midi += FOLDS[j];
        note.octave_shift = (FOLDS[j] != 0).then_some(FOLDS[j]);
        j = row[j];
    }
}

pub fn transpose(chart: &mut Chart, target: &str) -> Result<String> {
    let key = if target == "auto" {
        chart.major_scale.clone()
    } else {
        parse_key(target)?
    };
    let original = chart
        .source_scale
        .get_or_insert_with(|| chart.major_scale.clone());
    let prior = interval(original, &chart.major_scale)?;
    let shift = interval(original, &key)?;
    let delta = shift - prior;
    if delta != 0 {
        for beat in &mut chart.beats {
            for name in std::iter::once(&mut beat.chord).chain(&mut beat.bass) {
                if name != "-" {
                    let (root, quality) = parts(name);
                    let pc = (pitch(root)? + delta).rem_euclid(12) as usize;
                    *name = format!("{}{quality}", NAMES[pc]);
                }
            }
        }
        for n in &mut chart.melody {
            n.midi += delta - n.octave_shift.take().unwrap_or(0);
        }
        place_line(&mut chart.melody);
    }
    chart.major_scale = key;
    chart.transpose_semitones = Some(shift);
    validate(chart)?;
    Ok(spell(&chart.major_scale, &chart.major_scale))
}
