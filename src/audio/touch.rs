//! Isolated hand movements: SpeedY #8399 and shatterstars #572480 (CC0).
//! Times below mark single slips or contacts on the source recordings.

use std::f64::consts::PI;
use std::path::Path;

use anyhow::{Result, ensure};
use rustfft::num_complex::Complex64;

use super::{Buses, Frame, RATE, bank, db, frames, gain, pan, position, rise};
use crate::arranger::Random;
use crate::plan::Touch;

type Region = (f64, f64);

const CRISP: &[Region] = &[
    (0.077, 0.276),
    (16.654, 16.838),
    (45.955, 46.134),
    (46.353, 46.580),
    (49.786, 49.957),
    (56.102, 56.331),
    (57.248, 57.474),
    (59.908, 60.098),
    (63.002, 63.157),
    (73.872, 74.058),
    (85.156, 85.282),
    (85.293, 85.486),
    (86.798, 87.020),
    (89.523, 89.765),
    (93.464, 93.639),
    (95.301, 95.501),
    (99.061, 99.293),
    (100.734, 100.969),
    (105.073, 105.303),
    (106.518, 106.776),
    (117.630, 117.858),
    (119.610, 119.837),
    (120.185, 120.384),
    (123.997, 124.191),
    (129.912, 130.110),
    (131.902, 132.102),
];

const MILD: &[Region] = &[
    (2.896, 3.061),
    (4.436, 4.587),
    (6.354, 6.486),
    (8.839, 8.983),
    (12.445, 12.604),
    (14.325, 14.491),
    (14.932, 15.108),
    (16.496, 16.639),
    (18.157, 18.290),
    (18.348, 18.482),
    (19.037, 19.183),
    (22.209, 22.366),
    (27.031, 27.177),
    (28.657, 28.812),
    (45.480, 45.669),
    (53.328, 53.443),
    (54.481, 54.610),
    (57.086, 57.246),
    (59.438, 59.606),
    (62.679, 62.821),
    (66.227, 66.380),
    (66.834, 66.963),
    (79.839, 79.978),
    (83.189, 83.324),
    (85.486, 85.632),
    (87.135, 87.278),
    (89.847, 89.992),
    (91.203, 91.355),
    (92.177, 92.306),
    (95.685, 95.856),
    (96.663, 96.805),
    (98.541, 98.723),
    (103.070, 103.203),
    (105.267, 105.410),
    (108.786, 108.938),
    (110.658, 110.781),
    (116.737, 116.890),
    (119.187, 119.351),
    (124.924, 125.091),
    (126.236, 126.456),
    (132.013, 132.124),
];

const KNOCKS: &[f64] = &[
    30.114, 31.373, 65.110, 68.116, 69.122, 73.131, 73.553, 74.272, 75.048, 75.888, 114.715,
    115.657, 117.170,
];
const LICKS: &[f64] = &[18.950, 28.455, 31.373, 75.048, 114.715, 115.971];

// Third-order Butterworth prototype transformed to a band-pass, matching
// butter(3, [low, high], fs=48000). Each section has zeros at DC and Nyquist.
fn bandpass(x: &mut [f64], low: f64, high: f64) {
    let lo = (PI * low / RATE).tan();
    let hi = (PI * high / RATE).tan();
    let width = hi - lo;
    let center_sq = hi * lo;
    let mut section = |a0: f64, a1: f64, a2: f64| {
        let (b, a1, a2) = (width / a0, a1 / a0, a2 / a0);
        let (mut z1, mut z2) = (0.0, 0.0);
        for sample in x.iter_mut() {
            let v = *sample * b;
            let y = v + z1;
            z1 = z2 - a1 * y;
            z2 = -v - a2 * y;
            *sample = y;
        }
    };
    // The real prototype pole yields one section. The conjugate pair
    // yields two more, one for each root of s² - pole * width * s + lo*hi.
    section(
        1.0 + width + center_sq,
        2.0 * (center_sq - 1.0),
        1.0 - width + center_sq,
    );
    let p = Complex64::new(-0.25, 3.0_f64.sqrt() / 4.0) * width;
    let root = (p * p - center_sq).sqrt();
    for s in [p + root, p - root] {
        let k = s.norm_sqr();
        section(1.0 - 2.0 * s.re + k, 2.0 * (k - 1.0), 1.0 + 2.0 * s.re + k);
    }
}

