use super::signal::{frame, gaussian_rows, hann, interp, quantile};
use super::{LOW, PITCHES, Part, SR, Track, in_scale, index, time, voice};
use rayon::prelude::*;
use realfft::RealFftPlanner;
use rustfft::num_complex::Complex32;
use std::array;

type Row = [f64; PITCHES];
const NFFT: usize = 4096;
const SUBDIVISIONS: usize = 16;

struct Comb {
    bins: [[[usize; 6]; 3]; PITCHES],
    used: Vec<usize>,
    part: Part,
}

impl Comb {
    fn new(offset: f64, part: Part) -> Self {
        let mut active = [false; NFFT / 2];
        let bins = array::from_fn(|p| {
            [-0.28, 0.0, 0.28].map(|delta| {
                let midi = (LOW + p as i32) as f64 + delta + offset;
                let hz = 440.0 * ((midi - 69.0) / 12.0).exp2();
                array::from_fn(|k| {
                    let bin = hz * (k + 1) as f64 * NFFT as f64 / SR as f64;
                    let j = (bin.round_ties_even() as usize).clamp(1, NFFT / 2);
                    if j < NFFT / 2 {
                        active[j] = true;
                    }
                    j
                })
            })
        });
        let used = (1..NFFT / 2).filter(|&j| active[j]).collect();
        Self { bins, used, part }
    }

    fn salience(&self, spectrum: &mut [Complex32]) -> Row {
        // Compress each audible FFT bin once, even when several combs share it.
        let exponent = if self.part == Part::Voice { 0.68 } else { 0.87 };
        for &j in &self.used {
            spectrum[j].re = spectrum[j].norm().powf(exponent);
        }
        spectrum[NFFT / 2].re = 0.0;
        let mut sal = [0.0_f32; PITCHES];
        for (s, bins) in sal.iter_mut().zip(&self.bins) {
            if self.part == Part::Voice {
                // A vowel supplies a series with one common tuning.
                for detuned in bins {
                    let [a, b, c, d, e, f] = detuned.map(|j| spectrum[j].re);
                    let series = a + 0.78 * b + 0.62 * c + 0.52 * d + 0.38 * e + 0.30 * f;
                    *s = s.max(series + 0.51 * a.min(b) + 0.25 * a);
                }
            } else {
                // String partials can detune independently. In a solo require
                // a fundamental even if its second harmonic is much louder.
                let [a, b, c, d, e, f] = array::from_fn(|k| {
                    spectrum[bins[0][k]]
                        .re
                        .max(spectrum[bins[1][k]].re)
                        .max(spectrum[bins[2][k]].re)
                });
                let upper = 0.64 * b + 0.49 * c + 0.38 * d + 0.26 * e + 0.19 * f;
                *s = if self.part == Part::Solo {
                    1.36 * a + upper.min(1.6 * a) + 0.22 * a.min(b)
                } else {
                    a + upper + 0.85 * a + 0.51 * a.min(b)
                };
            }
        }
        if self.part == Part::Fill {
            let original = sal;
            for (j, s) in sal.iter_mut().enumerate() {
                if j + 12 < PITCHES {
                    *s += 0.68 * original[j + 12];
                }
                if j >= 12 {
                    *s += 0.32 * original[j - 12];
                }
                if j + 24 < PITCHES {
                    *s += 0.46 * original[j + 24];
                }
            }
        }
        let peak = sal.iter().copied().fold(0.0, f32::max);
        sal.map(|v| (v / (peak + 1e-6)) as f64)
    }
}

fn harmonic_map(wave: &[f32], frames: usize, part: Part, offset: f64) -> (Vec<Row>, Vec<f64>) {
    let width = if part == Part::Voice { 1024 } else { 1536 };
    let window: Vec<_> = (0..width).map(|i| hann(i, width) as f32).collect();
    let comb = Comb::new(offset, part);
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(NFFT);
    let mut sal = vec![[0.0; PITCHES]; frames];
    let mut level = vec![0.0; frames];
    sal.par_iter_mut()
        .zip(&mut level)
        .enumerate()
        .with_min_len(32)
        .for_each_init(
            || {
                (
                    fft.make_input_vec(),
                    fft.make_output_vec(),
                    fft.make_scratch_vec(),
                )
            },
            |(input, spectrum, scratch), (i, (row, rms))| {
                let (skip, x) = frame(wave, time(i), width);
                let energy = x.iter().map(|&s| (s * s) as f64).sum::<f64>();
                *rms = (energy / width as f64).sqrt();
                if energy > 0.0 {
                    input.fill(0.0);
                    for (j, &s) in x.iter().enumerate() {
                        input[skip + j] = s * window[skip + j];
                    }
                    fft.process_with_scratch(input, spectrum, scratch).unwrap();
                    *row = comb.salience(spectrum);
                }
            },
        );
    (gaussian_rows(&sal, 1.25), level)
}

