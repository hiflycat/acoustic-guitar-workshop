//! Place syllables on the engraved vocal attacks without changing the notes.

use std::sync::LazyLock;

use regex::Regex;

use super::{space, validate};
use crate::chart::{Beat, Chart, Lyric};

const Q: f64 = 16.0;

// East Asian Width W/F ranges restricted to letters and numbers (the only
// categories that can form multi-character words below).
fn wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115f | 0x3005..=0x3229 | 0x3251..=0xa48c |
        0xa960..=0xa97c | 0xac00..=0xd7a3 | 0xf900..=0xfaff |
        0xff10..=0xff5a | 0x16fe0..=0x1b2ff | 0x20000..=0x3fffd)
}

fn tokens(text: &str) -> Vec<String> {
    static OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Ps}\p{Pi}]").unwrap());
    static SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{M}\p{P}～…]").unwrap());
    static ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]").unwrap());
    let mut out: Vec<String> = Vec::new();
    let mut prefix = String::new();
    let mut latin = false;
    for c in text.chars() {
        if space(c) {
            latin = false;
            continue;
        }
        let mut buf = [0; 4];
        let s = c.encode_utf8(&mut buf);
        if OPEN.is_match(s) {
            prefix.push(c);
            latin = false;
            continue;
        }
        if let Some(last) = out.last_mut()
            && SUFFIX.is_match(s)
        {
            last.push(c);
            continue;
        }
        let alphabetic = !wide(c) && ALNUM.is_match(s);
        if latin && alphabetic && out.last().unwrap().chars().count() < 16 {
            out.last_mut().unwrap().push(c);
        } else {
            prefix.push(c);
            out.push(std::mem::take(&mut prefix));
        }
        latin = alphabetic;
    }
    if !prefix.is_empty() {
        out.push(prefix);
    }
    out
}

struct Sung {
    at: f64,
    end: f64,
    tick: f64,
    release: f64,
    force: f64,
}

fn median(sorted: &[f64]) -> f64 {
    let mid = sorted.len() / 2;
    (sorted[mid] + sorted[(sorted.len() - 1) / 2]) / 2.0
}

/// Only unique phrase entries following a breath can establish a consistent
/// display lag. Explicit word times never contribute to that estimate.
fn line_offset(rows: &[Lyric], voice: &[Sung]) -> f64 {
    let entries: Vec<_> = voice
        .iter()
        .enumerate()
        .filter(|(j, n)| *j == 0 || n.at - voice[j - 1].end >= 0.21)
        .map(|(_, n)| n.at)
        .collect();
    let mut used = vec![false; entries.len()];
    let mut votes = Vec::new();
    let mut marks = 0;
    for row in rows
        .iter()
        .filter(|r| !r.text.is_empty() && r.words.is_empty())
    {
        marks += 1;
        let lo = entries.partition_point(|&t| t < row.t - 0.68);
        let hi = entries.partition_point(|&t| t <= row.t + 0.68);
        if hi == lo + 1 && !used[lo] {
            votes.push(entries[lo] - row.t);
            used[lo] = true;
        }
    }
    if (votes.len() as f64) < (0.45 * marks as f64).max(4.0) {
        return 0.0;
    }
    votes.sort_unstable_by(f64::total_cmp);
    let centre = median(&votes);
    let required = (0.70 * votes.len() as f64).max(4.0);
    votes.retain(|v| (v - centre).abs() <= 0.13);
    if (votes.len() as f64) < required || centre.abs() < 0.065 {
        return 0.0;
    }
    median(&votes)
}

fn anchor(row: &Lyric, voice: &[Sung], shift: f64) -> f64 {
    if row.text.is_empty() || !row.words.is_empty() {
        return row.t;
    }
    let t = row.t + shift;
    let lo = voice.partition_point(|n| n.at < t - 0.43);
    let hi = voice.partition_point(|n| n.at <= t + 0.27);
    let rank = |j: usize| {
        let pause = if j == 0 {
            1.0
        } else {
            ((voice[j].at - voice[j - 1].at) / 0.7).min(1.0)
        };
        (voice[j].at - t).abs() - 0.39 * pause - 0.06 * voice[j].force
    };
    (lo..hi)
        .min_by(|&a, &b| rank(a).total_cmp(&rank(b)))
        .map_or(row.t, |j| voice[j].at)
}

