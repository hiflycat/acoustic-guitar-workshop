use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

pub const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
pub const FLATS: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
];
pub const TOP_NOTE: i32 = 78;
pub const TUNING: [i32; 7] = [0, 64, 59, 55, 50, 45, 40];

// A missing optional field has a default. An explicit JSON null is not a
// valid timestamp, pitch adjustment or groove.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Beat {
    pub t: f64,
    pub chord: String,
    pub group: bool,
    pub level: f64,
    pub intensity: f64,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub groove: Option<[[f64; 2]; 2]>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub bass: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unpitched: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Note {
    pub t: f64,
    pub end: f64,
    pub midi: i32,
    pub velocity: f64,
    pub source: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub attack: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub octave_shift: Option<i32>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Lyric {
    pub t: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<(f64, String)>,
}

impl<'de> Deserialize<'de> for Lyric {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Row {
            t: f64,
            text: String,
            #[serde(default, deserialize_with = "present")]
            words: Option<Vec<(f64, String)>>,
        }
        let row = Row::deserialize(d)?;
        if row.words.as_ref().is_some_and(Vec::is_empty) && !row.text.trim().is_empty() {
            return Err(serde::de::Error::custom("逐字时间与歌词不匹配。"));
        }
        Ok(Self {
            t: row.t,
            text: row.text,
            words: row.words.unwrap_or_default(),
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Chart {
    pub version: u32,
    pub title: String,
    pub duration: f64,
    pub bpm: f64,
    pub major_scale: String,
    pub beats: Vec<Beat>,
    pub melody: Vec<Note>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_scale: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_bpm: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub excerpt_start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transpose_semitones: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lyrics: Vec<Lyric>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notation: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance: Option<Value>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

pub fn parts(chord: &str) -> (&str, &str) {
    let root = chord.trim_end_matches(['m', '7']);
    chord.split_at(root.len())
}

pub fn spell(chord: &str, scale: &str) -> String {
    let (root, suffix) = parts(chord);
    if matches!(scale, "F" | "A#" | "D#" | "G#" | "C#")
        && let Some(i) = NAMES.iter().position(|&n| n == root)
    {
        return format!("{}{suffix}", FLATS[i]);
    }
    chord.to_owned()
}
