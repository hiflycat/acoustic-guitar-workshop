//! Inference for the six-source HTDemucs checkpoint 5c90dfd2.
//! Adapted from Demucs 4.1 (Meta Platforms, Inc. and affiliates; Simon Rouard
//! et al.), under the MIT license in LICENSE-Demucs.txt.

mod conv;
mod transformer;

use std::path::Path;

use anyhow::{Context, Result, ensure};
use safetensors::{Dtype, SafeTensors};
use serde_json::{Value, json};
use tch::{Device, Kind, Tensor};

use crate::protocol::{RATE, SEGMENT, SOURCES};
use conv::Branch;
use transformer::Transformer;

const LENGTH: i64 = SEGMENT as i64;
const FFT: i64 = 4096;
const HOP: i64 = FFT / 4;
const PAD: i64 = 3 * HOP / 2;
const FRAMES: i64 = (LENGTH + HOP - 1) / HOP;
const CHANNELS: i64 = 2 * SOURCES as i64;
const EPS: f64 = 1e-5;

struct Weights<'a> {
    tensors: SafeTensors<'a>,
    device: Device,
}

struct Affine {
    weight: Tensor,
    bias: Tensor,
}

impl<'a> Weights<'a> {
    fn parse(data: &'a [u8], device: Device) -> Result<Self> {
        let (_, header) = SafeTensors::read_metadata(data)?;
        let meta = header
            .metadata()
            .as_ref()
            .context("missing model metadata")?;
        let args: Value = serde_json::from_str(meta.get("kwargs").context("missing kwargs")?)?;
        // These parameters affect alignment or interpretation independently
        // of tensor dimensions. Never evaluate code named by the checkpoint.
        ensure!(
            meta.get("klass")
                .is_some_and(|s| s == "demucs.htdemucs.HTDemucs")
                && args["sources"]
                    == json!(["drums", "bass", "other", "vocals", "guitar", "piano"])
                && args["samplerate"] == RATE
                && args["segment"]["numerator"] == 39
                && args["segment"]["denominator"] == 5
                && args["nfft"] == FFT
                && args["audio_channels"] == 2
                && args["cac"] == true
                && args["t_heads"] == 8
                && args["t_emb"] == "sin"
                && args["t_cross_first"] == false,
            "expected the six-source HTDemucs model (5c90dfd2)"
        );
        let tensors = SafeTensors::deserialize(data)?;
        ensure!(tensors.len() == 525, "unexpected tensor count");
        Ok(Self { tensors, device })
    }

    fn get(&self, name: &str, shape: &[i64]) -> Result<Tensor> {
        let view = self.tensors.tensor(name)?;
        ensure!(
            view.dtype() == Dtype::F16
                && view
                    .shape()
                    .iter()
                    .map(|&d| d as i64)
                    .eq(shape.iter().copied()),
            "unexpected weight {name}: {:?} {:?}",
            view.dtype(),
            view.shape()
        );
        // PyTorch's load_state_dict casts the stored half parameters into
        // single-precision modules before inference, including on Metal.
        Ok(Tensor::try_from(view)?
            .f_to_kind(Kind::Float)?
            .f_to_device(self.device)?)
    }

    fn affine(&self, name: &str, shape: &[i64]) -> Result<Affine> {
        Ok(Affine {
            weight: self.get(&format!("{name}.weight"), shape)?,
            bias: self.get(&format!("{name}.bias"), &shape[..1])?,
        })
    }
}

impl Affine {
    fn group_norm(&self, x: &Tensor) -> Tensor {
        // LibTorch 2.7's MPS group_norm intermittently returns incorrect
        // statistics for long sequences (e.g. [1, 96, 85995]). Reduce time
        // and channels separately so no GPU reduction spans millions of values.
        if x.device() == Device::Mps && x.size()[0] == 1 {
            let mean = |v: &Tensor| {
                v.mean_dim(2, true, Kind::Float)
                    .mean_dim(1, true, Kind::Float)
            };
            let centered = x - mean(x);
            let inv_std = (mean(&centered.square()) + EPS).rsqrt();
            return centered * (inv_std * self.weight.unsqueeze(-1)) + self.bias.unsqueeze(-1);
        }
        x.group_norm(1, Some(&self.weight), Some(&self.bias), EPS, true)
    }
}