/// Split a merged vocal span for text positions only, always subdividing the
/// longest remaining interval first. Never add attacks to the performance.
fn subdivide(notes: &[Sung], n: usize) -> Vec<f64> {
    let lengths: Vec<_> = notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let next = notes.get(i + 1).map_or(note.release, |m| m.tick);
            (note.release.min(note.tick + 2.0 * Q).min(next) - note.tick).max(1.0)
        })
        .collect();
    let mut sizes = vec![1; notes.len()];
    for _ in notes.len()..n {
        let mut longest = 0;
        for i in 1..notes.len() {
            if lengths[i] / sizes[i] as f64 > lengths[longest] / sizes[longest] as f64 {
                longest = i;
            }
        }
        sizes[longest] += 1;
    }
    let mut places = Vec::with_capacity(n);
    for (i, note) in notes.iter().enumerate() {
        for j in 0..sizes[i] {
            places.push(note.tick + lengths[i] * j as f64 / sizes[i] as f64);
        }
    }
    places
}

/// For melismas, choose an increasing subsequence of attacks. Favor audible
/// consonants, roughly even spacing, and sustained notes at phrase endings.
fn select(notes: &[Sung], n: usize) -> Vec<f64> {
    let k = notes.len();
    if n == 1 {
        return vec![notes[0].tick];
    }
    if k < n {
        return subdivide(notes, n);
    }
    if k == n {
        return notes.iter().map(|note| note.tick).collect();
    }
    let ideal = |i: usize| (i * (k - 1)) as f64 / (n - 1) as f64;
    if n * k > 60_000 {
        return (0..n)
            .map(|i| notes[ideal(i).round_ties_even() as usize].tick)
            .collect();
    }

    let mut back = vec![vec![0; k]; n];
    let mut prev = vec![f64::INFINITY; k];
    prev[0] = 0.0;
    for (i, links) in back.iter_mut().enumerate().skip(1) {
        let mut cur = vec![f64::INFINITY; k];
        let (mut best, mut arg) = (f64::INFINITY, 0);
        for j in i..=k - n + i {
            if prev[j - 1] < best {
                best = prev[j - 1];
                arg = j - 1;
            }
            let note = &notes[j];
            let distance = (j as f64 - ideal(i)) / (k as f64 / n as f64);
            let sustain = ((note.release - note.tick) / Q).min(1.0);
            cur[j] = best + 0.24 * distance.powi(2)
                - 0.8 * note.force
                - 0.53 * sustain * if i + 1 == n { 2.0 } else { 1.0 };
            links[j] = arg;
        }
        prev = cur;
    }
    let mut j = (n - 1..k)
        .min_by(|&a, &b| prev[a].total_cmp(&prev[b]))
        .unwrap();
    let mut places = vec![0.0; n];
    for i in (0..n).rev() {
        places[i] = notes[j].tick;
        j = back[i][j];
    }
    places
}

fn tick(beats: &[Beat], duration: f64, t: f64) -> f64 {
    let i = beats.partition_point(|b| b.t <= t).saturating_sub(1);
    let start = beats[i].t;
    let end = beats.get(i + 1).map_or(duration, |beat| beat.t);
    Q * (i as f64 + ((t - start) / (end - start)).clamp(0.0, 1.0))
}

