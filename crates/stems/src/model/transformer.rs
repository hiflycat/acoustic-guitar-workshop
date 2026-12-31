//! Alternating self-attention and cross-attention on the two bottlenecks.

use anyhow::Result;
use tch::{Device, Kind, Tensor};

use super::{Affine, EPS, FFT, FRAMES, LENGTH, Weights};

const DIM: i64 = 384;
const HEADS: i64 = 8;
const BANDS: i64 = FFT / 2 / 256;
const SAMPLES: i64 = (LENGTH + 255) / 256;

pub(super) struct Transformer {
    spec_norm: Affine,
    wave_norm: Affine,
    spec_pos: Tensor,
    wave_pos: Tensor,
    layers: Vec<(Layer, Layer)>,
}

struct Layer {
    norm_query: Affine,
    norm_context: Option<Affine>,
    norm_ff: Affine,
    norm_out: Affine,
    projection: Affine,
    output: Affine,
    linear1: Affine,
    linear2: Affine,
    gamma1: Tensor,
    gamma2: Tensor,
}

impl Affine {
    fn layer_norm(&self, x: &Tensor) -> Tensor {
        x.layer_norm([DIM], Some(&self.weight), Some(&self.bias), EPS, true)
    }

    fn linear(&self, x: &Tensor) -> Tensor {
        x.linear(&self.weight, Some(&self.bias))
    }
}

impl Transformer {
    pub fn load(w: &Weights) -> Result<Self> {
        let mut layers = Vec::new();
        for i in 0..5 {
            let cross = i % 2 == 1;
            layers.push((
                Layer::load(w, &format!("crosstransformer.layers.{i}"), cross)?,
                Layer::load(w, &format!("crosstransformer.layers_t.{i}"), cross)?,
            ));
        }
        Ok(Self {
            spec_norm: w.affine("crosstransformer.norm_in", &[DIM])?,
            wave_norm: w.affine("crosstransformer.norm_in_t", &[DIM])?,
            spec_pos: spectral_positions().to_device(w.device),
            wave_pos: temporal_positions().to_device(w.device),
            layers,
        })
    }

    pub fn forward(&self, z: Tensor, t: Tensor) -> (Tensor, Tensor) {
        let z = z.permute([0, 3, 2, 1]).reshape([1, FRAMES * BANDS, DIM]);
        let mut z = self.spec_norm.layer_norm(&z) + &self.spec_pos;
        let mut t = self.wave_norm.layer_norm(&t.transpose(1, 2)) + &self.wave_pos;
        for (spectrum, waveform) in &self.layers {
            // A cross layer needs both inputs as they were before either update.
            (z, t) = (spectrum.forward(&z, &t), waveform.forward(&t, &z));
        }
        let z = z.view([1, FRAMES, BANDS, DIM]).permute([0, 3, 2, 1]);
        (z, t.transpose(1, 2))
    }
}

impl Layer {
    fn load(w: &Weights, name: &str, cross: bool) -> Result<Self> {
        let attn = if cross { "cross_attn" } else { "self_attn" };
        let attn = format!("{name}.{attn}");
        let norm = |i| w.affine(&format!("{name}.norm{i}"), &[DIM]);
        Ok(Self {
            norm_query: norm(1)?,
            norm_context: if cross { Some(norm(2)?) } else { None },
            norm_ff: norm(if cross { 3 } else { 2 })?,
            norm_out: w.affine(&format!("{name}.norm_out"), &[DIM])?,
            projection: Affine {
                weight: w.get(&format!("{attn}.in_proj_weight"), &[3 * DIM, DIM])?,
                bias: w.get(&format!("{attn}.in_proj_bias"), &[3 * DIM])?,
            },
            output: w.affine(&format!("{attn}.out_proj"), &[DIM, DIM])?,
            linear1: w.affine(&format!("{name}.linear1"), &[4 * DIM, DIM])?,
            linear2: w.affine(&format!("{name}.linear2"), &[DIM, 4 * DIM])?,
            gamma1: w.get(&format!("{name}.gamma_1.scale"), &[DIM])?,
            gamma2: w.get(&format!("{name}.gamma_2.scale"), &[DIM])?,
        })
    }

