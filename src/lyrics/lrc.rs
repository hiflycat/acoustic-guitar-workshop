use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{Result, anyhow, ensure};
use encoding_rs::{BIG5, GB18030, UTF_8, UTF_16BE, UTF_16LE};
use regex::{Captures, Regex};

use super::{INVALID, MAX_ROWS, MAX_TEXT, clean, space, validate, words_match};
use crate::chart::{Chart, Lyric};

const MAX_FILE: usize = 1_500_000;
static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d{1,3}):([0-5]?\d)(?:[.:](\d{1,3}))?\]").unwrap());
static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<(\d{1,3}):([0-5]?\d)(?:[.:](\d{1,3}))?>").unwrap());
static OFFSET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\[offset\s*:\s*([+-]?\d{1,7})\s*\]").unwrap());
static CREDIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:作[詞词曲]|[詞词曲]|填[詞词]|[编編]曲|[製制]作人?|制作团队|[演原]唱|",
        r"监制|录音|混音|发行|版权|歌词|Lyric(?:s|ist)?|Compos(?:er|ed by)|",
        r"Arrang(?:er|ed by)|Producer|Mixed by|LRC)\s*[:：]"
    ))
    .unwrap()
});

// The previous importer uses GB18030-2000. encoding_rs follows the web
// standard, including a standalone 0x80 and later reassignments of private
// characters. Use the original bytes to distinguish the four-byte aliases.
fn gb18030(mut data: &[u8]) -> Option<String> {
    let decoded = GB18030.decode_without_bom_handling_and_without_replacement(data)?;
    let mut text = String::with_capacity(decoded.len());
    for ch in decoded.chars() {
        let len = match data {
            [0..=0x7f, ..] => 1,
            [0x80, ..] => return None,
            [_, b'0'..=b'9', ..] => 4,
            _ => 2,
        };
        let (bytes, rest) = data.split_at_checked(len)?;
        data = rest;
        let code = match bytes {
            [0xa3, 0xa0] => 0xe5e5,
            [0xa6, b @ 0xd9..=0xdf] => 0xe78d + u32::from(b - 0xd9),
            [0xa6, 0xec] => 0xe794,
            [0xa6, 0xed] => 0xe795,
            [0xa6, 0xf3] => 0xe796,
            [0xa8, 0xbc] => 0xe7c7,
            [
                0xfe,
                b @ (0x59 | 0x61 | 0x66 | 0x67 | 0x6d | 0x7e | 0x90 | 0xa0),
            ] => 0xe81e + u32::from(b - 0x59) - u32::from(*b > 0x7f),
            [0x81, 0x35, 0xf4, 0x37] => 0x1e3f,
            _ => ch as u32,
        };
        text.push(char::from_u32(code)?);
    }
    Some(text)
}

fn decode(data: &[u8]) -> Result<Cow<'_, str>> {
    ensure!(data.len() <= MAX_FILE, "歌词文件过大。");
    let decoded = if let Some(data) = data.strip_prefix(b"\xff\xfe") {
        UTF_16LE.decode_without_bom_handling_and_without_replacement(data)
    } else if let Some(data) = data.strip_prefix(b"\xfe\xff") {
        UTF_16BE.decode_without_bom_handling_and_without_replacement(data)
    } else {
        UTF_8
            .decode_without_bom_handling_and_without_replacement(
                data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data),
            )
            .or_else(|| gb18030(data).map(Cow::Owned))
            .or_else(|| BIG5.decode_without_bom_handling_and_without_replacement(data))
    };
    decoded.ok_or_else(|| anyhow!("不能识别歌词编码，请将 LRC 存为 UTF-8。"))
}

// A regex \d can also match non-ASCII decimal digits. Unicode assigns them
// in contiguous sets of ten, in numerical order.
fn number(s: &str) -> i32 {
    static DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").unwrap());
    if let Ok(n) = s.parse() {
        return n;
    }
    let n = s.trim_start_matches(['+', '-']).chars().fold(0, |n, c| {
        let mut start = c as u32;
        while char::from_u32(start - 1)
            .is_some_and(|prev| DIGIT.is_match(prev.encode_utf8(&mut [0; 4])))
        {
            start -= 1;
        }
        n * 10 + ((c as u32 - start) % 10) as i32
    });
    if s.starts_with('-') { -n } else { n }
}

fn stamp(tag: &Captures<'_>) -> f64 {
    let fraction = tag.get(3).map_or(0, |digits| {
        let s = digits.as_str();
        number(s) * 10_i32.pow(3 - s.chars().count() as u32)
    });
    (number(&tag[1]) * 60 + number(&tag[2])) as f64 + fraction as f64 / 1000.0
}

