use super::dsp::{Edge, Transform, argmax, gaussian, hann, quantile, remove_baseline, stddev};
use crate::analysis::{FPS, Stems, round_to};
use rayon::prelude::*;
use realfft::RealFftPlanner;

const HOP: usize = 55;
const ATTACK_DELAY: f64 = 0.009;

/// Positive log-spectral changes, measured in three bands so that a bass
/// attack cannot obscure a quieter pick. Frames are centered at i / FPS.
pub fn flux(wave: &[f32]) -> Vec<f64> {
    const WIDTH: usize = 512;
    const BLOCK: usize = 256;
    let plan = RealFftPlanner::new().plan_fft_forward(WIDTH);
    let window: Vec<_> = hann(WIDTH).map(|w| w as f32).collect();
    let scale = 0.65 / (stddev(wave) as f32).max(0.0001);
    let mut envelope = vec![0.0; wave.len() / HOP + 1];
    envelope.par_chunks_mut(BLOCK).enumerate().for_each_init(
        || Transform::new(plan.as_ref()),
        |fft, (block, out)| {
            let start = block * BLOCK;
            let mut last = [0.0; WIDTH / 2 + 1];
            // Include the preceding frame at each boundary so blocks are independent.
            for i in start.saturating_sub(1)..start + out.len() {
                let bins = fft.frame(wave, i * HOP, &window);
                let mut diff = [0.0; WIDTH / 2 + 1];
                for k in 2..bins.len() {
                    let value = (scale * bins[k].norm_sqr().sqrt()).ln_1p();
                    diff[k] = (value - last[k]).max(0.0);
                    last[k] = value;
                }
                if i >= start {
                    let mean = |band: &[f32]| band.iter().sum::<f32>() / band.len() as f32;
                    out[i - start] = f64::from(
                        0.25 * mean(&diff[2..12])
                            + 0.34 * mean(&diff[12..70])
                            + 0.41 * mean(&diff[70..]),
                    );
                }
            }
        },
    );
    remove_baseline(&mut envelope, 31);
    let mut smooth = gaussian(&envelope, 1.5, Edge::Reflect);
    let reference = quantile(&smooth, 0.99) + 1e-8;
    for v in &mut smooth {
        *v = (*v / reference).min(2.0);
    }
    smooth
}

fn mixed_flux(wave: &[f32], drums: Option<&[f32]>, drum_weight: f64) -> Vec<f64> {
    let Some(drums) = drums else {
        return flux(wave);
    };
    let (mut envelope, percussion) = rayon::join(|| flux(wave), || flux(drums));
    for (v, d) in envelope.iter_mut().zip(percussion) {
        *v = (1.0 - drum_weight) * *v + drum_weight * d;
    }
    envelope
}

fn autocorrelation(x: &[f32]) -> Vec<f64> {
    // Pad to prevent wraparound. The inverse FFT's scale cancels when
    // dividing by the zero-lag correlation.
    let size = (2 * x.len()).next_power_of_two();
    let mut planner = RealFftPlanner::new();
    let fft = planner.plan_fft_forward(size);
    let mut data = fft.make_input_vec();
    data[..x.len()].copy_from_slice(x);
    let mut bins = fft.make_output_vec();
    fft.process(&mut data, &mut bins).unwrap();
    for bin in &mut bins {
        *bin = bin.norm_sqr().into();
    }
    planner
        .plan_fft_inverse(size)
        .process(&mut bins, &mut data)
        .unwrap();
    if data[0] < 1e-5 * size as f32 {
        return Vec::new();
    }
    let corr: Vec<_> = data[..x.len()]
        .iter()
        .map(|&c| f64::from(c / data[0]))
        .collect();
    gaussian(&corr, 2.0, Edge::Reflect)
}

fn interpolate(data: &[f64], at: f64) -> f64 {
    if at > (data.len() - 1) as f64 {
        return 0.0;
    }
    let i = at as usize;
    let j = (i + 1).min(data.len() - 1);
    data[i] + (data[j] - data[i]) * at.fract()
}

fn periodicity(f: &[f64]) -> (f64, f64) {
    let mean = f.iter().sum::<f64>() / f.len() as f64;
    let x: Vec<_> = f.iter().map(|v| (v - mean) as f32).collect();
    let corr = autocorrelation(&x);
    if corr.is_empty() {
        return (96.0, 0.0);
    }

    // Oversample the tempo spectrum so a one-frame lag error does not
    // accumulate across the track. Only the first four harmonics are used.
    let size = (12 * x.len()).next_power_of_two().max(1 << 16);
    let bins_per_bpm = size as f64 / (60.0 * FPS);
    let spectrum: Vec<f64> = {
        let plan = RealFftPlanner::new().plan_fft_forward(size);
        let mut fft = Transform::new(plan.as_ref());
        fft.input[..x.len()].copy_from_slice(&x);
        fft.forward()
            .iter()
            .take((4.0 * 158.0 * bins_per_bpm) as usize + 2)
            .map(|bin| f64::from(bin.norm_sqr().sqrt()))
            .collect()
    };

    let mut candidates = Vec::with_capacity(20_800);
    let mut quality = f64::NEG_INFINITY;
    let mut strongest = 0.0_f64;
    for i in 0..20_800 {
        let bpm = 54.0 + f64::from(i) * 0.005;
        let ac = |n: f64| interpolate(&corr, n * 60.0 * FPS / bpm);
        let peak = |n: f64| interpolate(&spectrum, n * bpm * bins_per_bpm);
        let persistence =
            0.99 * ac(1.0) + 0.58 * ac(2.0) + 0.33 * ac(4.0) + 0.22 * ac(0.5) + 0.15 * ac(3.0);
        let line = peak(1.0) + 0.85 * peak(2.0) + 0.45 * peak(3.0) + 0.72 * peak(4.0);
        quality = quality.max(persistence);
        strongest = strongest.max(line);
        candidates.push((bpm, persistence, line));
    }
    let mut best_score = f64::NEG_INFINITY;
    let mut tempo = 96.0;
    for (bpm, persistence, line) in candidates {
        let prior = (-0.42 * (bpm / 95.0).log2().powi(2)).exp();
        let score = (persistence / (quality + 1e-5) + 0.39 * line / (strongest + 1e-5)) * prior;
        if score > best_score {
            best_score = score;
            tempo = bpm;
        }
    }
    (tempo, quality)
}

