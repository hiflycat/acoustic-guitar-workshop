use serde::Deserialize;
use std::fs;
use std::path::Path;

// Only decode what the editor displays. The engine validates the complete
// chart and applies one-based edits before transposing a copy.
#[derive(Deserialize)]
struct Chart {
    bpm: f64,
    beats: Vec<Beat>,
    melody: Vec<Note>,
}

#[derive(Deserialize)]
struct Beat {
    t: f64,
    chord: String,
}

#[derive(Deserialize)]
struct Note {
    t: f64,
    midi: i32,
}

pub struct Row {
    pub time: f64,
    pub original: String,
    pub change: String,
}

pub struct Corrections {
    pub bpm: f64,
    pub rows: [Vec<Row>; 2],
}

fn valid_chord(value: &str) -> bool {
    if value == "-" {
        return true;
    }
    let root = value.strip_suffix('7').unwrap_or(value);
    let root = root.strip_suffix('m').unwrap_or(root);
    let Some((first, accidental)) = root.as_bytes().split_first() else {
        return false;
    };
    match accidental {
        b"" => matches!(first.to_ascii_uppercase(), b'A'..=b'G'),
        b"#" => b"ACDFG".contains(&first.to_ascii_uppercase()),
        b"b" => b"ABDEG".contains(&first.to_ascii_uppercase()),
        _ => false,
    }
}

impl Corrections {
    pub fn read(path: &Path) -> Option<Self> {
        let info = path.metadata().ok()?;
        if !info.is_file() || info.len() > 9_000_000 {
            return None;
        }
        Self::parse(&fs::read(path).ok()?)
    }

    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let chart: Chart =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()?;
        if !(2..7000).contains(&chart.beats.len()) || chart.melody.len() > 16_000 {
            return None;
        }
        let beats = chart
            .beats
            .into_iter()
            .map(|item| Row {
                time: item.t,
                original: item.chord,
                change: String::new(),
            })
            .collect();
        let melody = chart
            .melody
            .into_iter()
            .map(|item| Row {
                time: item.t,
                original: item.midi.to_string(),
                change: String::new(),
            })
            .collect();
        Some(Self {
            bpm: chart.bpm,
            rows: [beats, melody],
        })
    }

    pub fn arguments(&self, tempo: &str) -> Result<Vec<String>, String> {
        let Some(bpm) = tempo
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|n| (20.0..=320.0).contains(n))
        else {
            return Err("请输入 20 至 320 之间的速度。".into());
        };
        let mut args = Vec::new();
        if bpm != self.bpm {
            args.extend(["--tempo".into(), bpm.to_string()]);
        }
        for (part, rows) in self.rows.iter().enumerate() {
            for (index, row) in rows.iter().enumerate() {
                let edit = row.change.trim();
                if edit.is_empty() {
                    continue;
                }
                let number = index + 1;
                if part == 0 && !valid_chord(edit) {
                    return Err(format!("第 {number} 拍和弦不适用于此编配。"));
                }
                if part == 1
                    && (!edit.bytes().all(|b| b.is_ascii_digit())
                        || !edit.parse::<u8>().is_ok_and(|n| (40..=78).contains(&n)))
                {
                    return Err(format!("第 {number} 个音的 MIDI 音高超出范围。"));
                }
                args.push(["--chord", "--note"][part].into());
                args.push(format!("{number}={edit}"));
            }
        }
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_are_sorted_by_part_and_one_based_index() {
        let mut edits = Corrections::parse(
            br#"{"bpm":120,"beats":[{"t":0,"chord":"C"},
            {"t":0.5,"chord":"C"}],"melody":[{"t":1.2,"midi":62}]}"#,
        )
        .unwrap();
        assert!(edits.arguments("120").unwrap().is_empty());
        edits.rows[1][0].change = "40".into();
        edits.rows[0][1].change = " Bb ".into();
        edits.rows[0][0].change = "F#m7".into();
        assert_eq!(
            edits.arguments("96").unwrap(),
            [
                "--tempo", "96", "--chord", "1=F#m7", "--chord", "2=Bb", "--note", "1=40"
            ]
        );
        edits.rows[1][0].change = "79".into();
        assert!(edits.arguments("120").is_err());
        edits.rows[1][0].change = "78".into();
        assert!(edits.arguments("320").is_ok());
        assert!(edits.arguments("NaN").is_err());
    }

    #[test]
    fn the_editor_only_allows_the_supported_chord_names() {
        for chord in ["-", "C", "c#m7", "Bb7", "Am", "Db", "F#", "g7"] {
            assert!(valid_chord(chord));
        }
        for chord in ["", "A##", "Cm77", "E#", "Bb9", "G7m", "Cb", "×", "H", "G/B"] {
            assert!(!valid_chord(chord));
        }
    }
}
