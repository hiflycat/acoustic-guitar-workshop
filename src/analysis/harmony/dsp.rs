//! Resampling, windowed real FFTs and the short smoothing filters used by the
//! onset and harmony detectors.

use rayon::prelude::*;
use realfft::{FftNum, RealToComplex, num_complex::Complex};
use std::f64::consts::{PI, TAU};

pub(super) fn stddev(x: &[f32]) -> f64 {
    let n = x.len().max(1) as f64;
    let mean = x.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let variance = x
        .iter()
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / n;
    variance.sqrt()
}

/// Convert 44.1 kHz stereo to the analysis rate, using the left channel when
/// phase cancellation would erase most of the signal.
pub fn mono(audio: &[[f32; 2]]) -> Vec<f32> {
    let mut mix: Vec<_> = audio.iter().map(|[l, r]| (l + r) * 0.5).collect();
    if stddev(&mix) < 0.08 * stddev(audio.as_flattened()) {
        for (sample, frame) in mix.iter_mut().zip(audio) {
            *sample = frame[0];
        }
    }
    downsample(&mix)
}

// Same zero-phase low-pass as resample_poly(1, 4): 81 taps, Kaiser beta 5,
// cutoff at a quarter of Nyquist and unity DC gain.
fn lowpass() -> [f32; 81] {
    let taps: [f64; 81] = std::array::from_fn(|i| {
        let x = i as f64 - 40.0;
        let phase = PI * x / 4.0;
        let sinc = if x == 0.0 { 1.0 } else { phase.sin() / phase };
        // Series for I0(5 * sqrt(1 - (x / 40)^2)); the constant I0(5)
        // denominator cancels in the final normalization.
        let z = 6.25 * (1.0 - (x / 40.0).powi(2));
        let (mut term, mut window) = (1.0, 1.0);
        for k in 1..=20 {
            term *= z / f64::from(k * k);
            window += term;
        }
        sinc * window
    });
    let gain = taps.iter().sum::<f64>();
    taps.map(|v| (v / gain) as f32)
}

/// Downsample a mono mix or a separated stem from 44.1 kHz to 11.025 kHz.
pub fn downsample(audio: &[f32]) -> Vec<f32> {
    let taps = lowpass();
    (0..audio.len().div_ceil(4))
        .into_par_iter()
        .with_min_len(2048)
        .map(|i| {
            let center = 4 * i;
            let start = center.saturating_sub(40);
            let stop = (center + 41).min(audio.len());
            // The filter is symmetric. Missing samples at both ends are zero.
            let pairs = audio[start..stop]
                .iter()
                .zip(&taps[40usize.saturating_sub(center)..]);
            // resample_poly pads the FIR by one phase (four samples) to
            // center it. Its scalar tail on ARM uses fused accumulation.
            if center + 40 + 4 >= audio.len() {
                pairs.fold(0.0, |sum, (&sample, &tap)| sample.mul_add(tap, sum))
            } else {
                pairs.map(|(&sample, &tap)| sample * tap).sum()
            }
        })
        .collect()
}

pub(super) fn hann(len: usize) -> impl Iterator<Item = f64> {
    let step = TAU / (len - 1) as f64;
    (0..len).map(move |i| 0.5 - 0.5 * (i as f64 * step).cos())
}

/// One set of reusable buffers per Rayon task; FFT plans can be shared.
pub(super) struct Transform<'a, T: FftNum> {
    plan: &'a dyn RealToComplex<T>,
    pub input: Vec<T>,
    output: Vec<Complex<T>>,
    scratch: Vec<Complex<T>>,
}

impl<'a, T: FftNum> Transform<'a, T> {
    pub fn new(plan: &'a dyn RealToComplex<T>) -> Self {
        Self {
            plan,
            input: plan.make_input_vec(),
            output: plan.make_output_vec(),
            scratch: plan.make_scratch_vec(),
        }
    }

    pub fn forward(&mut self) -> &[Complex<T>] {
        self.plan
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .expect("FFT buffers match their plan");
        &self.output
    }
}

impl Transform<'_, f32> {
    pub fn frame(&mut self, wave: &[f32], center: usize, window: &[f32]) -> &[Complex<f32>] {
        let half = window.len() / 2;
        let start = center.saturating_sub(half);
        let stop = (center + half).min(wave.len());
        let pad = half.saturating_sub(center);
        self.input[..pad].fill(0.0);
        let end = pad + stop - start;
        for ((y, &x), &w) in self.input[pad..end]
            .iter_mut()
            .zip(&wave[start..stop])
            .zip(&window[pad..])
        {
            *y = x * w;
        }
        self.input[end..].fill(0.0);
        self.forward()
    }
}

pub(super) fn argmax(x: &[f64]) -> usize {
    let mut best = 0;
    for i in 1..x.len() {
        if x[i] > x[best] {
            best = i;
        }
    }
    best
}

pub(super) fn quantile(x: &[f64], fraction: f64) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let at = (x.len() - 1) as f64 * fraction;
    let mut values = x.to_vec();
    let (_, &mut left, rest) = values.select_nth_unstable_by(at as usize, f64::total_cmp);
    if at.fract() == 0.0 {
        return left;
    }
    let right = rest.iter().copied().fold(f64::INFINITY, f64::min);
    left + (right - left) * at.fract()
}

#[derive(Clone, Copy)]
pub(super) enum Edge {
    Reflect,
    Nearest,
}

fn padded(x: &[f64], radius: usize, edge: Edge) -> Vec<f64> {
    let n = x.len() as isize;
    let sample = |i: isize| match edge {
        Edge::Nearest => x[i.clamp(0, n - 1) as usize],
        Edge::Reflect => {
            let pos = i.rem_euclid(2 * n);
            x[pos.min(2 * n - 1 - pos) as usize]
        }
    };
    let mut data = Vec::with_capacity(x.len() + 2 * radius);
    data.extend((-(radius as isize)..0).map(sample));
    data.extend_from_slice(x);
    data.extend((n..n + radius as isize).map(sample));
    data
}

pub(super) fn gaussian(x: &[f64], sigma: f64, edge: Edge) -> Vec<f64> {
    let radius = (4.0 * sigma).round() as usize;
    let kernel: Vec<_> = (0..=2 * radius)
        .map(|i| (-0.5 * ((i as f64 - radius as f64) / sigma).powi(2)).exp())
        .collect();
    let norm = kernel.iter().sum::<f64>();
    padded(x, radius, edge)
        .windows(kernel.len())
        .map(|span| span.iter().zip(&kernel).map(|(x, k)| x * k).sum::<f64>() / norm)
        .collect()
}

pub(super) fn remove_baseline(x: &mut [f64], radius: usize) {
    let width = radius * 2 + 1;
    let data = padded(x, radius, Edge::Reflect);
    let mut sum = data[..width].iter().sum::<f64>();
    for (i, v) in x.iter_mut().enumerate() {
        if i > 0 {
            sum += data[i + width - 1] - data[i - 1];
        }
        *v = (*v - sum / width as f64).max(0.0);
    }
}
