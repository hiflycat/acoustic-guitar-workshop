//! Common signal path for the picked, brushed and fretted sounds.

use anyhow::{Result, ensure};
use rayon::prelude::*;
use realfft::RealFftPlanner;

use super::bank::{equalize, highpass, lowpass};
use super::{Buses, Frame, METER, db, fade, frames, gain, rms, scale};
use crate::chart::Chart;

enum Edge {
    Reflect,
    Nearest,
}

fn gaussian(x: &[f64], sigma: f64, edge: Edge) -> Vec<f64> {
    if x.is_empty() {
        return Vec::new();
    }
    let r = (4.0 * sigma).round() as isize;
    let kernel: Vec<_> = (0..=r)
        .map(|i| (-0.5 * (i as f64 / sigma).powi(2)).exp())
        .collect();
    let norm = 1.0 / (1.0 + 2.0 * kernel[1..].iter().sum::<f64>());
    let n = x.len() as isize;
    let padded: Vec<_> = (-r..n + r)
        .map(|i| {
            let j = match edge {
                Edge::Nearest => i.clamp(0, n - 1),
                Edge::Reflect => {
                    let j = i.rem_euclid(2 * n);
                    j.min(2 * n - 1 - j)
                }
            };
            x[j as usize]
        })
        .collect();
    let r = r as usize;
    padded
        .windows(2 * r + 1)
        .map(|w| {
            let mut sum = w[r];
            for j in 1..=r {
                sum += kernel[j] * (w[r - j] + w[r + j]);
            }
            sum * norm
        })
        .collect()
}

// Follow the float32 pairwise reduction of the original 5 ms and 10 ms meters.
// Changing the order of the additions changes the compressor envelope.
fn power_sum(x: &[f32]) -> f32 {
    if x.len() > 128 {
        let (a, b) = x.split_at((x.len() / 2) & !7);
        return power_sum(a) + power_sum(b);
    }
    let mut sums = [0.0; 8];
    for group in x.as_chunks::<8>().0 {
        for i in 0..8 {
            sums[i] += group[i];
        }
    }
    let [a, b, c, d, e, f, g, h] = sums;
    ((a + b) + (c + d)) + ((e + f) + (g + h))
}

fn frame_power(y: &[Frame], width: usize, planar: bool) -> Vec<f64> {
    debug_assert!(width.is_multiple_of(4));
    let mut squared = vec![0.0; width * 2];
    y.chunks_exact(width)
        .map(|chunk| {
            if planar {
                let (left, right) = squared.split_at_mut(width);
                for (i, &[l, r]) in chunk.iter().enumerate() {
                    left[i] = l * l;
                    right[i] = r * r;
                }
            } else {
                for (out, &v) in squared.iter_mut().zip(chunk.as_flattened()) {
                    *out = v * v;
                }
            }
            f64::from(power_sum(&squared) / squared.len() as f32)
        })
        .collect()
}

// Linear interpolation between frame centers, holding the outer two values.
fn apply_curve(y: &mut [Frame], points: impl IntoIterator<Item = (usize, f64)>) {
    let mut points = points.into_iter().peekable();
    let Some(&(_, mut a)) = points.peek() else {
        return;
    };
    let mut start = 0;
    for (end, b) in points {
        if end > start {
            let step = (b - a) / (end - start) as f64;
            for (i, frame) in y[start..].iter_mut().take(end - start).enumerate() {
                scale(frame, a + step * i as f64);
            }
        }
        if end >= y.len() {
            return;
        }
        start = end;
        a = b;
    }
    for frame in &mut y[start..] {
        scale(frame, a);
    }
}

fn envelope(y: &mut [Frame], width: usize, levels: &[f64]) {
    apply_curve(
        y,
        levels
            .iter()
            .enumerate()
            .map(|(i, &level)| (i * width + width / 2, level)),
    );
}