// Normalize to the loudest short window, so an extended quiet tail doesn't
// amplify a single sharp impact.
fn level(wave: &[f64], window: f64) -> f64 {
    let size = frames(window).min(wave.len());
    if size == 0 {
        return 0.0;
    }
    let mut power: f64 = wave[..size].iter().map(|v| v * v).sum();
    let mut peak = power;
    for (old, new) in wave.iter().zip(&wave[size..]) {
        power += new * new - old * old;
        peak = peak.max(power);
    }
    (peak / size as f64).sqrt()
}

struct Clip {
    source: &'static str,
    region: Region,
    speed: f64,
    low: f64,
    high: f64,
    edge: f64,
    window: f64,
}

impl Clip {
    fn render(&self, recording: &[Frame], loud: f64) -> Result<Vec<f32>> {
        let start = frames(self.region.0);
        let end = frames(self.region.1).min(recording.len());
        ensure!(end > start + 1, "触弦采样过短：{}", self.source);
        let x = &recording[start..end];
        let n = ((x.len() - 1) as f64 / self.speed).ceil() as usize;
        let mono = |[l, r]: Frame| f64::from(l + r) * 0.5;
        let mut wave: Vec<_> = (0..n)
            .map(|i| {
                let at = i as f64 * self.speed;
                let j = (at as usize).min(x.len() - 2);
                let a = mono(x[j]);
                a + (mono(x[j + 1]) - a) * (at - j as f64)
            })
            .collect();
        bandpass(&mut wave, self.low, self.high);
        let edge = ((n as f64 * self.edge) as usize).max(5).min(n);
        for i in 0..edge {
            let weight = rise(i, edge);
            wave[i] *= weight;
            wave[n - i - 1] *= weight;
        }
        let volume = gain(loud) / level(&wave, self.window).max(1e-8);
        Ok(wave.into_iter().map(|v| (v * volume) as f32).collect())
    }
}

struct Gestures {
    rng: Random,
    bags: [Vec<Region>; 2],
}

impl Gestures {
    fn new(seed: i64) -> Self {
        Self {
            rng: Random::with_offset(seed, 27),
            bags: [Vec::new(), Vec::new()],
        }
    }

    fn next_source(&mut self, strong: bool) -> Region {
        let bag = &mut self.bags[usize::from(strong)];
        if bag.is_empty() {
            bag.extend_from_slice(if strong { CRISP } else { MILD });
            self.rng.shuffle(bag);
        }
        bag.pop().expect("nonempty gesture library")
    }

    fn slip(&mut self, action: &Touch) -> Clip {
        let (t0, t1) = self.next_source(action.strong);
        let rng = &mut self.rng;
        let speed = if action.strong {
            rng.uniform(0.88, 1.15)
        } else {
            rng.uniform(0.87, 1.22)
        };
        let duration = action.duration.unwrap_or_else(|| {
            if action.strong {
                rng.uniform(0.135, 0.193)
            } else {
                rng.uniform(0.066, 0.122)
            }
        });
        let full = t1 - t0;
        let length = full.min(duration * speed);
        let start = t0 + rng.uniform(0.27, 0.73) * (full - length);
        Clip {
            source: if t0 < 0.1 {
                "finger.wav"
            } else {
                "shatter.wav"
            },
            region: (start, start + length),
            speed,
            low: if action.strong {
                rng.uniform(460.0, 695.0)
            } else {
                rng.uniform(525.0, 905.0)
            },
            high: rng.uniform(4700.0, 7000.0),
            edge: rng.uniform(0.17, 0.31),
            window: 0.018,
        }
    }

