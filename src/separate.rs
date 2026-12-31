//! The CLI never links libtorch. Only a capabilities check or full analysis
//! starts the sibling worker; a batch shares its process and loaded model.

use std::{
    io::{ErrorKind, Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};

use crate::analysis::{Stems, harmony::downsample};

#[path = "../crates/stems/src/protocol.rs"]
mod protocol;
use protocol::{RATE, READY, SEGMENT, SOURCES};

const MODEL: &str = "5c90dfd2.safetensors";
const WINDOW: usize = 75 * RATE;
const CONTEXT: usize = 3 * RATE;
const STRIDE: usize = SEGMENT * 3 / 4;

fn executable() -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("guitar-stems"))
}

#[derive(Clone, Copy, PartialEq)]
enum Device {
    Cpu,
    Mps,
}

fn probe() -> Option<Device> {
    static DETECTED: OnceLock<Option<Device>> = OnceLock::new();
    *DETECTED.get_or_init(|| {
        let probe = Command::new(executable().ok()?)
            .arg("--probe")
            .output()
            .ok()?;
        if !probe.status.success() {
            return None;
        }
        match probe.stdout.trim_ascii() {
            b"cpu" => Some(Device::Cpu),
            b"mps" => Some(Device::Mps),
            _ => None,
        }
    })
}

pub fn available(library: &Path) -> bool {
    library.join(MODEL).is_file() && probe().is_some()
}

pub fn mps_available() -> bool {
    probe() == Some(Device::Mps)
}

struct Worker {
    child: Child,
    replies: UnixStream,
    model: PathBuf,
    device: Device,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(model: &Path, device: Device, tick: &mut dyn FnMut() -> Result<()>) -> Result<Self> {
        let flag = if device == Device::Mps {
            "--mps"
        } else {
            "--cpu"
        };
        // A private socket pair lets us time out reads, including during model
        // loading. No network listener, temporary files, or polling thread.
        let (replies, sender) = UnixStream::pair()?;
        replies.set_read_timeout(Some(Duration::from_secs(1)))?;
        let child = Command::new(executable()?)
            .arg(flag)
            .arg(model)
            .env("PYTORCH_ENABLE_MPS_FALLBACK", "1")
            .stdin(Stdio::piped())
            .stdout(OwnedFd::from(sender))
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动本机分轨程序，请检查 guitar-stems 或使用 --quick。")?;
        let mut worker = Self {
            child,
            replies,
            model: model.to_owned(),
            device,
        };
        let mut header = [0; READY.len()];
        worker.receive(
            &mut header,
            tick,
            "无法载入六轨模型，请检查本机分轨模型与 libtorch 或使用 --quick。",
        )?;
        ensure!(
            &header == READY,
            "分轨程序版本不匹配，请重新构建 guitar-stems。"
        );
        Ok(worker)
    }

    fn receive(
        &mut self,
        mut buf: &mut [u8],
        tick: &mut dyn FnMut() -> Result<()>,
        error: &'static str,
    ) -> Result<()> {
        let start = Instant::now();
        while !buf.is_empty() {
            match self.replies.read(buf) {
                Ok(0) => anyhow::bail!(error),
                Ok(n) => buf = &mut buf[n..],
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                    ) =>
                {
                    tick()?;
                    ensure!(
                        start.elapsed() < Duration::from_secs(120),
                        "分轨程序长时间未响应。"
                    );
                }
                Err(e) => return Err(e).context(error),
            }
        }
        Ok(())
    }

    fn infer(
        slot: &mut Option<Self>,
        model: &Path,
        device: Device,
        input: &[f32],
        output: &mut [f32],
        mut tick: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        let worker = match slot {
            Some(w) => w,
            None => slot.insert(Self::start(model, device, &mut tick)?),
        };
        let error = "分轨程序意外退出，请检查可用内存或使用 --quick。";
        worker
            .child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(bytemuck::cast_slice(input))
            .context(error)?;
        worker.receive(bytemuck::cast_slice_mut(output), &mut tick, error)?;
        ensure!(output.iter().all(|v| v.is_finite()), "分轨结果无效。");
        Ok(())
    }
}

#[derive(Default)]
pub struct Separator {
    worker: Option<Worker>,
    mps_failed: bool,
}

