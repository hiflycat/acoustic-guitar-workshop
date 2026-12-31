use rayon::prelude::*;
use std::f64::consts::TAU;

use super::SR;

pub(super) fn std_dev(wave: &[f32]) -> f64 {
    if wave.is_empty() {
        return 0.0;
    }
    let mean = wave.iter().map(|&x| x as f64).sum::<f64>() / wave.len() as f64;
    let variance = wave.iter().map(|&x| (x as f64 - mean).powi(2)).sum::<f64>();
    (variance / wave.len() as f64).sqrt()
}

pub(super) fn quantile(values: &[f64], q: f64) -> f64 {
    let mut a = values.to_vec();
    let pos = q * (a.len() - 1) as f64;
    let (_, &mut lower, upper) = a.select_nth_unstable_by(pos as usize, f64::total_cmp);
    if pos.fract() == 0.0 {
        lower
    } else {
        let next = upper.iter().copied().fold(f64::INFINITY, f64::min);
        lower + pos.fract() * (next - lower)
    }
}

pub(super) fn interp(s: f64, x: &[f64], y: &[f64]) -> f64 {
    let k = x.partition_point(|&at| at <= s);
    if k == 0 {
        y[0]
    } else if k == x.len() {
        y[k - 1]
    } else {
        y[k - 1] + (s - x[k - 1]) * (y[k] - y[k - 1]) / (x[k] - x[k - 1])
    }
}

pub(super) fn hann(i: usize, len: usize) -> f64 {
    0.5 - 0.5 * (TAU * i as f64 / (len - 1) as f64).cos()
}

/// Offset and samples inside a centred, zero-padded window.
pub(super) fn frame(wave: &[f32], at: f64, width: usize) -> (usize, &[f32]) {
    let center = (at * SR as f64).round_ties_even() as usize;
    let skip = (width / 2).saturating_sub(center);
    let left = center.saturating_sub(width / 2).min(wave.len());
    let right = (left + width - skip).min(wave.len());
    (skip, &wave[left..right])
}

fn reflect(i: isize, n: usize) -> usize {
    if (i as usize) < n {
        return i as usize;
    }
    let j = i.rem_euclid(2 * n as isize) as usize;
    j.min(2 * n - 1 - j)
}

// Half-sample symmetric extension, including tracks shorter than a kernel.
pub(super) fn gaussian_rows<const N: usize>(x: &[[f64; N]], sigma: f64) -> Vec<[f64; N]> {
    let radius = (4.0 * sigma).round() as isize;
    let mut kernel: Vec<_> = (-radius..=radius)
        .map(|k| (-0.5 * (k as f64 / sigma).powi(2)).exp())
        .collect();
    let sum = kernel.iter().sum::<f64>();
    for weight in &mut kernel {
        *weight /= sum;
    }
    (0..x.len())
        .into_par_iter()
        .with_min_len(if N == 1 { 2048 } else { 128 })
        .map(|i| {
            let mut out = [0.0; N];
            for (k, &weight) in kernel.iter().enumerate() {
                let row = &x[reflect(i as isize + k as isize - radius, x.len())];
                for j in 0..N {
                    out[j] += row[j] * weight;
                }
            }
            out
        })
        .collect()
}

pub(super) fn gaussian(x: &[f64], sigma: f64) -> Vec<f64> {
    gaussian_rows(x.as_chunks::<1>().0, sigma).into_flattened()
}

pub(super) fn max_filter<T: Copy + PartialOrd>(x: &[T], left: usize, right: usize) -> Vec<T> {
    (0..x.len())
        .map(|i| {
            let mut best = x[i];
            for k in i as isize - left as isize..=(i + right) as isize {
                let v = x[reflect(k, x.len())];
                if v > best {
                    best = v;
                }
            }
            best
        })
        .collect()
}

/// Pick centres of local maxima, resolving spacing by height before testing
/// prominence. A higher peak bounds the search for the foot on either side.
pub(super) fn peaks(x: &[f64], height: f64, distance: usize, prominence: f64) -> Vec<usize> {
    let mut candidates = Vec::new();
    let mut i = 1;
    while i + 1 < x.len() {
        if x[i] >= height && x[i] > x[i - 1] {
            let start = i;
            while i + 1 < x.len() && x[i + 1] == x[start] {
                i += 1;
            }
            if i + 1 < x.len() && x[i + 1] < x[i] {
                candidates.push((start + i) / 2);
            }
        }
        i += 1;
    }
    candidates.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    let mut covered = vec![false; x.len()];
    let mut result = Vec::new();
    for &i in candidates.iter().rev() {
        if covered[i] {
            continue;
        }
        covered[i.saturating_sub(distance - 1)..(i + distance).min(x.len())].fill(true);
        if prominence > 0.0 {
            let left = x[..i]
                .iter()
                .rev()
                .copied()
                .take_while(|&v| v <= x[i])
                .fold(x[i], f64::min);
            let right = x[i + 1..]
                .iter()
                .copied()
                .take_while(|&v| v <= x[i])
                .fold(x[i], f64::min);
            if x[i] - left.max(right) < prominence {
                continue;
            }
        }
        result.push(i);
    }
    result.sort_unstable();
    result
}