/// `melody_onsets` contains one onset per original melody note (no tied
/// continuations). Results are (score tick, printed token, lyric row index).
pub fn align(chart: &Chart, melody_onsets: &[usize], end_tick: usize) -> Vec<(f64, String, usize)> {
    let mut rows = chart.lyrics.clone();
    if rows.is_empty()
        || chart.beats.is_empty()
        || end_tick == 0
        || validate(&mut rows, chart.duration).is_err()
    {
        return Vec::new();
    }
    debug_assert_eq!(melody_onsets.len(), chart.melody.len());
    let tick = |t| tick(&chart.beats, chart.duration, t);
    let voice: Vec<_> = chart
        .melody
        .iter()
        .zip(melody_onsets)
        .filter(|(note, _)| note.source == "voice")
        .map(|(note, &onset)| Sung {
            at: note.t,
            end: note.end,
            tick: onset as f64,
            release: tick(note.end),
            force: note.attack.unwrap_or(0.45),
        })
        .collect();
    let shift = line_offset(&rows, &voice);
    let mut starts = Vec::with_capacity(rows.len() + 1);
    for (i, row) in rows.iter().enumerate() {
        let mut start = anchor(row, &voice, shift);
        let next = rows.get(i + 1).map_or(chart.duration, |r| r.t);
        if starts.last().is_some_and(|&prev| start <= prev) || start >= next {
            start = row.t; // Snapping must never reorder adjacent lines.
        }
        starts.push(start);
    }
    starts.push(chart.duration);

    let mut output = Vec::new();
    let mut last = 0.0;
    for (i, row) in rows.iter().enumerate() {
        let (start, stop) = (starts[i], starts[i + 1]);
        let mut place = |t: f64, word: String| {
            last = t.max(last).min(end_tick as f64 - 0.01);
            output.push((last, word, i));
        };
        if !row.words.is_empty() {
            for (j, (t, word)) in row.words.iter().enumerate() {
                let units = tokens(word);
                let n = units.len() as f64;
                let next = row
                    .words
                    .get(j + 1)
                    .map_or_else(|| stop.min(t + (0.31 * n).max(0.2)), |w| w.0);
                for (k, unit) in units.into_iter().enumerate() {
                    place(tick(t + (next - t) * k as f64 / n), unit);
                }
            }
            continue;
        }
        let units = tokens(&row.text);
        let n = units.len();
        if n == 0 {
            continue;
        }
        let a = voice.partition_point(|note| note.at < start);
        let b = voice.partition_point(|note| note.at < stop);
        let mut candidates = &voice[a..b];
        for j in n..candidates.len() {
            // Keep the last syllable before an instrumental break.
            if candidates[j].tick - candidates[j - 1].release > Q * 1.3 {
                candidates = &candidates[..j];
                break;
            }
        }
        if candidates.is_empty() {
            let lo = tick(start);
            let span = (tick(stop) - lo).min((0.65 * n as f64 * Q).max(1.5 * Q));
            for (j, unit) in units.into_iter().enumerate() {
                place(lo + span * j as f64 / n as f64, unit);
            }
        } else {
            for (t, unit) in select(candidates, n).into_iter().zip(units) {
                place(t, unit);
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chart::Note;

    fn grid() -> Chart {
        Chart {
            duration: 16.0,
            bpm: 120.0,
            beats: (0..32)
                .map(|i| Beat {
                    t: i as f64 / 2.0,
                    ..Beat::default()
                })
                .collect(),
            ..Chart::default()
        }
    }

    fn lyric(t: f64, text: &str) -> Lyric {
        Lyric {
            t,
            text: text.into(),
            words: vec![],
        }
    }

    fn note(tick: f64, release: f64, force: f64) -> Sung {
        Sung {
            at: tick / 32.0,
            end: release / 32.0,
            tick,
            release,
            force,
        }
    }

    #[test]
    fn offset_requires_several_agreeing_breaths() {
        let voice: Vec<_> = (0..6)
            .map(|i| {
                let t = (i * 3 + 1) as f64;
                note(t * 32.0, (t + 0.4) * 32.0, 0.45)
            })
            .collect();
        let mut rows: Vec<_> = voice.iter().map(|n| lyric(n.at + 0.35, "甲")).collect();
        rows[0].t -= 0.7;
        assert!((line_offset(&rows, &voice) + 0.35).abs() < 1e-10);
        assert_eq!(line_offset(&rows[..3], &voice), 0.0);
        rows[1].t -= 0.7;
        rows[2].t -= 0.7;
        assert_eq!(line_offset(&rows, &voice), 0.0);
    }

    #[test]
    fn first_word_follows_phrase_not_the_third_pick() {
        let mut chart = grid();
        let mut onsets = Vec::new();
        let mut voice = Vec::new();
        for a in (1..15).step_by(3) {
            chart.lyrics.push(lyric(a as f64 + 0.39, "甲乙丙"));
            for j in 0..3 {
                let t = a as f64 + 0.2 * j as f64;
                chart.melody.push(Note {
                    t,
                    end: t + 0.2,
                    attack: Some(0.12),
                    source: "voice".into(),
                    ..Note::default()
                });
                voice.push(note(t * 32.0, (t + 0.2) * 32.0, 0.12));
                onsets.push((t * 32.0).round() as usize);
            }
        }
        let original = chart.clone();
        let placed = align(&chart, &onsets, 512);
        assert_eq!(
            placed.iter().map(|p| p.0).collect::<Vec<_>>(),
            onsets.iter().map(|&n| n as f64).collect::<Vec<_>>()
        );
        assert_eq!(chart, original);
        for row in &mut chart.lyrics {
            row.words.push((row.t, row.text.clone()));
        }
        assert_eq!(line_offset(&chart.lyrics, &voice), 0.0);
        assert!(align(&chart, &onsets, 512)[0].0 > onsets[0] as f64);
    }

    #[test]
    fn mixed_scripts_keep_punctuation_and_group_narrow_words() {
        assert_eq!(
            tokens("«Co-operate» （甲）乙…“測試” Hangul한글 １２３ A1B2!"),
            [
                "«Co-operate»",
                "（甲）",
                "乙…",
                "“測",
                "試”",
                "Hangul",
                "한",
                "글",
                "１",
                "２",
                "３",
                "A1B2!"
            ]
        );
        assert_eq!(
            tokens("abcdefghijklmnopq ｶﾀｶﾅ （"),
            ["abcdefghijklmnop", "q", "ｶﾀｶﾅ", "（"]
        );
    }

    #[test]
    fn splits_merged_notes_and_skips_ornaments() {
        let merged = [note(0.0, 20.0, 0.3), note(12.0, 56.0, 0.4)];
        assert_eq!(select(&merged, 6), [0.0, 6.0, 12.0, 20.0, 28.0, 36.0]);
        let melisma = [
            note(0.0, 2.0, 0.3),
            note(4.0, 7.0, 0.4),
            note(8.0, 22.0, 1.0),
            note(24.0, 25.0, 0.1),
        ];
        assert_eq!(select(&melisma, 2), [0.0, 8.0]);
        assert_eq!(select(&melisma, 3), [0.0, 4.0, 8.0]);
    }

    #[test]
    fn instrumental_notes_do_not_capture_words_or_bridge_a_rest() {
        let mut chart = grid();
        chart.lyrics = vec![lyric(0.0, "甲乙"), lyric(5.0, "丙丁")];
        for (t, source) in [
            (0.0, "voice"),
            (0.5, "voice"),
            (4.0, "voice"),
            (5.2, "instrument"),
        ] {
            chart.melody.push(Note {
                t,
                end: t + 0.3,
                source: source.into(),
                ..Note::default()
            });
        }
        let words = align(&chart, &[0, 16, 128, 166], 512);
        assert_eq!(
            words,
            [
                (0.0, "甲".into(), 0),
                (16.0, "乙".into(), 0),
                (160.0, "丙".into(), 1),
                (172.0, "丁".into(), 1),
            ]
        );
    }

    #[test]
    fn explicit_word_times_follow_variable_beats_and_stop_before_the_final_tick() {
        let mut chart = grid();
        chart.beats[1].t = 0.25;
        chart.lyrics = vec![Lyric {
            words: vec![
                (0.0, "甲乙".into()),
                (0.5, "丙".into()),
                (17.0, "丁".into()),
            ],
            ..lyric(0.0, "甲乙丙丁")
        }];
        let words = align(&chart, &[], 512);
        assert_eq!(words[0].0, 0.0);
        assert_eq!(words[1].0, 16.0);
        assert!((words[2].0 - 64.0 / 3.0).abs() < 1e-10);
        assert_eq!(words[3].0, 511.99);
    }
}
