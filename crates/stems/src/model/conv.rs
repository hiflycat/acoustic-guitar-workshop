//! Four-level U-Nets, striding over frequency in one branch and over samples
//! in the other. Both use dilated residual convolutions along time.

use anyhow::Result;
use tch::Tensor;

use super::{Affine, Weights};
use crate::protocol::SOURCES;

pub(super) struct Branch {
    encoder: Vec<Block>,
    decoder: Vec<Block>,
    embedding: Option<Tensor>,
}

struct Block {
    conv: Affine,
    rewrite: Affine,
    residuals: [Residual; 2],
}

struct Residual {
    reduce: Affine,
    norm1: Affine,
    expand: Affine,
    norm2: Affine,
    scale: Tensor,
}

pub(super) struct Skip {
    features: Tensor,
    length: i64,
}

impl Branch {
    pub fn load(w: &Weights, spectrum: bool) -> Result<Self> {
        let (prefix, channels) = if spectrum { ("", 4) } else { ("t", 2) };
        let mut encoder = Vec::new();
        let mut decoder = Vec::new();
        for depth in 0..4 {
            let inner = 48 << depth;
            let (input, output) = if depth == 0 {
                (channels, channels * SOURCES as i64)
            } else {
                (inner / 2, inner / 2)
            };
            encoder.push(Block::load(
                w,
                &format!("{prefix}encoder.{depth}"),
                input,
                inner,
                spectrum,
                false,
            )?);
            decoder.push(Block::load(
                w,
                &format!("{prefix}decoder.{}", 3 - depth),
                output,
                inner,
                spectrum,
                true,
            )?);
        }
        decoder.reverse();
        let embedding = if spectrum {
            let emb = w.get("freq_emb.embedding.weight", &[512, 48])?;
            Some((emb * 10.0 * 0.2).transpose(0, 1).view([1, 48, 512, 1]))
        } else {
            None
        };
        Ok(Self {
            encoder,
            decoder,
            embedding,
        })
    }

    pub fn encode(&self, mut x: Tensor) -> (Tensor, Vec<Skip>) {
        let mut skips = Vec::with_capacity(self.encoder.len());
        for (i, block) in self.encoder.iter().enumerate() {
            let length = x.size()[2];
            x = block.encode(x, length);
            if i == 0
                && let Some(emb) = &self.embedding
            {
                x += emb;
            }
            skips.push(Skip {
                features: x.shallow_clone(),
                length,
            });
        }
        (x, skips)
    }

    pub fn decode(&self, mut x: Tensor, skips: Vec<Skip>) -> Tensor {
        for (i, (block, skip)) in self.decoder.iter().zip(skips.into_iter().rev()).enumerate() {
            x = block.decode(x + skip.features, skip.length);
            if i + 1 < self.decoder.len() {
                x = x.gelu("none");
            }
        }
        x
    }
}

impl Block {
    fn load(
        w: &Weights,
        name: &str,
        outer: i64,
        inner: i64,
        spectrum: bool,
        decoder: bool,
    ) -> Result<Self> {
        let kernel = if decoder { 3 } else { 1 };
        let mut conv = vec![inner, outer, 8];
        let mut rewrite = vec![2 * inner, inner, kernel];
        if spectrum {
            conv.push(1);
            rewrite.push(kernel);
        }
        let conv = if decoder {
            Affine {
                weight: w.get(&format!("{name}.conv_tr.weight"), &conv)?,
                bias: w.get(&format!("{name}.conv_tr.bias"), &[outer])?,
            }
        } else {
            w.affine(&format!("{name}.conv"), &conv)?
        };
        let residual = |index| Residual::load(w, &format!("{name}.dconv.layers.{index}"), inner);
        Ok(Self {
            conv,
            rewrite: w.affine(&format!("{name}.rewrite"), &rewrite)?,
            residuals: [residual(0)?, residual(1)?],
        })
    }

    fn encode(&self, mut x: Tensor, length: i64) -> Tensor {
        let c = &self.conv;
        let y = if x.dim() == 4 {
            x.conv2d(&c.weight, Some(&c.bias), [4, 1], [2, 0], [1, 1], 1)
        } else {
            if length % 4 != 0 {
                x = x.constant_pad_nd([0, 4 - length % 4]);
            }
            x.conv1d(&c.weight, Some(&c.bias), 4, 2, 1, 1)
        };
        self.rewrite(self.residual(y.gelu("none")), 0)
    }

    fn decode(&self, x: Tensor, length: i64) -> Tensor {
        let y = self.residual(self.rewrite(x, 1));
        let c = &self.conv;
        // Undo the two-sample convolution padding and the right-side
        // rounding to a multiple of four done by the matching encoder.
        if y.dim() == 4 {
            y.conv_transpose2d(&c.weight, Some(&c.bias), [4, 1], [0, 0], [0, 0], 1, [1, 1])
        } else {
            y.conv_transpose1d(&c.weight, Some(&c.bias), 4, 0, 0, 1, 1)
        }
        .narrow(2, 2, length)
    }

    fn rewrite(&self, x: Tensor, padding: i64) -> Tensor {
        let c = &self.rewrite;
        if x.dim() == 4 {
            x.conv2d(
                &c.weight,
                Some(&c.bias),
                [1, 1],
                [padding, padding],
                [1, 1],
                1,
            )
        } else {
            x.conv1d(&c.weight, Some(&c.bias), 1, padding, 1, 1)
        }
        .glu(1)
    }

    fn residual(&self, mut x: Tensor) -> Tensor {
        // Treat each frequency as its own batch item for group normalization.
        let spectrum = x.dim() == 4;
        if spectrum {
            x = x.squeeze_dim(0).transpose(0, 1);
        }
        for (i, layer) in self.residuals.iter().enumerate() {
            let update = layer.forward(&x, 1 << i);
            x = &x + update;
        }
        if spectrum {
            x = x.transpose(0, 1).unsqueeze(0);
        }
        x
    }
}

impl Residual {
    fn load(w: &Weights, name: &str, channels: i64) -> Result<Self> {
        let hidden = channels / 8;
        Ok(Self {
            reduce: w.affine(&format!("{name}.0"), &[hidden, channels, 3])?,
            norm1: w.affine(&format!("{name}.1"), &[hidden])?,
            expand: w.affine(&format!("{name}.3"), &[2 * channels, hidden, 1])?,
            norm2: w.affine(&format!("{name}.4"), &[2 * channels])?,
            scale: w
                .get(&format!("{name}.6.scale"), &[channels])?
                .unsqueeze(-1),
        })
    }

    fn forward(&self, x: &Tensor, dilation: i64) -> Tensor {
        let y = x.conv1d(
            &self.reduce.weight,
            Some(&self.reduce.bias),
            1,
            dilation,
            dilation,
            1,
        );
        let y = self.norm1.group_norm(&y).gelu("none");
        let y = y.conv1d(&self.expand.weight, Some(&self.expand.bias), 1, 0, 1, 1);
        self.norm2.group_norm(&y).glu(1) * &self.scale
    }
}
