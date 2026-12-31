//! Local files only. The decoder and the two encoders exchange interleaved
//! stereo float samples with us. No intermediate audio files are necessary.
use std::{
    env, fs,
    io::{Read, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use crate::cli::extension;

const INPUT_RATE: usize = 44_100;
const OUTPUT_RATE: usize = 48_000;
const CREDIT: &str = include_str!("../assets/credits.txt");

pub fn binary(name: &str) -> Result<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .chain(["/opt/homebrew/bin".into(), "/usr/local/bin".into()])
        .map(|dir| dir.join(name))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
        .with_context(|| format!("没有找到 {name}，请检查本机 FFmpeg。"))
}

pub fn decode(
    file: &Path,
    start: f64,
    preview: Option<u32>,
    cancel: &AtomicBool,
) -> Result<Vec<[f32; 2]>> {
    ensure!(file.is_file(), "找不到本地音频，请先将文件保存到这台 Mac。");
    ensure!(
        matches!(
            extension(file).as_str(),
            "mp3" | "wav" | "m4a" | "flac" | "aac" | "aif" | "aiff" | "ogg" | "opus"
        ),
        "请选择 MP3、WAV、M4A、FLAC 等普通音频文件。"
    );
    let mut cmd = Command::new(binary("ffmpeg")?);
    cmd.args([
        "-v",
        "error",
        "-nostdin",
        "-protocol_whitelist",
        "file,pipe",
    ]);
    if start > 0.0 {
        cmd.arg("-ss").arg(start.to_string());
    }
    let limit = preview.unwrap_or(901);
    let mut child = cmd
        .arg("-i")
        .arg(file.canonicalize()?)
        .args([
            "-map",
            "0:a:0",
            "-t",
            &limit.to_string(),
            "-ac",
            "2",
            "-ar",
            "44100",
            "-f",
            "f32le",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child.stdout.take().unwrap();
    let mut audio = Vec::<[f32; 2]>::new();
    let result = (|| -> Result<()> {
        let mut bytes = 0;
        let max_bytes = limit as usize * INPUT_RATE * 8;
        while bytes < max_bytes {
            ensure!(!cancel.load(Ordering::Relaxed), "已停止");
            if bytes == audio.len() * 8 {
                audio.resize((audio.len() + 32768).min(max_bytes / 8), [0.0; 2]);
            }
            let block = &mut bytemuck::cast_slice_mut(&mut audio)[bytes..];
            let n = pipe.read(block)?;
            if n == 0 {
                break;
            }
            bytes += n;
        }
        ensure!(bytes % 8 == 0, "解码的音频不完整。");
        audio.truncate(bytes / 8);
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    drop(pipe);
    let status = child.wait()?;
    result?;
    ensure!(
        status.success(),
        "无法解码音频。请检查文件是否损坏、加密或没有音轨。"
    );
    if preview.is_some() && audio.len() < INPUT_RATE * 3 {
        bail!("选定位置剩余音频不足 3 秒，请提前试听起点。");
    }
    ensure!(
        (3 * INPUT_RATE..=900 * INPUT_RATE).contains(&audio.len()),
        "请选择 3 秒至 15 分钟的音频。"
    );
    let samples = audio.as_flattened();
    let mean = samples.iter().map(|&v| v as f64).sum::<f64>() / samples.len() as f64;
    let power = samples
        .iter()
        .map(|&v| (v as f64 - mean).powi(2))
        .sum::<f64>()
        / samples.len() as f64;
    ensure!(
        power.is_finite() && power >= 1.0e-10,
        "没有检测到有效声音，请检查源文件。"
    );
    Ok(audio)
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    channels: u8,
    sample_rate: String,
    duration: String,
    codec_name: String,
    bits_per_raw_sample: Option<String>,
}

fn verify(file: &Path, frames: usize, lossless: bool) -> Result<()> {
    let output = Command::new(binary("ffprobe")?)
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=channels,sample_rate,duration,codec_name,bits_per_raw_sample",
            "-of",
            "json",
        ])
        .arg(file)
        .output()?;
    let probe: Probe = serde_json::from_slice(&output.stdout).context("无法检查导出音轨。")?;
    let s = probe.streams.first().context("导出文件没有音轨。")?;
    ensure!(
        output.status.success()
            && s.channels == 2
            && s.sample_rate == "48000"
            && (s.duration.parse::<f64>()? - frames as f64 / OUTPUT_RATE as f64).abs() <= 0.095
            && if lossless {
                s.codec_name == "flac" && s.bits_per_raw_sample.as_deref() == Some("24")
            } else {
                s.codec_name == "mp3"
            },
        "导出的音轨时长或格式异常，没有发布成品。"
    );
    Ok(())
}

pub fn encode(
    mix: &[[f32; 2]],
    stage: &Path,
    song: &str,
    flac: bool,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut cmd = Command::new(binary("ffmpeg")?);
    cmd.args([
        "-nostdin", "-v", "error", "-f", "f32le", "-ar", "48000", "-ac", "2", "-i", "pipe:0",
    ]);
    let mp3 = stage.join(format!("{song}-木吉他演奏.mp3"));
    let lossless = stage.join(format!("{song}-木吉他演奏.flac"));
    for path in std::iter::once(&mp3).chain(flac.then_some(&lossless)) {
        cmd.args([
            "-map",
            "0:a:0",
            "-map_metadata",
            "-1",
            "-metadata",
            &format!("title={song}（木吉他演奏）"),
            "-metadata",
            "genre=Acoustic",
            "-metadata",
            &format!("comment={}", CREDIT.trim()),
        ]);
        if path == &lossless {
            cmd.args([
                "-c:a",
                "flac",
                "-compression_level",
                "6",
                "-sample_fmt",
                "s32",
                "-bits_per_raw_sample",
                "24",
            ]);
        } else {
            cmd.args(["-c:a", "libmp3lame", "-b:a", "320k", "-id3v2_version", "3"]);
        }
        cmd.arg(path);
    }
    let mut errors = tempfile::tempfile()?;
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(errors.try_clone()?)
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    let result = mix.chunks(32768).try_for_each(|block| -> Result<()> {
        ensure!(!cancel.load(Ordering::Relaxed), "已停止");
        input.write_all(bytemuck::cast_slice(block))?;
        Ok(())
    });
    drop(input);
    if result.is_err() {
        let _ = child.kill();
    }
    if !child.wait()?.success() {
        errors.rewind()?;
        let mut message = Vec::new();
        errors.take(1024).read_to_end(&mut message)?;
        bail!("编码失败：{}", String::from_utf8_lossy(&message).trim());
    }
    result?;
    verify(&mp3, mix.len(), false)?;
    if flac {
        verify(&lossless, mix.len(), true)?;
    }
    Ok(())
}
