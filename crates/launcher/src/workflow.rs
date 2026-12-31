//! The launcher owns file selection and job state. Only the CLI reads audio,
//! pairs lyrics, edits chart data or writes to the destination.
use serde::Deserialize;
use std::ffi::OsString;
use std::io::BufRead;
use std::path::{Path, PathBuf};

pub const EXTENSIONS: &[&str] = &[
    "mp3", "wav", "aif", "aiff", "flac", "m4a", "aac", "ogg", "opus", "json", "lrc",
];
pub const KEYS: &[&str] = &[
    "auto", "G", "E", "D", "C", "A", "F", "B", "Bb", "Eb", "Ab", "Db", "F#",
];

pub fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Capabilities {
    pub ffmpeg: bool,
    pub ffprobe: bool,
    pub samples: bool,
    pub stems: bool,
    #[serde(default)]
    pub mps: bool,
}

impl Capabilities {
    pub fn audio(self) -> bool {
        self.ffmpeg && self.samples && self.ffprobe
    }

    pub fn summary(self) -> String {
        let gpu = if self.mps {
            "MPS 可用"
        } else {
            "MPS 不可用"
        };
        if !self.ffmpeg {
            return format!("未找到 FFmpeg，可用已有编配导出吉他谱 · {gpu}");
        }
        let audio = if !self.samples {
            "缺少音色库，仅出谱"
        } else if !self.ffprobe {
            "缺少 ffprobe，仅出谱"
        } else {
            "音频导出可用"
        };
        let stems = if self.stems {
            "可分轨"
        } else {
            "无分轨模型，快速试编"
        };
        format!("本地处理，音频不上传。  {audio} · {stems} · {gpu}")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub sources: Vec<PathBuf>,
    pub lyrics: Vec<PathBuf>,
    pub edits: Vec<String>,
}

impl Inputs {
    pub fn split(paths: Vec<PathBuf>) -> Self {
        let (lyrics, sources) = paths.into_iter().partition(|p| has_extension(p, "lrc"));
        Self {
            lyrics,
            sources,
            edits: vec![],
        }
    }

