//! Monophonic pitch from window-corrected autocorrelation. Track the strongest
//! continuous sequence of periods before combining it with harmonic salience.

use super::signal::hann;
use super::{SR, time};
use rayon::prelude::*;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex64;
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

const HOP: f64 = 0.010;
const FLOOR: usize = 78;
const CEILING: f64 = 790.0;
const PERIOD: usize = SR / FLOOR;
const WIDTH: usize = (3 * SR / FLOOR / 2 - 1) * 2;
const FFT: usize = 1024;
const DEPTH: usize = 70;
const PHASES: usize = 32;
const VOICING: f64 = 0.40;
const SILENCE: f64 = 0.004;
const OCTAVE_COST: f64 = 0.027;
const JUMP_COST: f64 = 0.29;
const SWITCH_COST: f64 = 0.14;
const MAX_CANDIDATES: usize = 15;

#[derive(Clone, Copy, Default)]
pub(super) struct Pitch {
    pub midi: f64,
    pub strength: f64,
}

struct Candidate {
    pitch: Pitch,
    score: f64,
    prev: usize,
}

struct Correlator {
    forward: Arc<dyn RealToComplex<f64>>,
    inverse: Arc<dyn ComplexToReal<f64>>,
    window: [f64; WIDTH],
    correction: Vec<f64>,
    sinc: Vec<[f64; 2 * DEPTH]>,
}

struct Buffers {
    input: Vec<f64>,
    power: Vec<Complex64>,
    corr: Vec<f64>,
    scratch: Vec<Complex64>,
}

impl Correlator {
    fn new() -> Self {
        let mut planner = RealFftPlanner::new();
        let mut ac = Self {
            forward: planner.plan_fft_forward(FFT),
            inverse: planner.plan_fft_inverse(FFT),
            window: std::array::from_fn(|j| hann(j + 1, WIDTH + 2)),
            correction: Vec::new(),
            // Windowed sinc kernels for fractional lags. Apply these to the
            // corrected correlation so even a noisy peak retains its shape.
            sinc: (1..PHASES)
                .map(|phase| {
                    let fraction = phase as f64 / PHASES as f64;
                    std::array::from_fn(|i| {
                        let d = fraction + DEPTH as f64 - 1.0 - i as f64;
                        let radius = DEPTH as f64 + if d > 0.0 { fraction } else { 1.0 - fraction };
                        let angle = PI * d;
                        (angle.sin() / angle) * (0.5 + 0.5 * (angle / radius).cos())
                    })
                })
                .collect(),
        };
        let mut b = ac.buffers();
        b.input[..WIDTH].copy_from_slice(&ac.window);
        ac.correlate(&mut b);
        // Window overlap shrinks with lag. Remove that bias so a longer
        // period of the same vowel is not penalised just for its duration.
        ac.correction = b.corr[..=PERIOD + DEPTH]
            .iter()
            .map(|&v| b.corr[0] / v)
            .collect();
        ac
    }

    fn buffers(&self) -> Buffers {
        Buffers {
            input: self.forward.make_input_vec(),
            power: self.inverse.make_input_vec(),
            corr: self.inverse.make_output_vec(),
            scratch: vec![
                Complex64::default();
                self.forward
                    .get_scratch_len()
                    .max(self.inverse.get_scratch_len())
            ],
        }
    }

    fn correlate(&self, b: &mut Buffers) {
        b.input[WIDTH..].fill(0.0);
        self.forward
            .process_with_scratch(&mut b.input, &mut b.power, &mut b.scratch)
            .unwrap();
        for z in &mut b.power {
            *z = Complex64::new(z.norm_sqr(), 0.0);
        }
        self.inverse
            .process_with_scratch(&mut b.power, &mut b.corr, &mut b.scratch)
            .unwrap();
    }

    /// Search within one sample of the integer peak, halving the spacing
    /// before a final parabolic fit to the three nearest interpolated values.
    fn refine(&self, r: &[f64], k: usize) -> (f64, f64) {
        let value = |x: usize| {
            let bin = x / PHASES;
            let phase = x % PHASES;
            if phase == 0 {
                return r[bin];
            }
            let samples = &r[bin + 1 - DEPTH..=bin + DEPTH];
            samples
                .iter()
                .zip(&self.sinc[phase - 1])
                .map(|(s, w)| s * w)
                .sum()
        };
        let mut x = k * PHASES;
        let mut y = r[k];
        let mut step = PHASES / 2;
        while step != 0 {
            let left = value(x - step);
            let right = value(x + step);
            if left > y && left >= right {
                x -= step;
                y = left;
            } else if right > y {
                x += step;
                y = right;
            }
            step /= 2;
        }
        let left = value(x - 1);
        let right = value(x + 1);
        let curvature = (2.0 * y - left - right).max(f64::EPSILON);
        let fraction = (0.5 * (right - left) / curvature).clamp(-0.5, 0.5);
        let lag = (x as f64 + fraction) / PHASES as f64 - DEPTH as f64;
        let strength = y + 0.25 * fraction * (right - left);
        (SR as f64 / lag, strength.min(strength.recip()))
    }

