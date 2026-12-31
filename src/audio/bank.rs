//! Session-local sample library. Inspect the indexes at preflight; decode and
//! calibrate each recording only when the performance first uses it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, de::DeserializeOwned};

use crate::{
    arranger::{Random, strum_sets},
    chart::TOP_NOTE,
    plan::Plan,
};

#[path = "bank/calibration.rs"]
mod calibration;
#[path = "bank/dsp.rs"]
mod dsp;
#[path = "bank/patches.rs"]
mod patches;
#[path = "bank/wav.rs"]
mod wav;

pub use dsp::{equalize, highpass, lowpass, treble};
pub use wav::read;

const RATE: usize = 48_000;
const TAKE_CACHE_SIZE: usize = 210;
type Frame = [f32; 2];
type Audio = Arc<[Frame]>;
type Clip = (Audio, usize); // recording and frame at which the attack falls

pub fn releases(midi: i32) -> &'static [u8] {
    match midi {
        40 => &[1],
        44 => &[5, 6],
        45 => &[7],
        47 => &[9],
        49 => &[10],
        51 | 52 => &[13],
        54 => &[15, 16],
        56 => &[18],
        57 => &[19],
        59 => &[21],
        61 => &[22, 23],
        63 => &[24],
        64 => &[25],
        66 => &[27],
        68 => &[29],
        69 => &[30],
        71 => &[32],
        73 => &[34],
        _ => &[],
    }
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !matches!(name, "" | "." | "..") && !name.contains(['/', '\\', '\0']),
        "音色库索引中的采样名称无效：{name:?}"
    );
    Ok(())
}

// `root` is canonical. Follow a symlink only if it stays inside the library.
fn local_file(root: &Path, relative: impl AsRef<Path>) -> Result<PathBuf> {
    let path = root.join(relative);
    let resolved = path
        .canonicalize()
        .with_context(|| format!("找不到音色库文件：{}", path.display()))?;
    ensure!(
        resolved.starts_with(root) && resolved.is_file(),
        "音色库文件路径无效：{}",
        path.display()
    );
    Ok(resolved)
}

fn room_file(root: &Path) -> Result<PathBuf> {
    let mut rooms = Vec::new();
    for entry in fs::read_dir(root)? {
        let name = entry?.file_name();
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b"room-Master")
            && bytes.ends_with(b".wav")
            && let Ok(path) = local_file(root, name)
        {
            rooms.push(path);
        }
    }
    rooms.into_iter().min().context("找不到房间响应采样")
}

fn index<T: DeserializeOwned>(root: &Path, file: &str) -> Result<Vec<T>> {
    let path = local_file(root, file)?;
    ensure!(path.metadata()?.len() <= 16 << 20, "{file} 音色库索引过大");
    serde_json::from_slice(&fs::read(path)?).with_context(|| format!("无法读取音色库索引 {file}"))
}

fn recording(root: &Path, folder: &str, name: &str) -> Result<PathBuf> {
    check_name(name)?;
    local_file(root, Path::new(folder).join(format!("{name}.wav")))
}

fn preflight(root: &Path) -> Result<()> {
    #[derive(Deserialize)]
    struct Entry {
        name: String,
    }

    local_file(root, "finger.wav")?;
    local_file(root, "shatter.wav")?;
    room_file(root)?;
    let notes = index::<Entry>(root, "notes.json")?;
    ensure!(!notes.is_empty(), "音符采样索引为空");
    for note in notes {
        recording(root, "keys", &note.name)?;
    }
    for k in (40..=TOP_NOTE).flat_map(releases) {
        recording(root, "keys", &format!("A_Rel_{k:02}"))?;
    }
    let mut strokes = HashSet::new();
    for entry in index::<Entry>(root, "strums.json")? {
        recording(root, "strokes", &entry.name)?;
        strokes.insert(entry.name);
    }
    for chord in ["E", "B", "A", "C#m", "G#m"] {
        let groups = strum_sets(chord).context("缺少扫弦指法")?;
        for k in groups.into_iter().flatten() {
            ensure!(
                strokes.contains(&format!("{chord}-{k}")),
                "扫弦采样索引不完整"
            );
        }
    }
    Ok(())
}

pub fn samples_available(library: &Path) -> bool {
    library
        .canonicalize()
        .is_ok_and(|root| preflight(&root).is_ok())
}

#[derive(Deserialize)]
struct Note {
    name: String,
    n: i32,
    c: f64,
    on: f64,
    cent: f64,
    bands: Vec<f64>,
}

#[derive(Deserialize)]
struct Stroke {
    name: String,
    ch: String,
    attack: f64,
    tuning: f64,
    avg: f64,
}

pub struct Bank {
    root: PathBuf,
    notes: HashMap<String, Note>,
    strokes: HashMap<String, Stroke>,
    patches: HashMap<i32, Vec<String>>,
    takes: VecDeque<((i32, String), Clip)>,
    brushes: HashMap<(String, usize), Clip>,
    cutoffs: HashMap<u8, Audio>,
    room: Option<Vec<Frame>>,
}