/// Best-scoring path through the onset envelope, with a penalty for tempo
/// deviations. A supplied BPM tightens the penalty but still permits drift.
pub fn pulse(
    mix: &[f32],
    stems: Option<&Stems>,
    duration: f64,
    tempo: Option<f64>,
) -> (Vec<f64>, f64, f64) {
    let drums = stems
        .filter(|s| stddev(&s.drums) > 0.018 * stddev(mix))
        .map(|s| s.drums.as_slice());
    let envelope = mixed_flux(mix, drums, 0.61);
    let (estimate, quality) = periodicity(&envelope);
    let bpm = tempo.unwrap_or(estimate);
    let step = 60.0 * FPS / bpm;
    let mut obs = gaussian(&envelope, 1.9, Edge::Reflect);
    let norm = quantile(&obs, 0.96).max(0.001);
    for v in &mut obs {
        *v = (*v / norm).clamp(0.0, 1.9);
    }
    let shortest = ((step * 0.68).round_ties_even() as usize).max(1);
    let longest = ((step * 1.34).round_ties_even() as usize).max(shortest);
    let weight = if tempo.is_some() || quality > 0.38 {
        245.0
    } else {
        88.0
    };
    let costs: Vec<_> = (shortest..=longest)
        .map(|d| (d, weight * (d as f64 / step).ln().powi(2)))
        .collect();
    let mut best = vec![0.0; obs.len()];
    let mut back = vec![None; obs.len()];
    for (i, &v) in obs.iter().enumerate() {
        let mut score = f64::NEG_INFINITY;
        for &(d, cost) in &costs {
            let prev = i.checked_sub(d);
            let candidate = prev.map_or(0.0, |j| best[j]) - cost;
            if candidate > score {
                score = candidate;
                back[i] = prev;
            }
        }
        best[i] = score.max(0.0) + 0.055 + v;
    }

    let last = obs.len().saturating_sub(step.round_ties_even() as usize);
    let mut next = Some(last + argmax(&best[last..]));
    let mut times = Vec::new();
    while let Some(i) = next {
        times.push(i as f64 / FPS + ATTACK_DELAY);
        next = back[i];
    }
    times.reverse();

    // Smooth deviations from the grid without pulling the two ends inward.
    let drift: Vec<_> = times
        .iter()
        .enumerate()
        .map(|(i, t)| t - i as f64 * step / FPS)
        .collect();
    let smooth = gaussian(&drift, 1.7, Edge::Nearest);
    for i in 0..times.len() {
        times[i] += 0.66 * smooth[i] - 0.66 * drift[i];
    }
    let period = if times.len() > 1 {
        let spans: Vec<_> = times.windows(2).map(|t| t[1] - t[0]).collect();
        quantile(&spans, 0.5)
    } else {
        60.0 / bpm
    };
    if times[0] > 0.75 * period {
        times.insert(0, (times[0] - period).max(0.0));
    }
    let end = times[times.len() - 1];
    if duration - end > 1.18 * period {
        times.push(end + period);
    }
    times.retain(|&t| t < duration - 0.13 * period);
    (times, 60.0 / period, quality)
}

/// Track attacks on each beat and upbeat independently, excluding vocals.
pub(super) fn groove(edges: &[f64], music: &[f32], drums: Option<&[f32]>) -> Vec<[[f64; 2]; 2]> {
    let movement = mixed_flux(music, drums, 0.45);
    let reference = quantile(&movement, 0.985).max(0.09);
    let accent = |at: f64, span: f64| {
        let center = ((at - ATTACK_DELAY) * FPS).round_ties_even() as isize;
        let radius = (((0.16 * span).min(0.085) * FPS).round_ties_even() as isize).max(2);
        let lo = (center - radius).max(0) as usize;
        let hi = ((center + radius + 1).max(0) as usize).min(movement.len());
        if lo >= hi {
            return [0.0; 2];
        }
        let peak = lo + argmax(&movement[lo..hi]);
        let power = (movement[peak] / reference).min(1.0);
        let shift = (peak as isize - center) as f64 / FPS * power * 0.62;
        [round_to(power, 1_000.0), round_to(shift, 10_000.0)]
    };
    edges
        .windows(2)
        .map(|t| {
            let span = t[1] - t[0];
            [accent(t[0], span), accent(t[0] + span / 2.0, span)]
        })
        .collect()
}