// Rows use 0.1 ms precision. Keep integer keys so repeated tags and clamped
// negative starts collide exactly, even when excerpt_start is fractional.
fn time_key(t: f64) -> i64 {
    let value = t * 10_000.0;
    if value.fract().abs() == 0.5 {
        // Scaling can hide which side of the rounding boundary t was on.
        let residual = t.mul_add(10_000.0, -value);
        if residual != 0.0 {
            return if residual < 0.0 {
                value.floor()
            } else {
                value.ceil()
            } as i64;
        }
    }
    value.round_ties_even() as i64
}

fn seconds(key: i64) -> f64 {
    key as f64 / 10_000.0
}

fn word_times(body: &str, text: &str) -> Vec<(f64, String)> {
    let mut tags = WORD.captures_iter(body).peekable();
    let mut words = Vec::new();
    while let Some(tag) = tags.next() {
        let end = tags
            .peek()
            .map_or(body.len(), |m| m.get(0).unwrap().start());
        let token = clean(&body[tag.get(0).unwrap().end()..end]);
        if !token.is_empty() {
            words.push((stamp(&tag), token));
        }
    }
    if !words_match(&words, text) {
        words.clear();
    }
    words
}

fn parse(text: &str, duration: f64, start: Option<f64>) -> Result<Vec<Lyric>> {
    let earliest = if start.is_some() { 0 } else { -10_000 };
    let shift = start.unwrap_or(0.0)
        + OFFSET
            .captures(text)
            .map_or(0.0, |m| number(&m[1]) as f64 / 1000.0);
    let mut rows = BTreeMap::<i64, Lyric>::new();
    let mut size = 0;
    let lines = text.split([
        '\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}',
    ]);
    for line in lines {
        let line = line.trim_matches(space);
        if !line.starts_with('[') {
            continue;
        }
        let mut body_start = 0;
        let mut tags = Vec::new();
        for tag in TAG.captures_iter(line) {
            body_start = tag.get(0).unwrap().end();
            tags.push(stamp(&tag));
        }
        let Some(&first) = tags.first() else { continue };
        let body = line[body_start..].trim_matches(space);
        let text = clean(&WORD.replace_all(body, ""));
        if CREDIT.is_match(&text) {
            continue;
        }
        let timed = word_times(body, &text);
        for tag in tags {
            let mut key = time_key(tag - shift);
            // Repeated line tags reuse the first line's relative word times.
            // Delay copying words until the row survives clipping and collisions.
            let base = tag - first - shift;
            let mut kept = timed
                .iter()
                .map(|(v, word)| (time_key(v + base), word))
                .filter(|(t, _)| start.is_none() || (0.0..duration).contains(&seconds(*t)))
                .peekable();
            if !timed.is_empty() {
                let Some(&(first_word, _)) = kept.peek() else {
                    continue;
                };
                // A line can straddle the excerpt even if its tag falls outside.
                if start.is_some() && !(0.0..duration).contains(&seconds(key)) {
                    key = first_word;
                }
            }
            if seconds(key) >= duration || key < earliest {
                continue;
            }
            let key = key.max(0);
            if rows.get(&key).is_some_and(|row| !row.text.is_empty()) {
                continue; // Keep the first nonempty language at this timestamp.
            }
            let words: Vec<_> = kept
                .map(|(t, word)| (seconds(t.max(0)), word.clone()))
                .collect();
            let text = if words.len() != timed.len() {
                words.iter().map(|(_, word)| word.as_str()).collect()
            } else {
                text.clone()
            };
            // Bound expansion of many timestamps sharing one large body.
            size += text.chars().count();
            ensure!(size <= MAX_TEXT, INVALID);
            rows.insert(
                key,
                Lyric {
                    t: seconds(key),
                    text,
                    words,
                },
            );
            ensure!(rows.len() <= MAX_ROWS, INVALID);
        }
    }
    let mut rows: Vec<_> = rows.into_values().collect();
    validate(&mut rows, duration)?;
    Ok(rows)
}

