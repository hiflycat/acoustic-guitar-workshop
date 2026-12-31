use std::f64::consts::{PI, SQRT_2, TAU};

use super::{Frame, RATE};

// Direct form II transposed. The song buses are f32; the coefficients,
// accumulators and both delay elements stay in f64 across the entire track.
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z1: [f64; 2],
    z2: [f64; 2],
}

impl Biquad {
    fn new(b: [f64; 3], a: [f64; 3]) -> Self {
        Self {
            b: b.map(|c| c / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            z1: [0.0; 2],
            z2: [0.0; 2],
        }
    }

    fn butterworth(fc: f64, high: bool) -> Self {
        let k = (PI * fc / RATE as f64).tan();
        let k2 = k * k;
        let b = if high {
            [1.0, -2.0, 1.0]
        } else {
            [k2, 2.0 * k2, k2]
        };
        Self::new(
            b,
            [
                1.0 + SQRT_2 * k + k2,
                2.0 * (k2 - 1.0),
                1.0 - SQRT_2 * k + k2,
            ],
        )
    }

    // Unit DC gain: seed a low-pass as though a constant preceded the edge.
    fn prime(&mut self, first: [f64; 2]) {
        self.z1 = first.map(|v| v * (1.0 - self.b[0]));
        self.z2 = first.map(|v| v * (self.b[2] - self.a[1]));
    }

    #[inline]
    fn step(&mut self, input: [f64; 2]) -> [f64; 2] {
        let mut output = [0.0; 2];
        for ch in 0..2 {
            let x = input[ch];
            let y = self.b[0] * x + self.z1[ch];
            self.z1[ch] = self.b[1] * x - self.a[0] * y + self.z2[ch];
            self.z2[ch] = self.b[2] * x - self.a[1] * y;
            output[ch] = y;
        }
        output
    }

    fn apply(mut self, x: &mut [Frame]) {
        for frame in x {
            *frame = self.step(frame.map(f64::from)).map(|y| y as f32);
        }
    }
}

pub fn highpass(x: &mut [Frame], fc: f64) {
    Biquad::butterworth(fc, true).apply(x);
}

pub fn lowpass(x: &mut [Frame], fc: f64) {
    Biquad::butterworth(fc, false).apply(x);
}

pub fn equalize(x: &mut [Frame], fc: f64, db: f64, q: f64) {
    if db.abs() < 0.01 {
        return;
    }
    let a = 10.0_f64.powf(db / 40.0);
    let (sin, cos) = (TAU * fc / RATE as f64).sin_cos();
    let alpha = sin / (2.0 * q);
    let middle = -2.0 * cos;
    Biquad::new(
        [1.0 + a * alpha, middle, 1.0 - a * alpha],
        [1.0 + alpha / a, middle, 1.0 - alpha / a],
    )
    .apply(x);
}

fn reflect(edge: Frame, interior: Frame) -> [f64; 2] {
    [2.0 * edge[0] - interior[0], 2.0 * edge[1] - interior[1]].map(f64::from)
}

/// Blend with a zero-phase low-pass. The two passes use the same odd edge
/// extension (nine frames for one second-order section) as sosfiltfilt.
pub fn treble(x: &mut [Frame], fc: f64, db: f64) {
    if db.abs() < 0.01 || x.len() < 2 {
        return;
    }
    let mut filter = Biquad::butterworth(fc, false);
    let end = x.len() - 1;
    let pad = 9.min(end);
    filter.prime(reflect(x[0], x[pad]));
    for i in (1..=pad).rev() {
        filter.step(reflect(x[0], x[i]));
    }
    let mut forward = Vec::with_capacity(x.len() + pad);
    forward.extend(x.iter().map(|f| filter.step(f.map(f64::from))));
    for i in 1..=pad {
        forward.push(filter.step(reflect(x[end], x[end - i])));
    }

    filter.prime(forward[end + pad]);
    for &frame in forward[x.len()..].iter().rev() {
        filter.step(frame);
    }
    let gain = 10.0_f64.powf(db / 20.0);
    for (frame, y) in x.iter_mut().zip(forward).rev() {
        let low = filter.step(y);
        for ch in 0..2 {
            frame[ch] = (f64::from(frame[ch]) * gain + low[ch] * (1.0 - gain)) as f32;
        }
    }
}

/// Cubic interpolation at the recorded fret's constant tuning ratio. Compute
/// the phase once per stereo pair and leave the pick's pre-roll in the output.
pub(super) fn retune(x: &[Frame], cents: f64, ratio: f64, padding: usize) -> Vec<Frame> {
    if cents.abs() < 0.01 {
        let mut out = Vec::with_capacity(x.len() + padding);
        out.resize(padding, [0.0; 2]);
        out.extend_from_slice(x);
        return out;
    }
    let count = (x.len().saturating_sub(3) as f64 / ratio).ceil() as usize;
    let mut out = Vec::with_capacity(count + padding);
    out.resize(padding, [0.0; 2]);
    for i in 0..count {
        let phase = 1.0 + i as f64 * ratio;
        let j = (phase as usize).min(x.len() - 3);
        let t = phase - j as f64;
        let mut frame = [0.0; 2];
        for (ch, sample) in frame.iter_mut().enumerate() {
            let (l, a, b, r) = (x[j - 1][ch], x[j][ch], x[j + 1][ch], x[j + 2][ch]);
            let c1 = f64::from(b - l);
            let c2 = f64::from(2.0 * l - 5.0 * a + 4.0 * b - r);
            let c3 = f64::from(3.0 * (a - b) + r - l);
            *sample = (f64::from(a) + 0.5 * t * (c1 + t * (c2 + t * c3))) as f32;
        }
        out.push(frame);
    }
    out
}
