//! Local LRC files and embedded chart lyrics. A chart title is only ever
//! compared with directory entries; it cannot select a path to read.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Result, bail, ensure};
use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::chart::{Chart, Lyric};

#[path = "lyrics/lrc.rs"]
mod lrc;
#[path = "lyrics/timing.rs"]
mod timing;
pub use timing::align;

const INVALID: &str = "歌词数据无效，请检查 LRC 时间、长度或编配中的 lyrics。";
const MAX_ROWS: usize = 6_000;
const MAX_LINE: usize = 600;
const MAX_TEXT: usize = 65_000;

fn space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\x1c'..='\x1f')
}

fn clean(text: &str) -> String {
    static HIDDEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{C}--[\s\x1c-\x1f]]").unwrap());
    let normalized: String = text.nfc().collect();
    HIDDEN
        .replace_all(&normalized, "")
        .split(space)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn words_match(words: &[(f64, String)], text: &str) -> bool {
    words
        .iter()
        .flat_map(|(_, word)| word.chars())
        .filter(|&c| c != ' ')
        .eq(text.chars().filter(|&c| c != ' '))
}

/// Validate chart or LRC rows, dropping unreliable word timing while keeping
/// the line when its words agree with its text but their times run backwards.
pub fn validate(rows: &mut [Lyric], duration: f64) -> Result<()> {
    ensure!(rows.len() <= MAX_ROWS, INVALID);
    let mut last = -1.0;
    let mut size = 0;
    for row in rows {
        ensure!((0.0..duration).contains(&row.t) && row.t > last, INVALID);
        last = row.t;
        row.text = clean(&row.text);
        let len = row.text.chars().count();
        size += len;
        ensure!(len <= MAX_LINE && size <= MAX_TEXT, INVALID);
        if row.words.is_empty() {
            continue;
        }
        ensure!(
            row.words.len() <= MAX_LINE
                && row.words.iter().all(|(t, _)| (0.0..86400.0).contains(t))
                && words_match(&row.words, &row.text),
            INVALID
        );
        if row.words.is_sorted_by(|a, b| a.0 <= b.0) {
            for (_, word) in &mut row.words {
                *word = clean(word);
            }
        } else {
            row.words.clear();
        }
    }
    Ok(())
}

fn norm(s: &str) -> String {
    // Full Unicode case folding expands ligatures and unifies final sigma.
    // Dotless i, capital sharp S and Cherokee differ from upper-then-lower.
    let mut folded = String::new();
    for c in s.nfc() {
        match c {
            'ı' => folded.push(c),
            'ẞ' => folded.push_str("ss"),
            '\u{13a0}'..='\u{13fd}' | '\u{ab70}'..='\u{abbf}' => folded.extend(c.to_uppercase()),
            _ => folded.extend(c.to_uppercase().flat_map(char::to_lowercase)),
        }
    }
    folded
}

fn stem(path: &Path) -> String {
    norm(&path.file_stem().unwrap_or_default().to_string_lossy())
}

fn directory(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
}

/// Aliases used both to count collisions in a batch and to find sidecars.
pub fn song_names(source: &Path, title: Option<&str>) -> HashSet<String> {
    // Recognize both the original and current export folder suffixes.
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:（[A-G][b#]?调）| \([A-G][b#]?\))$").unwrap());
    let mut names = HashSet::from([stem(source)]);
    if has_extension(source, "json") {
        if let Some(title) = title {
            let name = Path::new(title).file_name().unwrap_or_default();
            names.insert(norm(&name.to_string_lossy()));
        }
        if source.file_stem().is_some_and(|s| s == "编配") {
            let folder = directory(source).file_name().unwrap_or_default();
            names.insert(norm(&KEY.replace(&folder.to_string_lossy(), "")));
        }
    }
    names
}

fn choose(
    source: &Path,
    sidecars: &[PathBuf],
    only_one: bool,
    ambiguous: &HashSet<String>,
    mut names: HashSet<String>,
) -> Result<Option<PathBuf>> {
    let dir = directory(source);
    if let Some(file) = sidecars
        .iter()
        .find(|p| directory(p) == dir && names.contains(&stem(p)))
    {
        return Ok(Some(file.clone()));
    }
    if only_one && let [file] = sidecars {
        return Ok(Some(file.clone()));
    }

    // Automatic lookup only considers regular files, never symlinks.
    let adjacent = source.with_extension("lrc");
    if adjacent.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Ok(Some(adjacent));
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if has_extension(&path, "lrc")
                && names.contains(&stem(&path))
                && entry.file_type().is_ok_and(|kind| kind.is_file())
            {
                return Ok(Some(path));
            }
        }
    }

    // The generic exported chart filename cannot identify a different song.
    if has_extension(source, "json") {
        names.remove("编配");
    }
    names.retain(|name| !ambiguous.contains(name));
    let mut matches = sidecars.iter().filter(|p| names.contains(&stem(p)));
    let chosen = matches.next();
    ensure!(
        matches.next().is_none(),
        "有多份同名歌词，请将各自的 LRC 放到对应歌曲旁边。"
    );
    Ok(chosen.cloned())
}

/// Prefer a selected pair, then a local match, then an unambiguous batch
/// match. Keep embedded lyrics if automatic discovery finds a broken file.
pub fn attach(
    chart: &mut Chart,
    source: &Path,
    sidecars: &[PathBuf],
    only_one: bool,
    ambiguous: &HashSet<String>,
) -> Result<String> {
    let names = song_names(source, Some(&chart.title));
    let chosen = choose(source, sidecars, only_one, ambiguous, names)?;
    validate(&mut chart.lyrics, chart.duration)?;
    if let Some(path) = chosen {
        match lrc::load(&path, chart) {
            Ok(rows) => {
                chart.lyrics = rows;
                if chart.lyrics.is_empty() {
                    return Ok("片段内没有歌词".into());
                }
            }
            Err(e) if sidecars.contains(&path) => bail!("无法载入所选 LRC：{e}"),
            Err(_) => return Ok("同名 LRC 无法读取".into()),
        }
    }
    Ok(String::new())
}

#[cfg(test)]
#[path = "lyrics/tests.rs"]
mod tests;
