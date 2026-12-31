use super::dsp::{Transform, hann};
use crate::analysis::SR;
use rayon::prelude::*;
use realfft::RealFftPlanner;
use std::f64::consts::TAU;

/// A beat is pitched only if two adjacent frames have a strong peak or low
/// spectral flatness. Periodic clicks alone can produce a convincing pulse.
pub fn pitched_beats(wave: &[f32], edges: &[f64]) -> Vec<bool> {
    const HOP: usize = 512;
    const WIDTH: usize = 1536;
    let plan = RealFftPlanner::new().plan_fft_forward(WIDTH);
    let window: Vec<_> = hann(WIDTH).map(|v| v as f32).collect();
    let tonal: Vec<bool> = (0..wave.len() / HOP + 1)
        .into_par_iter()
        .with_min_len(32)
        .map_init(
            || Transform::new(plan.as_ref()),
            |fft, i| {
                let bins = fft.frame(wave, i * HOP, &window);
                let power = &bins[8..201];
                let sum = power.iter().map(|z| z.norm_sqr()).sum::<f32>();
                let peak = power.iter().map(|z| z.norm_sqr()).fold(0.0, f32::max);
                if peak / (sum + 1e-15) > 0.063 {
                    return true;
                }
                let n = power.len() as f32;
                let logs = power
                    .iter()
                    .map(|z| (z.norm_sqr() + 1e-15).ln())
                    .sum::<f32>();
                (logs / n).exp() / (sum / n + 1e-15) < 0.34
            },
        )
        .collect();
    let sustained: Vec<_> = tonal
        .windows(2)
        .enumerate()
        .filter(|(_, pair)| pair[0] && pair[1])
        .map(|(i, _)| (i as f64 + 0.5) * HOP as f64 / SR as f64)
        .collect();
    edges
        .windows(2)
        .map(|t| {
            let i = sustained.partition_point(|&at| at < t[0]);
            sustained.get(i).is_some_and(|&at| at < t[1])
        })
        .collect()
}

pub(super) type Chroma = [f64; 12];

#[derive(Default)]
struct Peaks {
    music: Vec<Peak>,
    bass: Vec<Peak>,
}

struct Peak {
    midi: f64,
    amplitude: f64,
}

const SIZE: usize = 8192;

// Resolve peaks less than four bins apart by magnitude before applying the
// frequency limits. A flat-topped peak belongs to its (lower) middle bin.
fn maxima(magnitude: &[f64]) -> Vec<usize> {
    let mut candidates = Vec::new();
    let mut i = 1;
    while i + 1 < magnitude.len() {
        if magnitude[i] > magnitude[i - 1] {
            let start = i;
            while i + 1 < magnitude.len() && magnitude[i + 1] == magnitude[start] {
                i += 1;
            }
            if i + 1 < magnitude.len() && magnitude[i + 1] < magnitude[i] {
                candidates.push((start + i) / 2);
            }
        }
        i += 1;
    }
    candidates.sort_unstable_by(|&a, &b| magnitude[b].total_cmp(&magnitude[a]).then(b.cmp(&a)));
    let mut blocked = [false; SIZE / 2 + 1];
    candidates.retain(|&i| {
        if blocked[i] {
            return false;
        }
        blocked[i.saturating_sub(3)..(i + 4).min(magnitude.len())].fill(true);
        true
    });
    candidates
}

pub(super) fn samples(wave: &[f32], start: f64, stop: f64) -> &[f32] {
    let index = |t: f64| ((t * SR as f64).round_ties_even() as usize).min(wave.len());
    let end = index(stop);
    &wave[index(start).min(end)..end]
}

fn spectrum(fft: &mut Transform<'_, f64>, wave: &[f32], low: f64, high: f64, out: &mut Vec<Peak>) {
    if wave.len() < 500 {
        return;
    }
    for ((y, &x), w) in fft.input.iter_mut().zip(wave).zip(hann(wave.len())) {
        *y = f64::from(x) * w;
    }
    fft.input[wave.len().min(SIZE)..].fill(0.0);
    let magnitude: Vec<_> = fft.forward().iter().map(|z| z.norm_sqr().sqrt()).collect();
    let hz = SR as f64 / SIZE as f64;
    let mut top = 0.0;
    for i in maxima(&magnitude)
        .into_iter()
        .filter(|&i| {
            let freq = i as f64 * hz;
            freq > low && freq < high
        })
        .take(23)
    {
        let (l, c, r) = (magnitude[i - 1], magnitude[i], magnitude[i + 1]);
        if top == 0.0 {
            top = c;
        }
        if c <= 0.045 * top {
            break;
        }
        // Parabolic interpolation around each maximum gives sub-bin tuning.
        let freq = (i as f64 + 0.5 * (l - r) / (l + r - 2.0 * c - 1e-12)) * hz;
        out.push(Peak {
            midi: 69.0 + 12.0 * (freq / 440.0).log2(),
            amplitude: c / wave.len() as f64,
        });
    }
}

fn fold(peaks: &[Peak], offset: f64, exponent: f64) -> Chroma {
    let mut result = [0.0; 12];
    for peak in peaks {
        let midi = peak.midi - offset;
        let note = midi.round_ties_even();
        let weight = peak.amplitude.powf(exponent) * (-2.9 * (midi - note).powi(2)).exp();
        result[(note as i32).rem_euclid(12) as usize] += weight;
    }
    result
}

pub(super) fn chromagram(
    edges: &[f64],
    music: &[f32],
    bass: &[f32],
) -> (Vec<Chroma>, Vec<Chroma>, f64) {
    let plan = RealFftPlanner::new().plan_fft_forward(SIZE);
    let raw: Vec<_> = edges
        .par_windows(2)
        .with_min_len(4)
        .map_init(
            || Transform::new(plan.as_ref()),
            |fft, t| {
                let mut peaks = Peaks::default();
                let n = (((t[1] - t[0]) / 0.32).round_ties_even() as usize).max(1);
                let step = (t[1] - t[0]) / n as f64;
                for i in 0..n {
                    let a = t[0] + i as f64 * step;
                    let b = if i + 1 == n {
                        t[1]
                    } else {
                        t[0] + (i + 1) as f64 * step
                    };
                    spectrum(
                        fft,
                        samples(music, a + 0.007, b),
                        108.0,
                        1340.0,
                        &mut peaks.music,
                    );
                    spectrum(fft, samples(bass, a, b), 34.0, 170.0, &mut peaks.bass);
                }
                peaks
            },
        )
        .collect();

    // Circular mean over fractional semitones. Sum in track order for
    // reproducibility across thread counts. Silence has zero offset.
    let (mut sin, mut cos) = (0.0, 0.0);
    for peak in raw.iter().flat_map(|row| &row.music) {
        let (s, c) = (TAU * peak.midi).sin_cos();
        let weight = peak.amplitude.powf(1.55);
        sin += weight * s;
        cos += weight * c;
    }
    let offset = sin.atan2(cos) / TAU;
    // Preserve quiet inner voices but favor fundamentals in the bass.
    let (h, lo) = raw
        .iter()
        .map(|row| (fold(&row.music, offset, 0.82), fold(&row.bass, offset, 1.5)))
        .unzip();
    (h, lo, offset)
}