    fn candidates(
        &self,
        b: &mut Buffers,
        wave: &[f32],
        center: usize,
        peak: f64,
    ) -> Vec<Candidate> {
        let dc = wave[center - PERIOD..center + PERIOD]
            .iter()
            .map(|&x| x as f64)
            .sum::<f64>()
            / (PERIOD * 2) as f64;
        let first = center - WIDTH / 2;
        for j in 0..WIDTH {
            b.input[j] = (wave[first + j] as f64 - dc) * self.window[j];
        }
        let half = PERIOD / 2 + 1;
        let local = b.input[WIDTH / 2 - half..WIDTH / 2 + half]
            .iter()
            .map(|x| x.abs())
            .fold(0.0, f64::max);
        let intensity = (local / peak).min(1.0);
        let mut candidates = vec![Candidate {
            pitch: Pitch::default(),
            score: VOICING + (2.0 - intensity * (1.0 + VOICING) / SILENCE).max(0.0),
            prev: 0,
        }];
        if local == 0.0 {
            return candidates;
        }
        self.correlate(b);
        let norm = b.corr[0];
        // Autocorrelation is even. Mirror the negative lags needed for
        // sinc interpolation around the shortest candidate periods.
        let mut r = [0.0; PERIOD + 2 * DEPTH + 1];
        for (i, value) in r.iter_mut().enumerate() {
            let lag = i.abs_diff(DEPTH);
            *value = b.corr[lag] * self.correction[lag] / norm;
        }
        for lag in 2..=PERIOD {
            let k = lag + DEPTH;
            if r[k] <= VOICING / 2.0 || r[k] <= r[k - 1] || r[k] < r[k + 1] {
                continue;
            }
            let (freq, strength) = self.refine(&r, k);
            if freq >= CEILING {
                continue;
            }
            candidates.push(Candidate {
                pitch: Pitch {
                    midi: 69.0 + 12.0 * (freq / 440.0).log2(),
                    strength,
                },
                score: strength - OCTAVE_COST * (CEILING / freq).log2(),
                prev: 0,
            });
        }
        if candidates.len() > MAX_CANDIDATES {
            candidates[1..].sort_by(|a, b| b.score.total_cmp(&a.score));
            candidates.truncate(MAX_CANDIDATES);
        }
        candidates
    }
}

fn path(mut frames: Vec<Vec<Candidate>>) -> Vec<Pitch> {
    for i in 1..frames.len() {
        let (earlier, later) = frames.split_at_mut(i);
        for candidate in &mut later[0] {
            let mut best = f64::NEG_INFINITY;
            for (j, old) in earlier[i - 1].iter().enumerate() {
                let cost = match (old.pitch.strength == 0.0, candidate.pitch.strength == 0.0) {
                    (true, true) => 0.0,
                    (false, false) => {
                        JUMP_COST * (old.pitch.midi - candidate.pitch.midi).abs() / 12.0
                    }
                    _ => SWITCH_COST,
                };
                if old.score - cost > best {
                    best = old.score - cost;
                    candidate.prev = j;
                }
            }
            candidate.score += best;
        }
    }
    let last = frames.last().unwrap();
    let mut j = (0..last.len())
        .min_by(|&a, &b| last[b].score.total_cmp(&last[a].score))
        .unwrap();
    let mut out = vec![Pitch::default(); frames.len()];
    for i in (0..frames.len()).rev() {
        out[i] = frames[i][j].pitch;
        j = frames[i][j].prev;
    }
    out
}

pub(super) fn trace(wave: &[f32], levels: &[f64], offset: f64) -> Vec<Pitch> {
    let duration = wave.len() as f64 * (1.0 / SR as f64);
    let span = 3.0 / FLOOR as f64;
    if duration < span {
        return vec![Pitch::default(); levels.len()];
    }
    let mean = wave.iter().map(|&s| s as f64).sum::<f64>() / wave.len() as f64;
    let peak = wave
        .iter()
        .map(|&s| (s as f64 - mean).abs())
        .fold(0.0, f64::max);
    if peak == 0.0 {
        return vec![Pitch::default(); levels.len()];
    }
    // Fit equally spaced complete analysis windows symmetrically about the
    // recording midpoint. Map the 10 ms pitch grid to the 15 ms contour grid.
    let count = 1 + ((duration - span) / HOP).floor() as usize;
    let first = 0.5 * (duration - count as f64 * HOP) + 0.5 * HOP;
    // A 15 ms frame can land exactly halfway between two pitch frames.
    // Use a single rounding for each centre before breaking those ties.
    let centers: Vec<_> = (0..count).map(|i| (i as f64).mul_add(HOP, first)).collect();
    let ac = Correlator::new();
    let sample_step = 1.0 / SR as f64;
    let frames = centers
        .par_iter()
        .with_min_len(32)
        .map_init(
            || ac.buffers(),
            |b, t| {
                // Samples are centred half a sample after the audio boundary.
                let center = ((t - 0.5 * sample_step) / sample_step + 1.0).floor() as usize;
                ac.candidates(b, wave, center, peak)
            },
        )
        .collect();
    let path = path(frames);
    let mut pitches = Vec::with_capacity(levels.len());
    let threshold = (0.11 * levels.iter().copied().fold(0.0, f64::max)).max(1e-6);
    let mut phase = Complex64::default();
    let mut strong = 0;
    for (i, &level) in levels.iter().enumerate() {
        let k = centers
            .partition_point(|&t| t < time(i) + HOP / 2.0)
            .saturating_sub(1);
        let mut p = path[k];
        p.midi -= offset;
        if p.strength > 0.85 && level > threshold {
            phase += Complex64::from_polar(1.0, TAU * p.midi);
            strong += 1;
        }
        pitches.push(p);
    }
    // Estimate singer-specific detuning only when reliable vowels agree.
    if strong > 80 {
        phase /= strong as f64;
        let correction = (phase.arg() / TAU).clamp(-0.23, 0.23) * (phase.norm() * 4.5).min(1.0);
        for p in &mut pitches {
            p.midi -= correction;
        }
    }
    pitches
}