    fn forward(&self, x: &Tensor, other: &Tensor) -> Tensor {
        let q = self.norm_query.layer_norm(x);
        let context = self.norm_context.as_ref().map(|n| n.layer_norm(other));
        let x = x + self.attention(&q, context.as_ref()) * &self.gamma1;
        let hidden = self
            .linear1
            .linear(&self.norm_ff.layer_norm(&x))
            .gelu("none");
        let x = x + self.linear2.linear(&hidden) * &self.gamma2;
        self.norm_out.group_norm(&x.transpose(1, 2)).transpose(1, 2)
    }

    fn attention(&self, x: &Tensor, context: Option<&Tensor>) -> Tensor {
        let p = &self.projection;
        if context.is_none() && x.device() == Device::Cpu {
            // Match the inference fast path of batch-first MultiheadAttention.
            return Tensor::internal_native_multi_head_attention(
                x,
                x,
                x,
                DIM,
                HEADS,
                &p.weight,
                &p.bias,
                &self.output.weight,
                &self.output.bias,
                None::<&Tensor>,
                false,
                true,
                None,
            )
            .0;
        }

        let heads = |v: Tensor| {
            v.contiguous()
                .view([1, -1, HEADS, DIM / HEADS])
                .transpose(1, 2)
        };
        let (q, k, v) = if let Some(other) = context {
            let q = x.linear(&p.weight.narrow(0, 0, DIM), Some(p.bias.narrow(0, 0, DIM)));
            let kv = other.linear(
                &p.weight.narrow(0, DIM, 2 * DIM),
                Some(p.bias.narrow(0, DIM, 2 * DIM)),
            );
            (
                heads(q),
                heads(kv.narrow(2, 0, DIM)),
                heads(kv.narrow(2, DIM, DIM)),
            )
        } else {
            let qkv = p.linear(x);
            let part = |i| heads(qkv.narrow(2, i * DIM, DIM));
            (part(0), part(1), part(2))
        };
        let y = Tensor::scaled_dot_product_attention(
            &q,
            &k,
            &v,
            None::<&Tensor>,
            0.0,
            false,
            None,
            false,
        );
        self.output.linear(&y.transpose(1, 2).reshape([1, -1, DIM]))
    }
}

fn spectral_positions() -> Tensor {
    // Interleaved sine/cosine pairs: time in the first half, frequency in
    // the second. Flatten in time-major order, matching the spectrum tokens.
    let opts = (Kind::Float, Device::Cpu);
    let half = DIM / 2;
    let div = (Tensor::arange_start_step(0, half, 2, opts) * (-10000f64.ln() / half as f64)).exp();
    let pairs = |n| {
        let phase = Tensor::arange(n, opts).unsqueeze(1) * &div;
        Tensor::stack(&[phase.sin(), phase.cos()], -1).view([n, half])
    };
    let time = pairs(FRAMES)
        .unsqueeze(1)
        .expand([FRAMES, BANDS, half], true);
    let freq = pairs(BANDS)
        .unsqueeze(0)
        .expand([FRAMES, BANDS, half], true);
    Tensor::cat(&[time, freq], 2).view([1, FRAMES * BANDS, DIM])
}

fn temporal_positions() -> Tensor {
    // The waveform branch uses a different period grid and two contiguous
    // blocks, cosine followed by sine.
    let opts = (Kind::Float, Device::Cpu);
    let half = DIM / 2;
    let powers = Tensor::arange(half, opts) / (half - 1);
    let phase = Tensor::arange(SAMPLES, opts).unsqueeze(1) / Tensor::pow_scalar(10000.0, &powers);
    Tensor::cat(&[phase.cos(), phase.sin()], 1).unsqueeze(0)
}
