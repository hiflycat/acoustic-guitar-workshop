//! Read the library's uncompressed RIFF files, including the 20-byte PCM
//! `fmt ` chunk used by the fret recordings. All output is 48 kHz stereo.

use std::{f64::consts::PI, fs, path::Path};

use anyhow::{Context, Result, bail, ensure};

use super::{Frame, RATE};

pub fn read(path: &Path) -> Result<Vec<Frame>> {
    // The two handling-noise files are read directly from the library root,
    // without going through the indexed recordings' path resolver.
    let resolved;
    let path = if path.is_symlink() {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        resolved = super::local_file(
            &parent.canonicalize()?,
            path.file_name().context("缺少采样文件名")?,
        )?;
        &resolved
    } else {
        path
    };
    let meta = path
        .metadata()
        .with_context(|| format!("找不到采样：{}", path.display()))?;
    ensure!(
        meta.is_file() && meta.len() <= 256 << 20,
        "采样文件无效或过大：{}",
        path.display()
    );
    let bytes = fs::read(path).with_context(|| format!("无法读取采样：{}", path.display()))?;
    decode(&bytes).with_context(|| format!("WAV 采样无效：{}", path.display()))
}

fn word(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn dword(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn chunks(wav: &[u8]) -> Result<(&[u8], &[u8])> {
    ensure!(
        wav.len() >= 12 && &wav[..4] == b"RIFF" && &wav[8..12] == b"WAVE",
        "缺少 WAV 文件头"
    );
    let end = dword(&wav[4..]) as usize + 8;
    let mut rest = wav.get(12..end).context("RIFF 长度无效")?;
    let mut format = None;
    while rest.len() >= 8 {
        let size = dword(&rest[4..]) as usize;
        let body = rest.get(8..8 + size).context("WAV 数据不完整")?;
        match &rest[..4] {
            b"fmt " => format = Some(body),
            b"data" => return Ok((format.context("缺少 WAV 格式信息")?, body)),
            _ => {}
        }
        // RIFF chunks start on even byte boundaries.
        rest = rest.get(8 + size + size % 2..).context("WAV 数据块无效")?;
    }
    bail!("缺少 WAV 音频数据")
}

fn decode(wav: &[u8]) -> Result<Vec<Frame>> {
    let (fmt, data) = chunks(wav)?;
    ensure!(fmt.len() >= 16, "WAV 格式信息不完整");
    let mut tag = word(fmt);
    let channels = word(&fmt[2..]) as usize;
    let rate = dword(&fmt[4..]) as usize;
    let block = word(&fmt[12..]) as usize;
    let bits = word(&fmt[14..]) as usize;
    if tag == 0xfffe {
        // WAVEFORMATEXTENSIBLE: PCM or IEEE float GUID, potentially with
        // fewer significant bits left-aligned in each sample container.
        ensure!(
            fmt.len() >= 40
                && word(&fmt[16..]) >= 22
                && word(&fmt[18..]) as usize <= bits
                && fmt[26..40] == [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113],
            "不支持的 WAV 扩展格式"
        );
        tag = word(&fmt[24..]);
    }
    ensure!(
        (1..=2).contains(&channels) && (1..=384_000).contains(&rate),
        "WAV 声道数或采样率无效"
    );
    ensure!(
        matches!((tag, bits), (1, 8 | 16 | 24 | 32) | (3, 32 | 64)),
        "仅支持 PCM 或浮点 WAV"
    );
    let width = bits / 8;
    ensure!(
        block == channels * width
            && data.len().is_multiple_of(block)
            && dword(&fmt[8..]) as usize == rate * block,
        "WAV 帧长度无效"
    );
    let n = data.len() / block;
    // Include the full handling-noise recording while bounding memory even if
    // a corrupt header claims a very low sample rate or a huge frame count.
    ensure!(
        n > 0 && n <= 600 * RATE && n <= 600 * rate,
        "采样为空或过长"
    );
    let sample = |bytes: &[u8]| -> f32 {
        match (tag, bits) {
            (1, 8) => (f32::from(bytes[0]) - 128.0) / 128.0,
            (1, 16) => f32::from(word(bytes) as i16) / 32_768.0,
            (1, 24) => {
                i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) as f32 / 2_147_483_648.0
            }
            (1, 32) => (dword(bytes) as i32) as f32 / 2_147_483_648.0,
            (3, 32) => f32::from_bits(dword(bytes)),
            _ => f64::from_bits(u64::from(dword(bytes)) | (u64::from(dword(&bytes[4..])) << 32))
                as f32,
        }
    };
    let mut frames = Vec::with_capacity(n);
    for bytes in data.chunks_exact(block) {
        let left = sample(bytes);
        let right = if channels == 2 {
            sample(&bytes[width..])
        } else {
            left
        };
        ensure!(left.is_finite() && right.is_finite(), "WAV 包含非有限值");
        frames.push([left, right]);
    }
    if rate == RATE {
        Ok(frames)
    } else {
        resample(&frames, rate)
    }
}

// Modified Bessel I0 for the Kaiser window; the argument is in [0, 5].
fn i0(x: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..=18 {
        term *= (0.5 * x / f64::from(k)).powi(2);
        sum += term;
        if term < f64::EPSILON * sum {
            break;
        }
    }
    sum
}

/// Zero-phase polyphase FIR, matching resample_poly's default Kaiser (β=5)
/// and ten zero crossings on each side. Reorder the taps once per recording
/// so each output uses one contiguous dot product over both microphones.
fn resample(x: &[Frame], rate: usize) -> Result<Vec<Frame>> {
    let (mut a, mut b) = (RATE, rate);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let (up, down) = (RATE / a, rate / a);
    let scale = up.max(down);
    let half = 10 * scale;
    let taps = (2 * half + 1).div_ceil(up);
    let kernel: Vec<_> = (0..=half)
        .map(|i| {
            let d = PI * i as f64 / scale as f64;
            let sinc = if i == 0 { 1.0 } else { d.sin() / d };
            sinc * i0(5.0 * (1.0 - (i as f64 / half as f64).powi(2)).sqrt())
        })
        .collect();
    let sum = kernel[0] + 2.0 * kernel[1..].iter().sum::<f64>();
    let mut phases = vec![0.0_f32; taps * up];
    for i in 0..=2 * half {
        let index = (i % up + 1) * taps - 1 - i / up;
        phases[index] = (kernel[i.abs_diff(half)] / sum) as f32 * up as f32;
    }
    let count = (x.len() * up).div_ceil(down);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let center = i * down + half;
        let end = center / up + 1;
        let first = end.saturating_sub(taps);
        let phase = (center % up) * taps + taps.saturating_sub(end);
        let mut y = [0.0; 2];
        for (frame, &w) in x[first..end.min(x.len())].iter().zip(&phases[phase..]) {
            y[0] += frame[0] * w;
            y[1] += frame[1] * w;
        }
        ensure!(y[0].is_finite() && y[1].is_finite(), "WAV 重采样电平溢出");
        out.push(y);
    }
    Ok(out)
}