fn mix_buses(Buses { backing, lead }: &mut Buses) {
    // Each filter runs continuously, including across the old 8 s block boundary.
    let (rhythm, front) = rayon::join(
        || {
            equalize(backing, 115.0, -2.1, 1.03);
            gaussian(&frame_power(backing, 480, false), 19.0, Edge::Reflect)
        },
        || {
            equalize(lead, 107.0, -1.26, 1.31);
            equalize(lead, 3720.0, -1.18, 1.16);
            gaussian(&frame_power(lead, 480, false), 19.0, Edge::Reflect)
        },
    );
    // Ride only the lead, using the measured balance over the whole phrase.
    let lift: Vec<_> = front
        .iter()
        .zip(rhythm)
        .map(|(&voice, backing)| {
            let cover = 10.0 * ((backing + 1e-8) / (voice + 1e-8)).log10();
            (0.23 * (cover + 3.0)).clamp(0.0, 1.55) * voice / (voice + 1e-5)
        })
        .collect();
    let mut levels = gaussian(&lift, 13.0, Edge::Reflect);
    for v in &mut levels {
        *v = gain(0.18 + *v);
    }
    envelope(lead, 480, &levels);
    for (mix, voice) in backing.iter_mut().zip(lead) {
        mix[0] += voice[0];
        mix[1] += voice[1];
    }
}

// Overlap-save: transform each mono block once for both microphones. The
// preceding impulse.len()-1 samples supply the history for that block, so
// workers can fill disjoint slices of the now unused lead bus.
fn reflections(dry: &[Frame], impulse: &[Frame], wet: &mut [Frame]) -> Result<()> {
    ensure!(!impulse.is_empty(), "房间脉冲响应为空。");
    let overlap = impulse.len() - 1;
    let fft_len = (impulse.len() * 3).next_power_of_two().max(4096);
    let step = fft_len - overlap;
    let mut planner = RealFftPlanner::<f32>::new();
    let forward = planner.plan_fft_forward(fft_len);
    let inverse = planner.plan_fft_inverse(fft_len);
    let mut filters = [forward.make_output_vec(), forward.make_output_vec()];
    for (ch, filter) in filters.iter_mut().enumerate() {
        let mut h = forward.make_input_vec();
        for (tap, frame) in h.iter_mut().zip(impulse) {
            *tap = frame[ch] / fft_len as f32;
        }
        forward.process(&mut h, filter)?;
    }
    wet.par_chunks_mut(step)
        .with_min_len(4)
        .enumerate()
        .try_for_each_init(
            || {
                let size = forward.get_scratch_len().max(inverse.get_scratch_len());
                (
                    forward.make_input_vec(),
                    forward.make_output_vec(),
                    inverse.make_input_vec(),
                    vec![Default::default(); size],
                )
            },
            |(time, spectrum, filtered, scratch), (index, out)| -> Result<()> {
                let start = index * step;
                let history = start.min(overlap);
                let input = &dry[start - history..start + out.len()];
                time.fill(0.0);
                for (sample, &[l, r]) in time[overlap - history..].iter_mut().zip(input) {
                    *sample = (l + r) * 0.5;
                }
                forward.process_with_scratch(time, spectrum, scratch)?;
                for (ch, h) in filters.iter().enumerate() {
                    for ((dst, &x), &tap) in filtered.iter_mut().zip(spectrum.iter()).zip(h) {
                        *dst = x * tap;
                    }
                    inverse.process_with_scratch(filtered, time, scratch)?;
                    for (frame, &value) in out.iter_mut().zip(&time[overlap..]) {
                        frame[ch] = value;
                    }
                }
                Ok(())
            },
        )
}

fn add_room(y: &mut [Frame], wet: &mut [Frame], impulse: &[Frame]) -> Result<()> {
    let dry = rms(y);
    ensure!(
        dry.is_finite() && dry >= 1e-7,
        "未能提取足够的和声，请换用音乐信号更清楚的音频。"
    );
    reflections(y, impulse, wet)?;
    let mut power = [0.0; 2];
    for &[l, r] in wet.iter() {
        power[0] += f64::from(l * l);
        power[1] += f64::from(r * r);
    }
    let level = power.map(|p| (dry * gain(-19.25) / (p / y.len() as f64).sqrt().max(1e-9)) as f32);
    for (mix, room) in y.iter_mut().zip(wet) {
        mix[0] += room[0] * level[0];
        mix[1] += room[1] * level[1];
    }
    Ok(())
}

