use std::{
    env,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use clap::Parser;

use crate::edit;

#[derive(Debug, Parser)]
#[command(
    name = "guitar",
    version,
    about = "木吉他工坊 · 本机离线生成木吉他演奏、编配和吉他谱，可同时传入 LRC。"
)]
pub struct Options {
    #[arg(value_name = "音频、编配.json 或配套.lrc")]
    pub files: Vec<PathBuf>,
    /// 检查解码、GPU、分轨和音色库配置
    #[arg(long)]
    pub check: bool,
    /// 试听原录音中的 15 至 30 秒
    #[arg(long, value_name = "秒", value_parser = clap::value_parser!(u32).range(15..=30))]
    pub preview: Option<u32>,
    /// 试听起点
    #[arg(long, value_name = "秒", default_value_t = 0.0)]
    pub start: f64,
    /// 编配调速，20 至 320 BPM
    #[arg(long)]
    pub tempo: Option<f64>,
    /// 校正第几拍的和弦，如 1-4=G
    #[arg(long)]
    pub chord: Vec<String>,
    /// 校正第几个旋律音的 MIDI 音高，如 2=66
    #[arg(long)]
    pub note: Vec<String>,
    #[arg(long, hide = true)]
    pub only_index: Option<usize>,
    /// 成品根目录，默认 exports/，同名自动编号
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// auto 保持当前调，或 G、E、D、F#、Bb 等
    #[arg(long, default_value = "auto", value_parser = edit::parse_key)]
    pub key: String,
    /// 同时导出吉他谱 PDF
    #[arg(long, conflicts_with = "tab_only")]
    pub tab: bool,
    /// 只导出吉他谱 PDF 与编配 JSON
    #[arg(long, conflicts_with = "flac")]
    pub tab_only: bool,
    /// 谱式：弹唱谱、旋律谱或双吉他谱
    #[arg(long, default_value = "song", value_parser = ["song", "lead", "duo"])]
    pub score: String,
    /// 不读取 LRC，移除新编配和谱面的歌词
    #[arg(long)]
    pub no_lyrics: bool,
    /// 快速试编，跳过六轨分离
    #[arg(long)]
    pub quick: bool,
    /// 分轨设备，默认自动选择；可指定 CPU 或 Apple GPU
    #[arg(long, value_parser = ["auto", "mps", "cpu"])]
    pub device: Option<String>,
    /// 自动混合、纯指弹或加强扫弦
    #[arg(long, default_value = "auto", value_parser = ["auto", "pick", "strum"])]
    pub style: String,
    /// 将同一份演奏另存为 24 位 FLAC
    #[arg(long)]
    pub flac: bool,
    /// 提示原录音的速度，45 至 200 BPM
    #[arg(long)]
    pub bpm: Option<f64>,
    /// 手指声倍率，0 至 2
    #[arg(long, default_value_t = 1.0)]
    pub hands: f64,
    /// 演奏随机种子
    #[arg(long, default_value_t = 7712, allow_negative_numbers = true)]
    pub seed: i64,
    #[arg(long, hide = true)]
    pub gui: bool,
    #[arg(long, hide = true)]
    pub debug: bool,
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn root() -> PathBuf {
    if let Some(dir) = env::var_os("GUITAR_ROOT") {
        return PathBuf::from(dir);
    }
    if let Ok(bin) = env::current_exe()
        && let Some(dir) = bin.ancestors().nth(3)
        && dir.join("Cargo.toml").is_file()
    {
        return dir.to_owned();
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

impl Options {
    pub fn device(&self) -> &str {
        self.device
            .as_deref()
            .unwrap_or_else(|| match env::var("GUITAR_USE_MPS").as_deref() {
                Ok("0") => "cpu",
                Ok("1") => "mps",
                _ => "auto",
            })
    }

    pub fn score_enabled(&self) -> bool {
        self.tab || self.tab_only
    }

    pub fn has_edits(&self) -> bool {
        !self.chord.is_empty() || !self.note.is_empty() || self.tempo.is_some()
    }

    pub fn validate(&self, sources: &[PathBuf]) -> Result<()> {
        ensure!(!sources.is_empty(), "请将歌词与音频或编配.json 一起传入。");
        ensure!(
            self.only_index
                .is_none_or(|i| (1..=sources.len()).contains(&i)),
            "重试序号超出本批次范围。"
        );
        ensure!(
            (0.0..900.0).contains(&self.start) && (self.start == 0.0 || self.preview.is_some()),
            "请搭配 --preview 设置试听起点，范围为 0 至 900 秒以内。"
        );
        ensure!(
            self.tempo.is_none_or(|v| (20.0..=320.0).contains(&v)),
            "编配速度需要在 20 至 320 BPM 之间。"
        );
        ensure!(
            !self.has_edits() || sources.len() == 1 && extension(&sources[0]) == "json",
            "校正时请只选择一份编配 JSON。"
        );
        ensure!(
            self.bpm.is_none_or(|v| (45.0..=200.0).contains(&v)),
            "速度需要在 45 至 200 BPM 之间。"
        );
        ensure!(
            (0.0..=2.0).contains(&self.hands),
            "手指声倍率需要在 0 至 2 之间。"
        );
        Ok(())
    }
}
