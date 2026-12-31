use std::f64::consts::FRAC_PI_2;

use anyhow::{Context, Result, ensure};

use super::{Audio, Clip, Frame, Note, RATE, Stroke, dsp::retune, equalize, highpass, treble};

const MS: usize = RATE / 1000;

fn gain(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

fn scale(x: &mut [Frame], level: f64) -> Result<()> {
    let level = level as f32;
    ensure!(level.is_finite() && level > 0.0, "采样电平无效");
    for frame in x {
        frame[0] *= level;
        frame[1] *= level;
        ensure!(frame[0].is_finite() && frame[1].is_finite(), "采样电平溢出");
    }
    Ok(())
}

fn fade_in(x: &mut [Frame]) {
    let step = FRAC_PI_2 / (x.len() - 1) as f64;
    for (i, frame) in x.iter_mut().enumerate() {
        let weight = (i as f64 * step).sin().powi(2);
        *frame = frame.map(|v| (f64::from(v) * weight) as f32);
    }
}

fn gate(x: &mut [Frame], rise: usize, fall: usize) -> Result<()> {
    ensure!(x.len() > rise + fall, "采样时长不足");
    fade_in(&mut x[..rise]);
    let tail = x.len() - fall;
    let step = FRAC_PI_2 / (fall - 1) as f64;
    for (i, frame) in x[tail..].iter_mut().enumerate() {
        let weight = (i as f64 * step).cos().powi(2);
        *frame = frame.map(|v| (f64::from(v) * weight) as f32);
    }
    Ok(())
}

// Remove only the side component correlated with the mid signal. Keep the
// separate microphones' timing and the remaining stereo difference.
fn perspective(x: &mut [Frame], width: f32) {
    let (mut cross, mut power) = (0.0, 0.0);
    for &[l, r] in x.iter() {
        let mid = (l + r) * 0.5;
        let side = (l - r) * 0.5;
        cross += f64::from(mid * side);
        power += f64::from(mid * mid);
    }
    let bias = (0.86 * cross / (power + 1e-10)) as f32;
    for frame in x {
        let mid = (frame[0] + frame[1]) * 0.5;
        let side = ((frame[0] - frame[1]) * 0.5 - bias * mid) * width;
        *frame = [mid + side, mid - side];
    }
}

fn power(x: &[Frame]) -> f64 {
    x.iter()
        .map(|[l, r]| f64::from(l * l) + f64::from(r * r))
        .sum::<f64>()
        / (2 * x.len()) as f64
}

/// Measure both the initial contact and the soundboard ring. Each window
/// contributes its own mean power, independently of the length of the tail.
fn level(x: &[Frame], offset: usize) -> Result<f64> {
    let ring = x.get(offset..).context("采样起音位置越界")?;
    ensure!(ring.len() > 290 * MS, "采样起音后的时长不足");
    let energy = 0.20 * power(&ring[..40 * MS])
        + 0.40 * power(&ring[40 * MS..142 * MS])
        + 0.29 * power(&ring[142 * MS..290 * MS])
        + 0.11 * power(&ring[290 * MS..ring.len().min(475 * MS)]);
    ensure!(energy.is_finite() && energy > 0.0, "采样没有有效声音");
    Ok(10.0 * (energy + 1e-12).log10())
}

fn note_offset(midi: i32) -> f64 {
    const CURVE: &[(i32, f64)] = &[
        (40, 0.68),
        (50, 0.13),
        (54, 0.05),
        (59, -0.58),
        (63, -0.55),
        (65, -0.63),
        (68, -1.13),
        (71, -1.7),
        (73, -2.0),
    ];
    for pair in CURVE.windows(2) {
        let ((a, x), (b, y)) = (pair[0], pair[1]);
        if midi <= b {
            return x + (y - x) * f64::from(midi - a) / f64::from(b - a);
        }
    }
    -2.0
}

pub(super) fn take(raw: &[Frame], note: &Note, midi: i32, key: &str) -> Result<Clip> {
    let cents = 100.0 * f64::from(midi - note.n) - note.c.clamp(-20.0, 20.0) * 0.66;
    let ratio = (cents / 1200.0).exp2();
    let attack = (note.on * MS as f64).round_ties_even() as usize;
    ensure!(attack < raw.len(), "采样起音位置越界");
    let start = attack.saturating_sub(39 * MS);
    let end = raw.len().min(attack + 4200 * MS);
    let mut x = retune(&raw[start..end], cents, ratio, 7 * MS);
    let offset = ((attack - start) as f64 / ratio).round_ties_even() as usize + 7 * MS;
    highpass(&mut x, 52.0);
    let hz = 440.0 * ((f64::from(midi) - 69.0) / 12.0).exp2();
    if note.n >= 59 {
        let reduction = 0.74 * (note.bands[5] + 22.0) + 0.003 * (note.cent - 740.0);
        treble(&mut x, 2240.0, -reduction.clamp(0.0, 13.0));
        high_string(&mut x, key, midi, hz, ratio, offset);
        perspective(&mut x, 0.76);
    } else {
        if matches!(note.n, 43 | 45 | 46 | 48) {
            equalize(&mut x, hz, -2.6, 1.55);
        }
        if matches!(note.n, 53 | 55 | 56) {
            equalize(&mut x, hz, -3.4, 1.95);
        }
        if note.n == 58 || key == "L3A_11" {
            treble(&mut x, 3100.0, -3.1);
        }
        if note.n == 40 {
            equalize(&mut x, 165.0, -1.76, 2.2);
        }
        if note.n == 56 && key != "L3A_11" {
            equalize(&mut x, hz, -1.75, 2.3);
        }
        if matches!(note.n, 45 | 46 | 48) {
            equalize(&mut x, hz, -1.64, 2.45);
        }
        perspective(&mut x, 0.95);
    }
    let db = -26.0 + note_offset(midi) - level(&x, offset)?;
    scale(&mut x, gain(db))?;
    fade_in(&mut x[..6 * MS]);
    Ok((x.into(), offset))
}

// Individual mic resonances and ringing partials are tied to the physical
// take. The fundamental and overtone frequencies follow the sounding note.
fn high_string(x: &mut [Frame], key: &str, midi: i32, hz: f64, ratio: f64, offset: usize) {
    let suffix = &key[4..];
    match suffix {
        "14" => {
            equalize(x, 100.0 * ratio, -4.6, 1.8);
            equalize(x, 197.0 * ratio, -2.6, 2.7);
        }
        "15" | "16" => equalize(x, 100.0 * ratio, -7.7, 1.8),
        _ => {}
    }
    match suffix {
        "16" => equalize(x, 3900.0, -4.2, 1.8),
        "15" => equalize(x, 3180.0, -3.3, 1.9),
        "20" => equalize(x, 3980.0, -3.0, 1.5),
        "13" => equalize(x, 2950.0, -1.35, 1.9),
        _ => {}
    }
    if matches!(midi, 66 | 68 | 69 | 71 | 73) {
        equalize(x, 2.0 * hz, -2.3, 2.2);
    }
    if suffix == "14" {
        match key {
            "L2A_14" => equalize(x, 4.0 * hz, -7.4, 3.6),
            "L2B_14" => equalize(x, 3.0 * hz, -5.65, 3.4),
            "L1B_14" => equalize(x, 3.0 * hz, -3.0, 3.5),
            _ => {}
        }
        equalize(x, hz, 2.1, 2.95);
    }
    if key == "L2B_16" {
        equalize(x, 3.0 * hz, -2.61, 3.0);
    }
    if suffix == "13" {
        equalize(x, hz, -4.26, 2.11);
        equalize(x, 3.0 * hz, 2.5, 1.88);
    }
    if matches!(midi, 66 | 68 | 69) && matches!(suffix, "B_03" | "B_02" | "18" | "B_04") {
        equalize(x, hz, -1.79, 2.66);
    }
    if midi == 71 && suffix == "21" {
        equalize(x, 2.0 * hz, -3.65, 3.8);
    }
    if key == "L2B_17" {
        equalize(x, hz, -2.1, 2.37);
    }
    if midi >= 59 {
        treble(x, 6860.0, -4.12);
    }
    if matches!(
        key,
        "L2B_II_04" | "L2B_15" | "L1B_14" | "L1A_14" | "L2B_16" | "L2A_B_03" | "L2B_B_03"
    ) {
        // Beyond seven widths the Gaussian is below f64 precision at unity.
        let center = offset + 8 * MS;
        for (i, frame) in x.iter_mut().take(center + 7 * 22 * MS).enumerate() {
            let t = (i as f64 - center as f64) / (22 * MS) as f64;
            let weight = gain(-1.91 * (-t * t).exp());
            *frame = frame.map(|v| (f64::from(v) * weight) as f32);
        }
    }
}

pub(super) fn cutoff(mut x: Vec<Frame>) -> Result<Audio> {
    x.truncate(231 * MS);
    highpass(&mut x, 93.0);
    treble(&mut x, 2450.0, -4.1);
    gate(&mut x, 5 * MS, 77 * MS)?;
    perspective(&mut x, 0.70);
    let rms = power(&x[..49 * MS]).sqrt();
    scale(&mut x, gain(-26.0) / rms)?;
    Ok(x.into())
}

pub(super) fn brush(raw: &[Frame], stroke: &Stroke, mode: usize) -> Result<Clip> {
    let advance = match stroke.name.as_str() {
        "E-11" => -12.0,
        "E-22" => 39.0,
        "A-4" => -5.0,
        "G#m-11" => -23.0,
        "C#m-19" => 21.0,
        "B-1" => -3.0,
        _ => 0.0,
    };
    let attack = ((stroke.attack + advance) * MS as f64).round_ties_even() as usize;
    let before = 28 * MS;
    ensure!(
        (before..raw.len()).contains(&attack),
        "扫弦采样起音位置越界"
    );
    let cents = -0.74 * stroke.tuning - 0.26 * stroke.avg + 0.7;
    ensure!(cents.abs() <= 1200.0, "扫弦采样调音值无效");
    let ratio = (cents / 1200.0).exp2();
    let end = raw.len().min(attack + 1910 * MS);
    let mut x = retune(&raw[attack - before..end], cents, ratio, 0);
    let offset = (before as f64 / ratio).round_ties_even() as usize;

    // Return strokes brush only the top courses.
    highpass(&mut x, [65.0, 140.0, 207.0][mode]);
    match stroke.ch.as_str() {
        "B" => equalize(&mut x, 124.0, if mode == 0 { -3.6 } else { -5.7 }, 1.9),
        "E" => equalize(&mut x, 124.0, -4.1, 2.1),
        "A" => equalize(&mut x, 220.0, -2.85, 2.2),
        "G#m" => equalize(&mut x, 210.0, -1.15, 1.9),
        "C#m" => equalize(&mut x, 139.0, -1.72, 1.9),
        _ => {}
    }
    if matches!(stroke.ch.as_str(), "B" | "E" | "G#m") {
        equalize(&mut x, 247.0, if mode == 2 { -1.75 } else { -1.2 }, 2.5);
    }
    if mode == 2 {
        treble(&mut x, 4900.0, -1.7);
    }
    treble(&mut x, 6500.0, -1.35);
    treble(&mut x, 11600.0, -5.0);
    let db = -26.0 - level(&x, offset)?;
    scale(&mut x, gain(db))?;
    Ok((x.into(), offset))
}

pub(super) fn room(raw: &[Frame]) -> Result<Vec<Frame>> {
    let (mut peak, mut start) = (0.0_f32, 0);
    for (i, &[l, r]) in raw.iter().enumerate() {
        let magnitude = l.abs().max(r.abs());
        if magnitude > peak {
            (peak, start) = (magnitude, i);
        }
    }
    let mut x = raw[start..raw.len().min(start + 186 * MS)].to_vec();
    // Suppress the direct path, retain only the early reflections.
    ensure!(x.len() > 3 * MS, "房间响应过短");
    x[..3 * MS].fill([0.0; 2]);
    highpass(&mut x, 150.0);
    treble(&mut x, 3700.0, -5.1);
    gate(&mut x, 7 * MS, 71 * MS)?;
    for ch in 0..2 {
        let norm = x
            .iter()
            .map(|f| f64::from(f[ch]).powi(2))
            .sum::<f64>()
            .sqrt();
        ensure!(norm.is_finite() && norm > 0.0, "房间响应无效");
        for frame in &mut x {
            frame[ch] = (f64::from(frame[ch]) / norm) as f32;
        }
    }
    Ok(x)
}