impl Separator {
    pub fn separate(
        &mut self,
        library: &Path,
        audio: &[[f32; 2]],
        device: &str,
        emit: &mut dyn FnMut(u8, &str) -> Result<()>,
    ) -> Result<Stems> {
        let model = library.join(MODEL);
        ensure!(
            model.is_file(),
            "本机没有分轨模型，请勾选「快速试编」或使用 --quick。"
        );
        ensure!(!audio.is_empty(), "没有可分离的音频。");
        let mut device = if device != "cpu" && !self.mps_failed && mps_available() {
            Device::Mps
        } else {
            Device::Cpu
        };
        // Return the worker to the cache only after the whole song succeeds.
        // Any callback error, including cancellation, drops and reaps it.
        let mut worker = self
            .worker
            .take()
            .filter(|w| w.model == model && w.device == device);
        if let Some(w) = &mut worker
            && w.child.try_wait()?.is_some()
        {
            worker = None;
        }
        let mut progress = 8;
        emit(
            progress,
            if device == Device::Mps {
                "分离人声与乐器  ·  Apple GPU"
            } else {
                "分离人声与乐器  ·  CPU 稳定模式"
            },
        )?;
        let result = split(audio, |input, output, done| {
            loop {
                let mut cancelled = false;
                let attempt = Worker::infer(&mut worker, &model, device, input, output, || {
                    emit(progress, "分离人声与乐器").inspect_err(|_| cancelled = true)
                });
                match attempt {
                    Ok(()) => break,
                    Err(_) if device == Device::Mps && !cancelled => {
                        // A failed GPU operation can terminate libtorch itself.
                        // Restart on CPU and retry the same uncommitted segment.
                        worker = None;
                        self.mps_failed = true;
                        device = Device::Cpu;
                        emit(progress, "已切换到 CPU 分轨，请稍候")?;
                    }
                    Err(err) => return Err(err),
                }
            }
            progress = 8 + (31 * done / audio.len()) as u8;
            let percent = (100 * done + audio.len() / 2) / audio.len();
            emit(progress, &format!("分离人声与乐器  ·  {percent}%"))
        })?;
        self.worker = worker;
        Ok(result)
    }
}

struct Gain {
    mean: f32,
    std: f32,
    left_only: bool,
}

impl Gain {
    /// Use one gain reference for the entire song, including context frames.
    fn measure(audio: &[[f32; 2]]) -> Self {
        let n = audio.len() as f64;
        let mean = audio.as_flattened().iter().map(|&v| v as f64).sum::<f64>() / (2.0 * n);
        let (mut mono, mut stereo) = (0.0, 0.0);
        for &[l, r] in audio {
            let (l, r) = (l as f64 - mean, r as f64 - mean);
            mono += ((l + r) * 0.5).powi(2);
            stereo += (l * l + r * r) * 0.5;
        }
        let left_only = mono < 0.08f64.powi(2) * stereo;
        if left_only {
            let left_mean = audio.iter().map(|x| x[0] as f64).sum::<f64>() / n;
            mono = audio
                .iter()
                .map(|x| (x[0] as f64 - left_mean).powi(2))
                .sum();
        }
        Self {
            mean: mean as f32,
            std: (mono / n).sqrt() as f32,
            left_only,
        }
    }

    /// Center the final short chunk, retaining real context wherever available.
    /// Return the offset of the requested chunk inside the fixed-length input.
    fn prepare(&self, window: &[[f32; 2]], offset: usize, input: &mut [f32]) -> usize {
        let trim = SEGMENT.saturating_sub(window.len() - offset) / 2;
        let start = offset.saturating_sub(trim);
        let pad = trim.saturating_sub(offset);
        let end = (start + SEGMENT - pad).min(window.len());
        let scale = self.std.max(1e-7);
        input.fill(0.);
        let (left, right) = input.split_at_mut(SEGMENT);
        for (i, &[l, r]) in window[start..end].iter().enumerate() {
            left[pad + i] = (l - self.mean) / scale;
            right[pad + i] = if self.left_only {
                left[pad + i]
            } else {
                (r - self.mean) / scale
            };
        }
        trim
    }
}