    pub fn attach_pending(&mut self, pending: Option<PathBuf>) {
        if self.lyrics.is_empty() && self.edits.is_empty() {
            self.lyrics.extend(pending);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Export {
    Both,
    Score,
    Audio,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub style: &'static str,
    pub hands: &'static str,
    pub key: &'static str,
    pub cpu: bool,
    pub bpm: String,
    pub preview: Option<u8>,
    pub start: String,
    pub lyrics: bool,
    pub export: Export,
    pub score: &'static str,
    pub flac: bool,
    pub quick: bool,
}

impl Settings {
    pub fn arguments(
        &self,
        inputs: &Inputs,
        folder: &Path,
        retry: Option<usize>,
    ) -> Result<Vec<OsString>, &'static str> {
        let active = match retry {
            Some(i) => inputs
                .sources
                .get(i..=i)
                .ok_or("重试序号超出本批次范围。")?,
            None => &inputs.sources[..],
        };
        if active.is_empty() {
            return Err("请选择音频或编配文件。");
        }
        let mut args = vec![
            "--gui",
            "--style",
            self.style,
            "--hands",
            self.hands,
            "--key",
            self.key,
            "--device",
            if self.cpu { "cpu" } else { "auto" },
        ];
        if self.preview.is_some() && active.iter().any(|p| has_extension(p, "json")) {
            return Err("片段试听需要原录音。重弹已有编配时请选择「整首」。");
        }
        let bpm = self.bpm.trim();
        if !bpm.is_empty() && active.iter().any(|p| !has_extension(p, "json")) {
            if !bpm.parse().is_ok_and(|n: f64| (45.0..=200.0).contains(&n)) {
                return Err("原录音速度请留空或填写 45 至 200 之间的 BPM。");
            }
            args.extend(["--bpm", bpm]);
        }
        if let Some(seconds) = self.preview {
            let start = match self.start.trim() {
                "" => "0",
                value => value,
            };
            if !start.parse().is_ok_and(|n: f64| (0.0..900.0).contains(&n)) {
                return Err("起点需要在 0 至 900 秒以内。");
            }
            args.extend([
                "--preview",
                if seconds == 15 { "15" } else { "30" },
                "--start",
                start,
            ]);
        }
        let number;
        if let Some(i) = retry {
            number = (i + 1).to_string();
            args.extend(["--only-index", &number]);
        }
        args.extend(inputs.edits.iter().map(String::as_str));
        if !self.lyrics {
            args.push("--no-lyrics");
        }
        match self.export {
            Export::Both => args.extend(["--score", self.score, "--tab"]),
            Export::Score => args.extend(["--score", self.score, "--tab-only"]),
            Export::Audio => {}
        }
        if self.flac && self.export != Export::Score {
            args.push("--flac");
        }
        if self.quick {
            args.push("--quick");
        }
        args.push("-o");
        // Keep the *entire* batch on retry: duplicate names affect LRC matching.
        let mut args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
        args.extend([folder.into(), "--".into()]);
        args.extend(
            inputs
                .sources
                .iter()
                .chain(&inputs.lyrics)
                .map(OsString::from),
        );
        Ok(args)
    }
}

#[derive(Debug, Deserialize)]
pub struct Progress {
    pub current: usize,
    pub percent: u8,
    pub text: String,
    #[serde(default)]
    pub error: bool,
    pub folder: Option<PathBuf>,
    #[serde(default)]
    pub song: String,
    #[serde(default)]
    pub tab: bool,
    pub audio: Option<bool>,
}

pub fn read_progress(reader: impl BufRead, mut emit: impl FnMut(Progress)) {
    for line in reader.split(b'\n').map_while(Result::ok) {
        if let Ok(progress) = serde_json::from_slice(&line) {
            emit(progress);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Waiting,
    Active,
    Done,
    Failed,
    Stopped,
}

impl State {
    pub fn retryable(self) -> bool {
        matches!(self, Self::Failed | Self::Stopped)
    }
}

#[derive(Debug)]
pub struct Job {
    pub state: State,
    pub percent: u8,
    pub message: String,
    pub folder: Option<PathBuf>,
}

impl Default for Job {
    fn default() -> Self {
        Self {
            state: State::Waiting,
            percent: 0,
            message: "等待转换".into(),
            folder: None,
        }
    }
}

#[derive(Debug)]
pub struct Output {
    pub folder: PathBuf,
    pub song: String,
    pub summary: String,
    pub pdf: bool,
    pub audio: bool,
    preview: bool,
}

#[derive(Debug, Default)]
pub struct Batch {
    pub inputs: Inputs,
    pub jobs: Vec<Job>,
    pub latest: Option<Output>,
    pub stopped: bool,
    preview: bool,
    retry: Option<usize>,
}

pub struct Report {
    pub title: String,
    pub detail: String,
    pub error: Option<String>,
}

impl Batch {
    pub fn new(inputs: Inputs, preview: bool) -> Self {
        let jobs = inputs.sources.iter().map(|_| Job::default()).collect();
        Self {
            inputs,
            jobs,
            preview,
            ..Self::default()
        }
    }

    pub fn begin_retry(&mut self, index: usize, preview: bool) {
        self.jobs[index] = Job::default();
        self.retry = Some(index);
        self.stopped = false;
        self.preview = preview;
    }

    pub fn can_export_full(&self) -> bool {
        self.latest.as_ref().is_some_and(|output| output.preview)
            && self
                .inputs
                .sources
                .iter()
                .all(|p| !has_extension(p, "json"))
    }

    pub fn reveal<'a>(&'a self, destination: &'a Path) -> &'a Path {
        if self.jobs.len() == 1
            && let Some(out) = &self.latest
        {
            return &out.folder;
        }
        destination
    }

    pub fn progress(&self, index: usize) -> f64 {
        let current = f64::from(self.jobs[index].percent);
        if self.retry.is_some() {
            current
        } else {
            (index as f64 * 100.0 + current) / self.jobs.len() as f64
        }
    }

    fn selected(&self, index: usize) -> bool {
        self.retry.is_none_or(|i| i == index)
    }

    pub fn update(&mut self, event: Progress) -> Option<usize> {
        let index = event.current.checked_sub(1)?;
        // An already-published song can still arrive while SIGTERM is in flight.
        if !self.selected(index) || (self.stopped && event.folder.is_none()) {
            return None;
        }
        let job = self.jobs.get_mut(index)?;
        if !matches!(job.state, State::Active | State::Waiting) {
            return None;
        }
        job.percent = event.percent.min(100);
        job.message = event.text;
        job.state = if event.error {
            State::Failed
        } else if let Some(folder) = event.folder {
            job.folder = Some(folder.clone());
            self.latest = Some(Output {
                folder,
                song: event.song,
                summary: job.message.clone(),
                pdf: event.tab,
                audio: event.audio.unwrap_or(true),
                preview: self.preview,
            });
            State::Done
        } else {
            State::Active
        };
        Some(index)
    }

    pub fn finish(&mut self, ok: bool) -> Report {
        let mut errors = Vec::new();
        let mut done = 0;
        let total = self.jobs.len();
        for i in 0..total {
            if self.jobs[i].state == State::Done {
                done += 1;
            } else if self.selected(i) {
                let job = &mut self.jobs[i];
                if job.state == State::Failed {
                    errors.push(job.message.clone());
                } else if self.stopped {
                    job.state = State::Stopped;
                    job.message = "已停止，可单独重试".into();
                } else {
                    job.state = State::Failed;
                    job.message = "转换未完成，请检查本地环境。".into();
                    errors.push(job.message.clone());
                }
            }
        }
        if self.stopped {
            Report {
                title: "转换已停止".into(),
                detail: "已完成的文件会保留。".into(),
                error: None,
            }
        } else if !ok || !errors.is_empty() {
            let message = if errors.is_empty() {
                "引擎未能运行。请检查本机项目目录及运行环境。".into()
            } else {
                errors.truncate(5);
                errors.join("\n")
            };
            Report {
                title: format!("完成 {done} / {total} 首"),
                detail: "部分文件未能转换，可在任务列表中重试。".into(),
                error: Some(message),
            }
        } else if done == 1
            && total == 1
            && let Some(output) = &self.latest
        {
            Report {
                title: format!("完成 · {}", output.song),
                detail: output.summary.clone(),
                error: None,
            }
        } else {
            let title = if done == total {
                format!("已完成 {done} 首")
            } else {
                format!("已完成 {done} / {total} 首")
            };
            Report {
                title,
                detail: "可在任务列表中查看每首成品。".into(),
                error: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    fn settings() -> Settings {
        Settings {
            style: "auto",
            hands: "1.0",
            key: "auto",
            cpu: false,
            bpm: String::new(),
            preview: None,
            start: String::new(),
            lyrics: true,
            export: Export::Both,
            score: "song",
            flac: false,
            quick: false,
        }
    }

    fn inputs() -> Inputs {
        Inputs::split(vec![
            "/甲/练习.wav".into(),
            "/甲/练习.LRC".into(),
            "/乙/练习.wav".into(),
        ])
    }

    #[test]
    #[ignore = "requires ./build.command --cli-only in the project root"]
    fn installed_cli_accepts_the_launchers_arguments_and_returns_a_score() {
        use std::fs;

        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("节拍 练习.json");
        let beats: Vec<_> = (0..8)
            .map(|i| {
                serde_json::json!({
                    "t": f64::from(i) / 2., "chord": "E", "level": -12,
                    "intensity": 0.72, "group": i % 2 == 0
                })
            })
            .collect();
        let chart = serde_json::json!({
            "version":1, "title":"练习", "bpm":120, "duration":4,
            "major_scale":"E", "beats":beats, "melody":[]
        });
        fs::write(&source, chart.to_string()).unwrap();
        let lrc = source.with_extension("lrc");
        fs::write(&lrc, "[00:00.00]一二三四").unwrap();
        let mut inputs = Inputs::split(vec![source, lrc]);
        inputs.edits = vec!["--chord".into(), "1-2=G7".into()];
        let mut opts = settings();
        opts.export = Export::Score;
        let args = opts.arguments(&inputs, temp.path(), None).unwrap();
        let result = crate::engine(root).args(args).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        let mut batch = Batch::new(inputs, false);
        read_progress(result.stdout.as_slice(), |record| {
            batch.update(record).unwrap();
        });
        assert!(batch.finish(true).error.is_none());
        let out = batch.latest.unwrap();
        assert!(out.pdf && !out.audio);
        assert!(out.folder.starts_with(temp.path().canonicalize().unwrap()));
        let pdf = fs::read(out.folder.join(format!("{}-吉他谱.pdf", out.song))).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let actual: serde_json::Value =
            serde_json::from_slice(&fs::read(out.folder.join("编配.json")).unwrap()).unwrap();
        assert_eq!(actual["beats"][1]["chord"], "G7");
        assert_eq!(actual["lyrics"][0]["text"], "一二三四");
    }

    #[test]
    fn preflight_checks_audio_and_gpu_independently() {
        let mut caps: Capabilities = serde_json::from_str(
            r#"{"samples":true,"ffmpeg":true,"ffprobe":false,"stems":true,"mps":true}"#,
        )
        .unwrap();
        assert!(!caps.audio());
        assert!(caps.summary().contains("MPS 可用"));
        caps.ffprobe = true;
        assert!(caps.audio());
        caps.samples = false;
        assert!(!caps.audio());
        caps.ffmpeg = false;
        assert!(caps.summary().contains("已有编配"));
    }

    #[test]
    fn preview_retry_preserves_the_original_pairing_context() {
        let mut options = settings();
        options.preview = Some(15);
        options.start = "75.5".into();
        options.bpm = "120".into();
        options.export = Export::Score;
        options.flac = true;
        options.score = "lead";
        options.key = "Bb";
        let mut files = inputs();
        files.attach_pending(Some("另选.lrc".into()));
        let folder = Path::new("/新 目录");
        let args = options.arguments(&files, folder, Some(1)).unwrap();
        assert_eq!(
            args,
            [
                "--gui",
                "--style",
                "auto",
                "--hands",
                "1.0",
                "--key",
                "Bb",
                "--device",
                "auto",
                "--bpm",
                "120",
                "--preview",
                "15",
                "--start",
                "75.5",
                "--only-index",
                "2",
                "--score",
                "lead",
                "--tab-only",
                "-o",
                "/新 目录",
                "--",
                "/甲/练习.wav",
                "/乙/练习.wav",
                "/甲/练习.LRC",
            ]
        );
        options.preview = None;
        let full = options.arguments(&files, folder, None).unwrap();
        for flag in ["--start", "--preview", "--only-index"] {
            assert!(!full.iter().any(|arg| arg == flag));
        }
        assert!(full.ends_with(&args[args.len() - 4..]));
    }

    #[test]
    fn pending_lyrics_and_audio_only_override() {
        let mut files = Inputs::split(vec!["--source.wav".into()]);
        files.attach_pending(Some("文字.lrc".into()));
        let mut options = settings();
        options.export = Export::Audio;
        options.cpu = true;
        options.flac = true;
        options.quick = true;
        options.lyrics = false;
        let args = options.arguments(&files, Path::new("out"), None).unwrap();
        assert_eq!(
            args,
            [
                "--gui",
                "--style",
                "auto",
                "--hands",
                "1.0",
                "--key",
                "auto",
                "--device",
                "cpu",
                "--no-lyrics",
                "--flac",
                "--quick",
                "-o",
                "out",
                "--",
                "--source.wav",
                "文字.lrc"
            ]
        );
    }

    #[test]
    fn chart_edits_skip_recording_bpm_and_require_whole_song() {
        let mut files = Inputs::split(vec!["编配.JSON".into()]);
        files.edits = ["--tempo", "96", "--note", "2=66"].map(String::from).into();
        let folder = Path::new("/目标");
        let mut options = settings();
        options.bpm = "invalid".into();
        let args = options.arguments(&files, folder, Some(0)).unwrap();
        assert_eq!(
            &args[9..],
            [
                "--only-index",
                "1",
                "--tempo",
                "96",
                "--note",
                "2=66",
                "--score",
                "song",
                "--tab",
                "-o",
                "/目标",
                "--",
                "编配.JSON"
            ]
        );
        options.preview = Some(30);
        assert!(options.arguments(&files, folder, None).is_err());
        assert!(options.arguments(&files, folder, Some(0)).is_err());
    }

    #[test]
    fn rejects_out_of_range_bpm_and_preview_start() {
        let mut options = settings();
        let folder = Path::new("/目标");
        for input in ["44.99", "201", "NaN", "inf"] {
            options.bpm = input.into();
            assert!(options.arguments(&inputs(), folder, None).is_err());
        }
        options.bpm = "45".into();
        options.preview = Some(30);
        for input in ["-1", "900", "NaN", "inf"] {
            options.start = input.into();
            assert!(options.arguments(&inputs(), folder, None).is_err());
        }
        options.start.clear();
        let args = options.arguments(&inputs(), folder, None).unwrap();
        assert!(
            args.windows(4)
                .any(|w| w == ["--preview", "30", "--start", "0"])
        );
    }

    #[test]
    fn fragmented_ndjson_handles_partial_failure_then_one_retry() {
        let mut batch = Batch::new(inputs(), true);
        let stream = r#"unrelated diagnostic
{"current":0,"percent":100,"text":"ignore"}
{"current":1,"percent":100,"text":"甲完成","folder":"/目标/甲","song":"甲","tab":true,"audio":false}
{"current":2,"percent":50,"text":"排版"}"#;
        read_progress(BufReader::with_capacity(2, stream.as_bytes()), |e| {
            batch.update(e);
        });
        assert_eq!(batch.progress(1), 75.0);
        batch.update(
            serde_json::from_str(r#"{"current":2,"percent":0,"text":"没有旋律","error":true}"#)
                .unwrap(),
        );
        assert_eq!(batch.finish(false).error.as_deref(), Some("没有旋律"));
        assert!(batch.can_export_full());
        let latest = batch.latest.as_ref().unwrap();
        assert!(latest.pdf && !latest.audio);
        assert_eq!(batch.reveal(Path::new("/目标")), Path::new("/目标"));
        assert!(batch.jobs[1].state.retryable());
        batch.begin_retry(1, true);
        let records = r#"{"current":1,"percent":0,"text":"ignore","error":true}
{"current":2,"percent":50,"text":"重新排版"}"#;
        read_progress(records.as_bytes(), |e| {
            batch.update(e);
        });
        assert_eq!(batch.progress(1), 50.0);
        batch.update(serde_json::from_str(r#"{"current":2,"percent":100,"text":"乙完成","folder":"/目标/乙","song":"乙","tab":true,"audio":true}"#).unwrap());
        assert_eq!(batch.finish(true).title, "已完成 2 首");
        assert_eq!(batch.jobs[0].folder.as_deref(), Some(Path::new("/目标/甲")));
        assert_eq!(batch.latest.unwrap().song, "乙");
    }

    #[test]
    fn stop_keeps_published_results_and_marks_unfinished_items_retryable() {
        let mut files = inputs();
        files.sources.push("丙.wav".into());
        let mut batch = Batch::new(files, false);
        batch.stopped = true;
        let stream = r#"{"current":1,"percent":100,"text":"完成","folder":"/目标/甲","audio":true}
{"current":2,"percent":20,"text":"late"}"#;
        read_progress(stream.as_bytes(), |e| {
            batch.update(e);
        });
        assert!(batch.finish(false).error.is_none());
        assert_eq!(batch.jobs[0].state, State::Done);
        assert_eq!(batch.jobs[1].state, State::Stopped);
        assert_eq!(batch.jobs[1].percent, 0);
        assert!(batch.jobs[2].state.retryable());
        batch.begin_retry(2, false);
        batch.update(
            serde_json::from_str(
                r#"{"current":3,"percent":100,"text":"完成","folder":"/目标/丙"}"#,
            )
            .unwrap(),
        );
        assert_eq!(batch.finish(true).title, "已完成 2 / 3 首");
        assert_eq!(batch.jobs[1].state, State::Stopped);
    }

    #[test]
    fn single_export_requires_a_folder_even_if_the_process_exits_successfully() {
        let mut batch = Batch::new(Inputs::split(vec!["甲.wav".into()]), false);
        batch.update(
            serde_json::from_str(r#"{"current":1,"percent":100,"text":"missing result"}"#).unwrap(),
        );
        assert!(batch.finish(true).error.is_some());
        assert_eq!(batch.jobs[0].state, State::Failed);
        batch.begin_retry(0, false);
        batch.update(
            serde_json::from_str(
                r#"{"current":1,"percent":100,"text":"完成","folder":"/目标/甲","song":"甲"}"#,
            )
            .unwrap(),
        );
        assert_eq!(batch.finish(true).title, "完成 · 甲");
        assert_eq!(batch.reveal(Path::new("/目标")), Path::new("/目标/甲"));
    }
}