fn compress(y: &mut [Frame], chart: &Chart) {
    highpass(y, 44.0);
    for (band, amount, q) in [
        (195.0, -0.84, 1.36),
        (1080.0, -0.86, 1.25),
        (2750.0, -0.37, 0.91),
        (6790.0, -1.0, 0.86),
        (14600.0, -6.85, 0.78),
    ] {
        equalize(y, band, amount, q);
    }
    lowpass(y, 15900.0);
    let mut level = frame_power(y, METER, true);
    for v in &mut level {
        *v = v.sqrt();
    }
    let mut reduction = gaussian(&level, 13.0, Edge::Reflect);
    for v in &mut reduction {
        *v = (db(*v) + 26.7).max(0.0) * 0.235;
    }
    let mut comp = gaussian(&reduction, 14.5, Edge::Reflect);
    for v in &mut comp {
        *v = gain(-*v);
    }
    envelope(y, METER, &comp);

    let dynamics: Vec<_> = chart
        .beats
        .iter()
        .map(|beat| ((beat.level + 6.0) * 0.61).clamp(-54.0, 0.0))
        .collect();
    let levels = gaussian(&dynamics, 0.72, Edge::Nearest);
    apply_curve(
        y,
        chart
            .beats
            .iter()
            .zip(levels)
            .map(|(b, v)| (frames(b.t), gain(v))),
    );
}

fn limit(y: &mut [Frame]) -> Result<()> {
    let power = frame_power(y, METER, true);
    let floor = power.iter().copied().fold(0.0, f64::max) * 1e-4;
    let mut active = 0;
    let mut sum = 0.0;
    for p in power {
        if p > floor {
            sum += p;
            active += 1;
        }
    }
    ensure!(active > 0, "没有检测到可转换的演奏片段。");
    let norm = (gain(-18.9) / (sum / active as f64).sqrt().max(1e-5)) as f32;
    let peaks: Vec<_> = y
        .as_chunks_mut::<48>()
        .0
        .iter_mut()
        .map(|chunk| {
            let mut peak = 0.0_f32;
            for value in chunk.as_flattened_mut() {
                *value *= norm;
                peak = peak.max(value.abs());
            }
            f64::from(peak)
        })
        .collect();
    let mut env = Vec::with_capacity(peaks.len());
    let mut prev = 1.0;
    let target = gain(-1.72);
    for i in 0..peaks.len() {
        let window = &peaks[i.saturating_sub(6)..(i + 7).min(peaks.len())];
        let peak = window.iter().copied().fold(0.0, f64::max);
        prev = (target / (peak + 1e-9)).min(prev + 0.048 * (1.0 - prev));
        env.push(prev);
    }
    envelope(y, 48, &gaussian(&env, 1.91, Edge::Reflect));
    let mut ceiling = 0.0_f32;
    for &sample in y.as_flattened() {
        ensure!(sample.is_finite(), "导出前的电平检查失败。");
        ceiling = ceiling.max(sample.abs());
    }
    let max_level = gain(-1.55) as f32;
    if ceiling > max_level {
        for sample in y.as_flattened_mut() {
            *sample *= max_level / ceiling;
        }
    }
    Ok(())
}