fn maximum(row: &Row) -> f64 {
    row.iter().copied().fold(0.0, f64::max)
}

// Locate similar phrases from seven adjacent beats. Only relative pitch scores
// are shared: a repeat cannot supply a new attack, timing, or level.
fn reinforce(sal: &mut [Row], grid: &[f64], loud: &[f64], mask: &[Row]) {
    let count = grid.len() - 1;
    let mut samples = Vec::with_capacity(count * SUBDIVISIONS);
    let mut bank = vec![[0.0; 4 * PITCHES]; count];
    for (beat, pair) in grid.windows(2).enumerate() {
        for k in 0..SUBDIVISIONS {
            let at = pair[0] + (pair[1] - pair[0]) * k as f64 / SUBDIVISIONS as f64;
            let i = index(at).min(sal.len() - 1);
            let energy = ((loud[i] + 26.0) / 20.0).clamp(0.0, 1.0);
            samples.push(sal[i].map(|s| s * energy));
            let offset = k / 4 * PITCHES;
            for (p, &s) in sal[i].iter().enumerate() {
                bank[beat][offset + p] += (s - 0.64).max(0.0).powf(1.3) * energy / 4.0;
            }
        }
    }

    // The similarity matrix is symmetric. Only compute its lower triangle.
    let mut sim = vec![0.0; count * count];
    sim.par_chunks_mut(count).enumerate().for_each(|(i, row)| {
        for j in 0..=i {
            row[j] = bank[i]
                .iter()
                .zip(&bank[j])
                .map(|(x, y)| x * y)
                .sum::<f64>();
        }
    });
    let kernel = |i: usize, j: usize| {
        let (a, b) = (i.max(j), i.min(j));
        let start = -(b.min(3) as isize);
        let end = (count - a - 1).min(3) as isize;
        (start..=end)
            .map(|d| {
                let slot = a.wrapping_add_signed(d) * count + b.wrapping_add_signed(d);
                sim[slot] * (1.0 - d.abs() as f64 * 0.17)
            })
            .sum::<f64>()
    };
    let norm: Vec<_> = (0..count).map(|i| (kernel(i, i) + 1e-7).sqrt()).collect();
    let mut conf = vec![0.0_f64; count];
    let mut alt = vec![[0.0; PITCHES]; samples.len()];
    alt.par_chunks_mut(SUBDIVISIONS)
        .zip(&mut conf)
        .enumerate()
        .for_each(|(i, (out, best))| {
            let mut total = 1e-7;
            for j in 0..count {
                if i.abs_diff(j) < 5 {
                    continue;
                }
                let similarity = kernel(i, j) / (norm[i] * norm[j]);
                if similarity <= 0.495 {
                    continue;
                }
                let weight = ((similarity - 0.495) / 0.22).min(1.0).powf(1.2);
                *best = best.max(weight);
                total += weight;
                for (row, sample) in out.iter_mut().zip(&samples[j * SUBDIVISIONS..]) {
                    for p in 0..PITCHES {
                        row[p] += weight * sample[p];
                    }
                }
            }
            for row in out {
                for v in row {
                    *v /= total;
                }
            }
        });
    if conf.iter().all(|&c| c == 0.0) {
        return;
    }
    let alt = gaussian_rows(&alt, 0.77);
    // A singer can vary a repeat; preserve stable local deviations.
    let support = gaussian_rows(mask, 3.1);
    let positions: Vec<_> = (0..=count).map(|b| (b * SUBDIVISIONS) as f64).collect();
    for (i, row) in sal.iter_mut().enumerate() {
        let target =
            (interp(time(i), grid, &positions).round_ties_even() as usize).min(alt.len() - 1);
        let peak = maximum(&alt[target]);
        let local = ((maximum(&support[i]) - 0.61) * 1.65).clamp(0.0, 0.5);
        let alpha = 0.76
            * conf[target / SUBDIVISIONS]
            * ((loud[i] + 29.0) / 9.0).clamp(0.0, 1.0)
            * (peak / 0.8).min(1.0)
            * (1.0 - local);
        let gain = maximum(row) / (peak + 1e-6);
        for (s, &other) in row.iter_mut().zip(&alt[target]) {
            *s += alpha * (other * gain - *s);
        }
    }
}