impl Bank {
    pub fn open(library: &Path) -> Result<Self> {
        let root = library.canonicalize().context("找不到木吉他音色库")?;
        let mut notes = HashMap::new();
        let mut order = Vec::new();
        for note in index::<Note>(&root, "notes.json")? {
            check_name(&note.name)?;
            // Strip the six-character instrument prefix, retaining the recorded
            // layer and fret suffix, e.g. A_Fin_L2B_II_04 -> L2B_II_04.
            let key: String = note.name.chars().skip(6).collect();
            ensure!(
                key.is_ascii()
                    && key.len() > 4
                    && key.as_bytes()[1].is_ascii_digit()
                    && note.bands.len() >= 6
                    && note.on >= 0.0
                    && (0..=127).contains(&note.n),
                "音符采样索引无效：{}",
                note.name
            );
            ensure!(
                notes.insert(key.clone(), note).is_none(),
                "重复的音符采样：{key}"
            );
            order.push(key);
        }
        ensure!(!notes.is_empty(), "音符采样索引为空");
        let patches = patches::pools(&notes, &order);
        let mut strokes = HashMap::new();
        for stroke in index::<Stroke>(&root, "strums.json")? {
            check_name(&stroke.name)?;
            let key = stroke.name.clone();
            ensure!(
                strokes.insert(key.clone(), stroke).is_none(),
                "重复的扫弦采样：{key}"
            );
        }
        Ok(Self {
            root,
            notes,
            strokes,
            patches,
            takes: VecDeque::new(),
            brushes: HashMap::new(),
            cutoffs: HashMap::new(),
            room: None,
        })
    }

    /// Select in playback order but return keys in the two original track orders.
    pub fn select(&self, plan: &Plan, rng: &mut Random) -> (Vec<String>, Vec<String>) {
        patches::select(&self.patches, plan, rng)
    }

    /// A slide crosses a ringing fret without making a new attack. Draw
    /// uniformly from its pool, independently of the plucked-note history.
    pub(super) fn slide_take(&mut self, midi: i32, rng: &mut Random) -> Result<Clip> {
        let pool = self
            .patches
            .get(&midi)
            .filter(|pool| !pool.is_empty())
            .with_context(|| format!("找不到 MIDI {midi} 的滑音采样"))?;
        let key = rng.choice(pool);
        self.take(midi, &key)
    }

    pub fn take(&mut self, midi: i32, key: &str) -> Result<Clip> {
        if let Some(i) = self
            .takes
            .iter()
            .position(|((m, k), _)| *m == midi && k == key)
            && let Some(entry) = self.takes.remove(i)
        {
            let clip = entry.1.clone();
            self.takes.push_front(entry);
            return Ok(clip);
        }
        let note = self
            .notes
            .get(key)
            .with_context(|| format!("找不到 MIDI {midi} 的音符采样：{key}"))?;
        ensure!(
            (40..=TOP_NOTE).contains(&midi) && midi.abs_diff(note.n) <= 1,
            "采样 {key} 与 MIDI {midi} 不匹配"
        );
        let file = recording(&self.root, "keys", &note.name)?;
        let clip = calibration::take(&read(&file)?, note, midi, key)
            .with_context(|| format!("音符采样无效：{key}"))?;
        self.takes
            .push_front(((midi, key.to_owned()), clip.clone()));
        self.takes.truncate(TAKE_CACHE_SIZE);
        Ok(clip)
    }

    pub fn brush(&mut self, key: &str, mode: usize) -> Result<Clip> {
        ensure!(mode <= 2, "扫弦方式无效：{mode}");
        let id = (key.to_owned(), mode);
        if let Some(clip) = self.brushes.get(&id) {
            return Ok(clip.clone());
        }
        let stroke = self
            .strokes
            .get(key)
            .with_context(|| format!("找不到扫弦采样：{key}"))?;
        let file = recording(&self.root, "strokes", key)?;
        let clip = calibration::brush(&read(&file)?, stroke, mode)
            .with_context(|| format!("扫弦采样无效：{key}"))?;
        self.brushes.insert(id, clip.clone());
        Ok(clip)
    }

    pub fn cutoff(&mut self, k: u8) -> Result<Audio> {
        if let Some(audio) = self.cutoffs.get(&k) {
            return Ok(audio.clone());
        }
        let file = recording(&self.root, "keys", &format!("A_Rel_{k:02}"))?;
        let audio =
            calibration::cutoff(read(&file)?).with_context(|| format!("松弦采样无效：{k}"))?;
        self.cutoffs.insert(k, audio.clone());
        Ok(audio)
    }

    pub fn room(&mut self) -> Result<Vec<Frame>> {
        if let Some(room) = &self.room {
            return Ok(room.clone());
        }
        let room =
            calibration::room(&read(&room_file(&self.root)?)?).context("房间响应采样无效")?;
        self.room = Some(room.clone());
        Ok(room)
    }
}

#[cfg(test)]
#[path = "bank/tests.rs"]
mod tests;