pub struct Model {
    device: Device,
    window: Tensor,
    spectrum: Branch,
    waveform: Branch,
    transformer: Transformer,
}

impl Model {
    pub fn load(path: &Path, device: Device) -> Result<Self> {
        let bytes = std::fs::read(path)?;
        let w = Weights::parse(&bytes, device)?;
        Ok(Self {
            device,
            window: Tensor::hann_window(FFT, (Kind::Float, Device::Cpu)),
            spectrum: Branch::load(&w, true)?,
            waveform: Branch::load(&w, false)?,
            transformer: Transformer::load(&w)?,
        })
    }

    /// Batch size is always one. Keep the complex transforms on CPU for MPS.
    /// Input [1, 2, 343980], output [6, 2, 343980].
    pub fn forward(&self, mix: &Tensor) -> Tensor {
        let (z, z_mean, z_std) = normalize(&spectrogram(mix, &self.window));
        let (t, t_mean, t_std) = normalize(mix);
        let (z, z_skips) = self.spectrum.encode(z.to_device(self.device));
        let (t, t_skips) = self.waveform.encode(t.to_device(self.device));
        let (z, t) = self.transformer.forward(z, t);
        let z = self.spectrum.decode(z, z_skips).to_device(Device::Cpu);
        let t = self.waveform.decode(t, t_skips).to_device(Device::Cpu);
        let z = inverse(&(z * z_std + z_mean), &self.window);
        (t * t_std + t_mean + z).view([SOURCES as i64, 2, LENGTH])
    }
}

fn normalize(x: &Tensor) -> (Tensor, Tensor, Tensor) {
    let mean = x.mean(Kind::Float);
    let std = x.std(true);
    ((x - &mean) / (&std + EPS), mean, std)
}

fn spectrogram(mix: &Tensor, window: &Tensor) -> Tensor {
    // A centered STFT followed by dropping the two frames at each edge
    // exactly cancels its implicit FFT/2 padding. Keep the model's explicit
    // reflect padding to align spectral frames with the waveform branch.
    mix.reflection_pad1d([PAD, PAD + FRAMES * HOP - LENGTH])
        .squeeze_dim(0)
        .stft_center(
            FFT,
            HOP,
            FFT,
            Some(window),
            false,
            "reflect",
            true,
            true,
            true,
            false,
        )
        .narrow(1, 0, FFT / 2)
        .view_as_real()
        .permute([0, 3, 1, 2])
        .reshape([1, 4, FFT / 2, FRAMES])
}

fn inverse(x: &Tensor, window: &Tensor) -> Tensor {
    x.view([CHANNELS, 2, FFT / 2, FRAMES])
        .permute([0, 2, 3, 1])
        .contiguous()
        .view_as_complex()
        .constant_pad_nd([2, 2, 0, 1])
        .istft(
            FFT,
            HOP,
            FFT,
            Some(window),
            true,
            true,
            true,
            FRAMES * HOP + PAD * 2,
            false,
        )
        .narrow(1, PAD, LENGTH)
        .unsqueeze(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_checkpoint_is_rejected_before_inference() {
        let mut data = 2u64.to_le_bytes().to_vec();
        data.extend_from_slice(b"{}");
        assert!(Weights::parse(&data, Device::Cpu).is_err());
    }

    #[test]
    fn complex_channels_round_trip_at_the_same_sample() {
        let opts = (Kind::Float, Device::Cpu);
        let window = Tensor::hann_window(FFT, opts);
        let mix = Tensor::zeros([1, 2, LENGTH], opts);
        let at = LENGTH / 2 + 19;
        // Adjacent equal impulses have no Nyquist component.
        let _ = mix.get(0).get(1).narrow(0, at, 2).fill_(1.0);
        let z = spectrogram(&mix, &window);
        assert_eq!(z.size(), [1, 4, 2048, 336]);
        let y = inverse(&z.repeat([1, SOURCES as i64, 1, 1]), &window);
        let error = y - mix.repeat([1, SOURCES as i64, 1]);
        assert!(error.abs().max().double_value(&[]) < 1e-5);
    }
}