pub(super) fn master(mut buses: Buses, chart: &Chart, impulse: &[Frame]) -> Result<Vec<Frame>> {
    mix_buses(&mut buses);
    let Buses {
        backing: mut y,
        lead: mut wet,
    } = buses;
    let n = y.len();
    let padded = n.next_multiple_of(METER);
    for track in [&mut y, &mut wet] {
        track.resize(padded, [0.0; 2]);
    }
    add_room(&mut y, &mut wet, impulse)?;
    drop(wet);
    compress(&mut y, chart);
    fade(&mut y[..n.min(frames(0.006))], true);
    fade(&mut y[n.saturating_sub(frames(0.119))..n], false);
    y[n..].fill([0.0; 2]);
    limit(&mut y)?;
    y.truncate(n);
    Ok(y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::RATE;
    use crate::chart::{Beat, Note};
    use std::f64::consts::TAU;

    #[test]
    fn sung_level_against_a_louder_backing_across_the_mix_block() {
        // The backing jumps 100 ms before the 8 s boundary. Keep the two
        // instruments on opposite channels and use a unit room impulse.
        let mut buses = Buses {
            backing: Vec::new(),
            lead: Vec::new(),
        };
        for i in 0..frames(10.0) {
            let t = i as f64 / RATE;
            let amp = if t < 7.9 { 0.025 } else { 0.16 };
            buses
                .backing
                .push([0.0, (amp * (TAU * 110.0 * t).sin()) as f32]);
            buses
                .lead
                .push([(0.05 * (TAU * 220.0 * t).sin()) as f32, 0.0]);
        }
        let chart = Chart {
            duration: 10.0,
            beats: (0..20)
                .map(|i| Beat {
                    t: i as f64 / 2.0,
                    level: -6.0,
                    ..Beat::default()
                })
                .collect(),
            melody: vec![Note {
                source: "voice".into(),
                end: 10.0,
                ..Note::default()
            }],
            ..Chart::default()
        };
        let mix = master(buses, &chart, &[[1.0, 1.0]]).unwrap();
        assert_eq!(mix.len(), 480_000);
        for (i, expected) in [
            (10, 7.4663),
            (75, 7.7035),
            (78, 8.7108),
            (79, -6.9401),
            (80, -6.9185),
            (81, -6.9068),
            (84, -6.9052),
            (92, -6.9052),
        ] {
            let window = &mix[i * 4800..(i + 1) * 4800];
            let energy = |ch: usize| window.iter().map(|x| f64::from(x[ch]).powi(2)).sum::<f64>();
            let balance = 10.0 * (energy(0) / energy(1)).log10();
            assert!(
                (balance - expected).abs() < 0.001,
                "window {i}: {balance} dB"
            );
        }
    }

    #[test]
    fn room_history_is_continuous_and_stereo() {
        let mut dry = vec![[0.0; 2]; 12_357];
        let mut wet = vec![[1.0; 2]; dry.len()];
        dry[4092] = [2.0, 0.0];
        dry[4093] = [0.0, -1.0];
        let impulse = [[0.3, 0.2], [0.0, -0.4], [-0.3, 0.1], [0.6, 0.2]];
        reflections(&dry, &impulse, &mut wet).unwrap();
        for (i, frame) in wet.iter().enumerate() {
            for ch in 0..2 {
                let mut expected = 0.0;
                for (j, h) in impulse.iter().enumerate().take(i + 1) {
                    expected += (dry[i - j][0] + dry[i - j][1]) * 0.5 * h[ch];
                }
                assert!(
                    (frame[ch] - expected).abs() < 1e-6,
                    "frame {i} channel {ch}"
                );
            }
        }
    }

    #[test]
    fn silent_buses_are_rejected_and_partial_frames_are_trimmed() {
        let n = 143_919;
        let chart = Chart::default();
        let room = [[1.0, 1.0]];
        assert!(master(Buses::silent(n), &chart, &room).is_err());
        let mut buses = Buses::silent(n);
        buses.backing[3000] = [2.0, -1.0];
        let y = master(buses, &chart, &room).unwrap();
        assert_eq!(y.len(), n);
        assert_eq!(y[n - 1], [0.0, 0.0]);
        assert!(
            y.as_flattened()
                .iter()
                .all(|x| x.abs() <= gain(-1.55) as f32 + 1e-6)
        );
    }
}