pub(super) fn load(path: &Path, chart: &Chart) -> Result<Vec<Lyric>> {
    ensure!(path.is_file(), "没有找到歌词文件。");
    let mut data = Vec::new();
    File::open(path)?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut data)?;
    let text = decode(&data)?;
    // LRC timestamps and excerpt_start both live on the original recording's
    // clock. Convert to the chart's current tempo only after clipping.
    let factor = chart.source_bpm.map_or(1.0, |bpm| bpm / chart.bpm);
    let mut rows = parse(&text, chart.duration / factor, chart.excerpt_start)?;
    if rows.iter().all(|row| row.text.is_empty()) {
        ensure!(
            chart.excerpt_start.is_some() && TAG.is_match(&text),
            "LRC 中没有可用的带时间歌词。"
        );
        return Ok(Vec::new());
    }
    if factor != 1.0 {
        for row in &mut rows {
            row.t *= factor;
            for (t, _) in &mut row.words {
                *t *= factor;
            }
        }
        validate(&mut rows, chart.duration)?;
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(t: f64, text: &str, words: &[(f64, &str)]) -> Lyric {
        Lyric {
            t,
            text: text.into(),
            words: words.iter().map(|&(v, w)| (v, w.into())).collect(),
        }
    }

    #[test]
    fn handles_boms_gb18030_and_invalid_files() -> Result<()> {
        let text = "[00:00.0]甲乙𠀀";
        let mut le = vec![0xff, 0xfe];
        let mut be = vec![0xfe, 0xff];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(decode(&le)?, text);
        assert_eq!(decode(&be)?, text);
        assert_eq!(decode(format!("\u{feff}{text}").as_bytes())?, text);
        assert_eq!(decode(b"[00:00.0]\xbc\xd7\xd2\xd2\x952\x826")?, text);
        assert_eq!(decode(b"\x815\xf47\xa8\xbc\xfe\xa0")?, "ḿ\u{e7c7}\u{e864}");
        assert!(decode(b"\x80").is_err());
        assert!(decode(b"\xff\xfe\x00").is_err());
        assert!(decode(b"\xff").is_err());
        assert!(decode(&vec![0; MAX_FILE + 1]).is_err());
        Ok(())
    }

    #[test]
    fn excerpt_lyrics_use_the_same_clock_as_the_audio() -> Result<()> {
        let rows = parse(
            "[00:01.00]前\n[00:16.00]<00:16.00>甲<00:17.00>乙\n[00:30.00]后",
            15.0,
            Some(15.0),
        )?;
        assert_eq!(rows, [row(1.0, "甲乙", &[(1.0, "甲"), (2.0, "乙")])]);
        Ok(())
    }

    #[test]
    fn excerpt_trims_word_timestamps_at_both_edges() -> Result<()> {
        let rows = parse(
            "[00:14.00]<00:14.00>前<00:15.60>中\n[00:29.00]<00:29.00>内<00:30.50>外",
            15.0,
            Some(15.0),
        )?;
        assert_eq!(
            rows,
            [
                row(0.6, "中", &[(0.6, "中")]),
                row(14.0, "内", &[(14.0, "内")])
            ]
        );
        Ok(())
    }

    #[test]
    fn repeated_tags_use_relative_words_and_keep_the_first_nonempty_language() -> Result<()> {
        let raw = concat!(
            "[00:2:25]\n[00:2:25][0:4.250]<00:02.25>甲<0:02.5>乙\r\n",
            "[OfFsEt : +250]\n[00:02.25]翻译\n[00:00.50]作词：忽略\n[00:00.00]先\n",
            "[00:03.00]前<00:03.2>后\n[00:08.0]\u{2028}[00:01]CoMposed by: omitted\n",
            "{\"t\": \"[00:06.00]跳过\"}"
        );
        assert_eq!(
            parse(raw, 10.0, None)?,
            [
                row(0.0, "先", &[]),
                row(2.0, "甲乙", &[(2.0, "甲"), (2.25, "乙")]),
                row(2.75, "前后", &[]),
                row(4.0, "甲乙", &[(4.0, "甲"), (4.25, "乙")]),
                row(7.75, "", &[]),
            ]
        );
        Ok(())
    }

    #[test]
    fn negative_lead_in_clamps_only_for_a_whole_recording() -> Result<()> {
        let raw = "[offset:+1250]\n[00:00]丢\n[00:00.25]<00:00.25>甲<00:01.50>乙\n[00:02]内";
        assert_eq!(
            parse(raw, 3.0, None)?,
            [
                row(0.0, "甲乙", &[(0.0, "甲"), (0.25, "乙")]),
                row(0.75, "内", &[]),
            ]
        );
        assert_eq!(
            parse(raw, 3.0, Some(0.0))?,
            [row(0.25, "乙", &[(0.25, "乙")]), row(0.75, "内", &[]),]
        );
        Ok(())
    }

    #[test]
    fn unicode_digits_and_fractional_excerpt_starts() -> Result<()> {
        let rows = parse(
            "[offset:-０５０]\n[００:0１.０２]甲\n[0:01.２３４]乙",
            3.0,
            None,
        )?;
        assert_eq!(rows, [row(1.07, "甲", &[]), row(1.284, "乙", &[])]);
        let rows = parse("[0:01]甲\n[00:02]乙\n[00:03]丙", 4.0, Some(0.00005))?;
        assert_eq!(
            rows,
            [
                row(1.0, "甲", &[]),
                row(1.9999, "乙", &[]),
                row(3.0, "丙", &[])
            ]
        );
        Ok(())
    }
}