    fn contact(&mut self, action: &Touch) -> (Clip, f64) {
        let nail = matches!(action.what.as_str(), "pull-release" | "glide-fret");
        let times = if nail { LICKS } else { KNOCKS };
        let rng = &mut self.rng;
        let t = rng.choice(times);
        let speed = rng.uniform(0.93, if nail { 1.28 } else { 1.31 });
        let pre = if nail { 0.007 } else { 0.009 };
        let post = if nail {
            rng.uniform(0.006, 0.012)
        } else {
            rng.uniform(0.012, 0.024)
        };
        let clip = Clip {
            source: "shatter.wav",
            region: (t - pre, t + post),
            speed,
            low: if nail { 1165.0 } else { 358.0 },
            high: if nail {
                rng.uniform(4600.0, 7100.0)
            } else {
                rng.uniform(3400.0, 5500.0)
            },
            edge: 0.18,
            window: 0.004,
        };
        (clip, pre / speed)
    }

    fn prepare(&mut self, action: &Touch) -> (Clip, Option<f64>, Frame) {
        let (clip, pre) = if is_slip(action) {
            (self.slip(action), None)
        } else {
            let (clip, pre) = self.contact(action);
            (clip, Some(pre))
        };
        let center = if action.lead { -0.161 } else { 0.235 };
        let balance = pan(center + self.rng.uniform(-0.026, 0.026));
        (clip, pre, balance)
    }
}

fn is_slip(action: &Touch) -> bool {
    matches!(
        action.what.as_str(),
        "slide-contact" | "position" | "change"
    )
}

fn place(
    buses: &mut Buses,
    action: &Touch,
    start: isize,
    wave: &[f32],
    balance: Frame,
    hands: f64,
) {
    // Handling sounds are short, complete gestures. Omit partial ones.
    let Ok(start) = usize::try_from(start) else {
        return;
    };
    let end = start + wave.len();
    if end > buses.backing.len() || wave.is_empty() {
        return;
    }
    let backing = &mut buses.backing[start..end];
    let lead = &mut buses.lead[start..end];
    let trim = if is_slip(action) {
        let mut music = 0.0;
        let mut noise = 0.0;
        for ((b, v), &z) in backing.iter().zip(lead.iter()).zip(wave) {
            music += f64::from((b[0] + v[0]).powi(2) + (b[1] + v[1]).powi(2));
            // Constant-power pan preserves the mono RMS.
            noise += f64::from(z * z);
        }
        let level = (music / (2 * wave.len()) as f64).sqrt();
        let relative = db((noise / wave.len() as f64).sqrt() / level.max(1e-8));
        let offset = if action.what == "change" { 12.8 } else { 15.4 };
        (relative + offset).clamp(1.32, 7.75)
    } else if matches!(action.what.as_str(), "hammer-tap" | "pull-release") {
        0.55
    } else {
        1.32
    };
    let volume = (gain(-trim) * hands) as f32;
    let bus = if action.lead { lead } else { backing };
    for (frame, &sample) in bus.iter_mut().zip(wave) {
        frame[0] += sample * balance[0] * volume;
        frame[1] += sample * balance[1] * volume;
    }
}