/// Demucs apply_model with shifts=0, overlap=0.25, transition_power=1.
/// Only a 75 s window plus context is accumulated at full sample rate.
fn split(
    audio: &[[f32; 2]],
    mut predict: impl FnMut(&[f32], &mut [f32], usize) -> Result<()>,
) -> Result<Stems> {
    let gain = Gain::measure(audio);
    let mut input = vec![0.; 2 * SEGMENT];
    let mut output = vec![0.; SOURCES * SEGMENT];
    let mut tracks: [_; SOURCES] =
        std::array::from_fn(|_| Vec::with_capacity(audio.len().div_ceil(4)));
    let triangle: Vec<_> = (0..SEGMENT)
        .map(|i| (i + 1).min(SEGMENT - i) as f32 / (SEGMENT / 2) as f32)
        .collect();

    for begin in (0..audio.len()).step_by(WINDOW) {
        let end = (begin + WINDOW).min(audio.len());
        let left = begin.saturating_sub(CONTEXT);
        let window = &audio[left..(end + CONTEXT).min(audio.len())];
        let mut sums: [_; SOURCES] = std::array::from_fn(|_| vec![0.; window.len()]);
        let mut weights = vec![0.; window.len()];
        let chunks = window.len().div_ceil(STRIDE);
        for (index, offset) in (0..window.len()).step_by(STRIDE).enumerate() {
            let trim = gain.prepare(window, offset, &mut input);
            let len = SEGMENT.min(window.len() - offset);
            let done = begin + (end - begin) * (index + 1) / chunks;
            predict(&input, &mut output, done)?;
            for (sum, &weight) in weights[offset..offset + len].iter_mut().zip(&triangle) {
                *sum += weight;
            }
            for (sum, source) in sums.iter_mut().zip(output.as_chunks::<SEGMENT>().0) {
                for i in 0..len {
                    sum[offset + i] += source[trim + i] * triangle[i];
                }
            }
        }
        // Filter before dropping the context so the resampler has real
        // samples on both sides of every internal window boundary.
        for (track, mut sum) in tracks.iter_mut().zip(sums) {
            for (v, w) in sum.iter_mut().zip(&weights) {
                *v /= w;
            }
            let down = downsample(&sum);
            let core = &down[(begin - left) / 4..(end - left).div_ceil(4)];
            track.extend(core.iter().map(|&v| v * gain.std));
        }
    }
    let [drums, bass, other, vocals, guitar, piano] = tracks;
    Ok(Stems {
        drums,
        bass,
        other,
        vocals,
        guitar,
        piano,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_antiphase_input_uses_both_copies_of_left_and_zero_pads() {
        let audio = [[1., -1.], [2., -2.], [-2., 2.]];
        let gain = Gain::measure(&audio);
        assert!(gain.left_only);
        let mut input = vec![1.; 2 * SEGMENT];
        let start = gain.prepare(&audio, 0, &mut input);
        assert_eq!(start, (SEGMENT - 3) / 2);
        let (left, right) = input.split_at(SEGMENT);
        assert_eq!(left, right);
        assert_eq!(left[start - 1], 0.);
        assert_eq!(left[start + 1], 2. / gain.std);
        assert_eq!(left[start + 3], 0.);
    }

    #[test]
    fn overlap_and_short_tail_keep_alignment_and_source_order() {
        let audio: Vec<_> = (0..SEGMENT + 73)
            .map(|i| [((i as f32) * 0.01).sin(); 2])
            .collect();
        let gain = Gain::measure(&audio);
        let reference = downsample(&audio.iter().map(|x| x[0] - gain.mean).collect::<Vec<_>>());
        let mut calls = 0;
        let result = split(&audio, |input, output, done| {
            calls += 1;
            if calls == 2 {
                let trim = (SEGMENT - (audio.len() - STRIDE)) / 2;
                assert_eq!(input[0], (audio[STRIDE - trim][0] - gain.mean) / gain.std);
                assert_eq!(done, audio.len());
            }
            for (i, row) in output.as_chunks_mut::<SEGMENT>().0.iter_mut().enumerate() {
                for (v, x) in row.iter_mut().zip(input) {
                    *v = *x * (i + 1) as f32;
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 2);
        for (i, row) in [
            result.drums,
            result.bass,
            result.other,
            result.vocals,
            result.guitar,
            result.piano,
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(row.len(), audio.len().div_ceil(4));
            assert!(
                row.iter()
                    .zip(&reference)
                    .all(|(v, x)| (*v - *x * (i + 1) as f32).abs() < 1e-5)
            );
        }
    }

    #[test]
    fn cancellation_prevents_the_next_segment() {
        let mut calls = 0;
        let result = split(&vec![[0., 0.]; SEGMENT], |_, _, _| {
            calls += 1;
            anyhow::bail!("已停止")
        });
        assert_eq!(result.err().unwrap().to_string(), "已停止");
        assert_eq!(calls, 1);
    }
}