fn add_voice(
    sal: &mut [Row],
    pitches: &[voice::Pitch],
    tonal: &[bool; PITCHES],
    grid: &[f64],
    loud: &[f64],
) {
    let repeating = (18..=1300).contains(&(grid.len() - 1));
    let mut masks = Vec::new();
    let bias: Row = array::from_fn(|p| {
        let m = LOW + p as i32;
        0.294 * f64::from(tonal[p]) - 0.02 * (45 - m).max(0) as f64 - 0.024 * (m - 79).max(0) as f64
    });
    for (row, pitch) in sal.iter_mut().zip(pitches) {
        let mask: Row = array::from_fn(|p| {
            let delta = pitch.midi - (LOW + p as i32) as f64;
            (-0.5 * (delta / 0.66).powi(2)).exp() * pitch.strength
        });
        for p in 0..PITCHES {
            let octave = mask[(p + 12) % PITCHES].max(mask[(p + PITCHES - 12) % PITCHES]);
            row[p] += 0.68 * mask[p] + 0.125 * octave + bias[p];
        }
        if repeating {
            masks.push(mask);
        }
    }
    if repeating {
        reinforce(sal, grid, loud, &masks);
    }
}

fn add_instrument(sal: &mut [Row], part: Part, tonal: &[bool; PITCHES]) {
    let weight: Row = array::from_fn(|p| {
        if part == Part::Solo {
            return 1.0;
        }
        interp(
            (LOW + p as i32) as f64,
            &[40., 46., 51., 56., 62., 67., 73., 82., 88.],
            &[0.30, 0.46, 0.65, 0.92, 1.0, 1.10, 1.08, 0.96, 0.92],
        )
    });
    for row in sal {
        for p in 0..PITCHES {
            row[p] = row[p] * weight[p] + 0.130 * f64::from(tonal[p]);
        }
    }
}

// Viterbi path over pitches plus state 0 (silence). The change penalty for
// a single semitone gives a passing chromatic note time to establish itself.
fn decode(sal: &[Row], loud: &[f64], pitches: &[voice::Pitch]) -> Vec<i32> {
    const STATES: usize = PITCHES + 1;
    let voice = !pitches.is_empty();
    let (silence, step, neighbor, threshold, floor) = if voice {
        (1.54, 1.81, 0.34, 0.985, 27.0)
    } else {
        (0.91, 1.04, 0.23, 0.775, 36.0)
    };
    let transition: [[f32; STATES]; STATES] = array::from_fn(|i| {
        array::from_fn(|j| {
            let d = i.abs_diff(j);
            if d == 0 {
                0.0
            } else if i == 0 || j == 0 {
                silence
            } else {
                (step + d.min(10) as f64 * 0.083 + if d == 1 { neighbor } else { 0.0 }) as f32
            }
        })
    });
    let mut route = vec![[0_u8; STATES]; sal.len()];
    let mut prev = [0.0_f32; STATES];
    for (i, row) in sal.iter().enumerate() {
        let mut best = [0.0; STATES];
        if i != 0 {
            best.fill(f32::NEG_INFINITY);
            for k in 0..STATES {
                for j in 0..STATES {
                    let score = prev[k] - transition[k][j];
                    if score > best[j] {
                        best[j] = score;
                        route[i][j] = k as u8;
                    }
                }
            }
        }
        let weight = ((loud[i] + floor) / 11.0).clamp(0.0, 1.0);
        let unvoiced = voice && pitches[i].strength == 0.0;
        let penalty = threshold + (1.0 - weight) * 1.5 + 0.31 * f64::from(unvoiced);
        for (value, &s) in best[1..].iter_mut().zip(row) {
            *value += (s - penalty) as f32;
        }
        prev = best;
    }
    let mut state = (0..STATES)
        .min_by(|&a, &b| prev[b].total_cmp(&prev[a]))
        .unwrap();
    let mut seq = vec![0; sal.len()];
    for i in (0..seq.len()).rev() {
        if state != 0 {
            seq[i] = LOW + state as i32 - 1;
        }
        state = route[i][state] as usize;
    }
    seq
}

pub(super) fn follow(
    wave: &[f32],
    part: Part,
    key: usize,
    offset: f64,
    grid: &[f64],
    compensation: &[f64],
) -> Track {
    let (mut sal, levels) = harmonic_map(wave, compensation.len(), part, offset);
    let peak = levels.iter().copied().fold(0.0, f64::max);
    let reference = quantile(&levels, 0.94).max(peak * 0.11).max(1e-7);
    let loud: Vec<_> = levels
        .iter()
        .zip(compensation)
        .map(|(v, gain)| 20.0 * (v / reference + 1e-8).log10() + gain)
        .collect();
    let tonal = array::from_fn(|p| in_scale(LOW + p as i32, key));
    let mut pitches = Vec::new();
    if part == Part::Voice {
        pitches = voice::trace(wave, &levels, offset);
        add_voice(&mut sal, &pitches, &tonal, grid, &loud);
    } else {
        add_instrument(&mut sal, part, &tonal);
    }
    let seq = decode(&sal, &loud, &pitches);
    let f0 = pitches
        .into_iter()
        .map(|p| if p.strength > 0.50 { p.midi } else { 0.0 })
        .collect();
    Track { seq, loud, f0 }
}