pub(super) fn mix(
    library: &Path,
    actions: &[Touch],
    seed: i64,
    hands: f64,
    buses: &mut Buses,
) -> Result<()> {
    if hands == 0.0 || actions.is_empty() {
        return Ok(());
    }
    let mut gestures = Gestures::new(seed);
    let mut finger = None;
    let mut shatter = None;
    for action in actions {
        let (clip, pre, balance) = gestures.prepare(action);
        let source = if clip.source == "finger.wav" {
            &mut finger
        } else {
            &mut shatter
        };
        let recording = match source {
            Some(recording) => recording,
            None => source.insert(bank::read(&library.join(clip.source))?),
        };
        let wave = clip.render(recording, action.db)?;
        // The plan gives the end of a slip, but the impact time of a tap.
        let start = position(action.t - pre.unwrap_or(wave.len() as f64 / RATE));
        place(buses, action, start, &wave, balance, hands);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_1_SQRT_2, TAU};

    #[test]
    fn contact_bandpass_has_butterworth_edges_and_unit_center_gain() {
        let (low, high) = (358.0, 5130.0);
        let center = ((PI * low / RATE).tan() * (PI * high / RATE).tan())
            .sqrt()
            .atan()
            * RATE
            / PI;
        let mut impulse = vec![0.0; 4096];
        impulse[0] = 1.0;
        bandpass(&mut impulse, low, high);
        for (freq, expected) in [
            (0.0, 0.0),
            (low, FRAC_1_SQRT_2),
            (center, 1.0),
            (high, FRAC_1_SQRT_2),
            (RATE / 2.0, 0.0),
        ] {
            let z = Complex64::from_polar(1.0, -TAU * freq / RATE);
            let response = impulse
                .iter()
                .rev()
                .fold(Complex64::default(), |h, &x| z * h + x);
            assert!(
                (response.norm() - expected).abs() < 1e-10,
                "frequency {freq}"
            );
        }
    }

    #[test]
    fn contacts_match_the_loudest_window_after_speed_and_fades() {
        let input: Vec<_> = (0..4800)
            .map(|i| [(TAU * 1200.0 * i as f64 / RATE).sin() as f32; 2])
            .collect();
        let clip = Clip {
            source: "synthetic",
            region: (0.0, 0.1),
            speed: 1.25,
            low: 405.0,
            high: 4900.0,
            edge: 0.18,
            window: 0.004,
        };
        let out = clip.render(&input, -43.5).unwrap();
        assert_eq!(out.len(), 3840);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[3839], 0.0);
        let wave: Vec<_> = out.into_iter().map(f64::from).collect();
        assert!((db(level(&wave, clip.window)) + 43.5).abs() < 1e-5);
    }

    #[test]
    fn shuffle_bags_are_session_local_and_exhaust_their_regions() {
        let mut a = Gestures::new(7712);
        let mut b = Gestures::new(7712);
        for (strong, regions) in [(false, MILD), (true, CRISP)] {
            let mut seen = Vec::new();
            for _ in regions {
                let region = a.next_source(strong);
                assert_eq!(region, b.next_source(strong));
                assert!(!seen.contains(&region));
                seen.push(region);
            }
            assert!(regions.iter().all(|r| seen.contains(r)));
        }
    }

    #[test]
    fn python_gesture_sequence_keeps_source_speed_filters_and_pan_in_order() {
        let mut gestures = Gestures::new(7712);
        let (slip, pre, _) = gestures.prepare(&Touch {
            what: "change".into(),
            strong: true,
            ..Touch::default()
        });
        assert!(pre.is_none());
        assert_eq!(slip.region, (106.57981385098334, 106.74666597762187));
        assert_eq!(slip.speed, 1.0316130576203315);
        assert_eq!(
            (slip.low, slip.high),
            (659.5666321823869, 5630.403234651403)
        );
        let (tap, pre, _) = gestures.prepare(&Touch {
            what: "pull-release".into(),
            lead: true,
            ..Touch::default()
        });
        assert_eq!(tap.region, (114.708, 114.72679147293388));
        assert_eq!(pre, Some(0.007 / 1.2532602883099946));
        let (slide, _, _) = gestures.prepare(&Touch {
            what: "slide-contact".into(),
            lead: true,
            duration: Some(0.086),
            ..Touch::default()
        });
        assert_eq!(slide.region, (57.12345473821397, 57.20852921303536));
        assert_eq!(gestures.rng.random(), 0.45718428050509885);
    }

    #[test]
    fn slip_level_tracks_the_local_mix_and_partial_gestures_are_omitted() {
        let mut buses = Buses::silent(8);
        let action = Touch {
            lead: true,
            what: "position".into(),
            ..Touch::default()
        };
        let noise = [0.01; 4];
        buses.backing[..4].fill([1.0; 2]);
        for at in [-1, 0, 4, 5] {
            place(&mut buses, &action, at, &noise, pan(0.0), 1.0);
        }
        for (i, frame) in buses.lead.iter().enumerate() {
            let trim = if i < 4 { 1.32 } else { 7.75 };
            assert!((db(f64::from(frame[0]) / 0.01) + trim).abs() < 1e-5);
        }
    }
}
