use super::signal::{frame, gaussian, hann, max_filter, peaks, quantile};
use super::{Event, FPS, HIGH, LOW, Part, STEP, Track, flux, in_scale, index, runs, time};
use realfft::{RealFftPlanner, RealToComplex};

struct Attacks {
    accent: Vec<f64>,
    dip: Vec<f64>,
    weight: Vec<f64>,
    amp: Vec<f64>,
}

impl Attacks {
    fn new(wave: &[f32], frames: usize) -> Self {
        let novelty = flux(wave);
        let onset: Vec<_> = (0..frames)
            .map(|i| {
                let pos = time(i) * FPS;
                let j = (pos as usize).min(novelty.len() - 1);
                let next = novelty[(j + 1).min(novelty.len() - 1)];
                novelty[j] + pos.fract() * (next - novelty[j])
            })
            .collect();
        let accent = gaussian(&onset, 0.95);
        // A shorter energy window sees consonants or damping between long
        // pitch windows. Require recovery on both sides of a dip.
        let amp: Vec<_> = (0..frames)
            .map(|i| {
                let (_, x) = frame(wave, time(i), 252);
                let power = x.iter().map(|&v| (v * v) as f64).sum::<f64>() / 252.0;
                10.0 * (power + 1e-11).log10()
            })
            .collect();
        let amp = gaussian(&amp, 0.64);
        let left = max_filter(&amp, 9, 0);
        let right = max_filter(&amp, 0, 9);
        let dip: Vec<_> = (0..frames)
            .map(|i| left[i].min(right[i]) - amp[i])
            .collect();
        let dip = max_filter(&dip, 5, 0);
        let weight = accent
            .iter()
            .zip(&dip)
            .map(|(a, d)| (0.69 * a + 0.039 * d.clamp(0.0, 14.0)).clamp(0.0, 1.0))
            .collect();
        Self {
            accent,
            dip,
            weight,
            amp,
        }
    }

    fn first(
        &self,
        picks: &[usize],
        span: (usize, usize),
        voice: bool,
        joined: bool,
        sec: f64,
        previous: Option<&Event>,
    ) -> usize {
        let (a, b) = span;
        if !voice {
            if joined {
                return a;
            }
            // A centred pitch window can hear a pickup half a window early.
            return (a..b.min(a + 9))
                .min_by(|&j, &k| self.accent[k].total_cmp(&self.accent[j]))
                .unwrap()
                .min(a + 4);
        }
        // A pitch change may trail the attack that launched the syllable.
        let back = if joined { index(sec * 0.22).min(12) } else { 9 };
        let start = picks.partition_point(|&i| i < a.saturating_sub(back));
        let end = picks.partition_point(|&i| i <= a + 4);
        let score = |i: usize| self.weight[i] - 0.021 * (a as f64 - i as f64 - 1.0).abs();
        if let Some(&best) = picks[start..end]
            .iter()
            .min_by(|&&i, &&j| score(j).total_cmp(&score(i)))
            && self.weight[best] > 0.32 + 0.017 * a.abs_diff(best) as f64
            && previous.is_none_or(|n| time(best) - n.t >= 0.097)
        {
            return best;
        }
        a
    }
}

struct Timing {
    sec: f64,
    subdivisions: Vec<f64>,
}

impl Timing {
    fn new(grid: &[f64]) -> Self {
        let intervals: Vec<_> = grid.windows(2).map(|w| w[1] - w[0]).collect();
        let sec = quantile(&intervals, 0.5);
        let subdivisions = grid
            .iter()
            .zip(intervals)
            .flat_map(|(&t, d)| (0..4).map(move |i| t + d * i as f64 / 4.0))
            .collect();
        Self { sec, subdivisions }
    }

    fn nearest(&self, s: f64) -> f64 {
        let times = &self.subdivisions;
        let k = times.partition_point(|&t| t < s);
        let left = times[k.saturating_sub(1)];
        if k == times.len() || (left - s).abs() <= (times[k] - s).abs() {
            left
        } else {
            times[k]
        }
    }

    fn snap(&self, s: f64) -> f64 {
        let delta = self.nearest(s) - s;
        let radius = (0.117 * self.sec).min(0.087);
        s + 0.65 * delta * (2.6 * (1.0 - delta.abs() / radius)).clamp(0.0, 1.0)
    }
}

// Compare timbre 75 ms either side of the attack. Pool neighbouring
// frequencies before normalizing so vibrato barely moves the envelope.
fn vowel_change(wave: &[f32], at: f64, fft: &dyn RealToComplex<f64>) -> f64 {
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let mut scratch = fft.make_scratch_vec();
    let mut bands = |t| {
        let (skip, samples) = frame(wave, t, 512);
        input.fill(0.0);
        for (j, &v) in samples.iter().enumerate() {
            input[skip + j] = v as f64 * hann(skip + j, 512);
        }
        fft.process_with_scratch(&mut input, &mut spectrum, &mut scratch)
            .unwrap();
        let mut bands = [0.0; 22];
        for (value, bins) in bands.iter_mut().zip(spectrum.chunks(12)) {
            *value = bins.iter().map(|z| z.norm_sqr()).sum::<f64>().sqrt();
        }
        let norm = bands.iter().map(|x| x * x).sum::<f64>().sqrt() + 1e-9;
        bands.map(|x| x / norm)
    };
    let left = bands(at - 5.0 * STEP);
    let right = bands(at + 5.0 * STEP);
    left.iter()
        .zip(right)
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

pub(super) fn segments(wave: &[f32], track: &mut Track, part: Part, grid: &[f64]) -> Vec<Event> {
    let voice = part == Part::Voice;
    let attacks = Attacks::new(wave, track.seq.len());
    if part == Part::Solo {
        // The pitch window can span both sides of a short instrumental rest.
        let peak = attacks
            .amp
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let floor = quantile(&attacks.amp, 0.95).max(peak - 20.0) - 46.0;
        let quiet: Vec<_> = attacks.amp.iter().map(|&v| v < floor).collect();
        for (a, b, silent) in runs(&quiet) {
            if silent && b - a >= 4 {
                track.seq[a..b].fill(0);
            }
        }
    }
    let timing = Timing::new(grid);
    let sec = timing.sec;
    let step = index(sec * 0.15).clamp(7, 11);
    let picks = peaks(
        &attacks.accent,
        0.0,
        step - 2,
        if voice { 0.085 } else { 0.19 },
    );
    let f0 = &track.f0;
    let mut planner = RealFftPlanner::new();
    let mut out: Vec<Event> = Vec::new();
    let mut last_end = None;
    for (a, b, midi) in runs(&track.seq) {
        if midi == 0 || b - a < 7 {
            continue;
        }
        let j = attacks.first(&picks, (a, b), voice, last_end == Some(a), sec, out.last());
        last_end = Some(b);
        let mut points = vec![j];
        let start = picks.partition_point(|&i| i < j + step);
        for &i in picks[start..].iter().take_while(|&&i| i < b - 5) {
            if i - points.last().unwrap() < step || track.loud[i] < -21.0 {
                continue;
            }
            let level = attacks.accent[i];
            let dip = attacks.dip[i];
            let on_grid = (timing.nearest(time(i) + 0.019) - time(i) - 0.019).abs()
                < (sec * 0.083).min(0.058);
            let mut split = level > 0.52 && dip > 5.2 && on_grid;
            if voice {
                split = (attacks.weight[i] > if on_grid { 0.39 } else { 0.54 } && level > 0.14)
                    || (level > 0.30 && dip > 2.7 && on_grid);
                // A long, steady vowel may have large vibrato transients.
                let delta = |p: f64| (p - midi as f64).abs();
                if time(b - a) >= 2.0
                    && a + 7 <= i
                    && i < b - 7
                    && dip < 2.7
                    && f0[i - 5..i + 6].iter().all(|&p| delta(p) < 1.0)
                {
                    let fft = planner.plan_fft_forward(512);
                    let change = vowel_change(wave, time(i), fft.as_ref());
                    split = (split && change > 0.10) || (on_grid && level > 0.30 && change > 0.40);
                }
                // A brief voicing reset or scoop must land back on this pitch.
                if !split && level > 0.12 && on_grid && points.len() >= 2 {
                    let prior = &f0[i - 4..i + 1];
                    let landed = &f0[i + 1..(i + 8).min(f0.len())];
                    split = prior.iter().filter(|&&p| delta(p) > 1.6).count() >= 2
                        && landed.iter().filter(|&&p| delta(p) < 1.25).count() >= 3
                        && (dip > 1.5 || level > 0.23);
                }
            }
            if split {
                points.push(i);
            }
        }
        points.push(b);
        for (k, &[j, h]) in points.array_windows::<2>().enumerate() {
            let mut t = timing.snap(time(j) + if voice { 0.022 } else { -0.004 });
            let end = time(h - 1) + STEP;
            let mut velocity = (0.99 + quantile(&track.loud[j..h], 0.80) * 0.010).clamp(0.72, 1.08);
            if h - j < 14 {
                velocity *= 0.93;
            }
            if k > 0 {
                velocity *= 0.93;
            }
            if let Some(last) = out.last_mut()
                && t - last.t < 0.100
                && last.midi == midi
            {
                last.end = end;
                continue;
            }
            let mut attack = attacks.weight[j.saturating_sub(3)..(j + 3).min(attacks.weight.len())]
                .iter()
                .copied()
                .fold(0.0, f64::max);
            // Merge a delayed landing into its launching re-attack, unless
            // the landing has a strong transient of its own.
            if voice && out.len() > 1 {
                let last = out[out.len() - 1];
                if last.midi != midi
                    && last.midi == out[out.len() - 2].midi
                    && t - last.t < 0.199_f64.min(sec * 0.263)
                    && (last.midi - midi).abs() <= 3
                    && last.attack > 0.46
                    && attack < 0.55
                {
                    t = last.t;
                    attack = last.attack;
                    out.pop();
                }
            }
            out.push(Event {
                t: t.max(0.006),
                end,
                midi,
                velocity,
                voice,
                attack,
            });
        }
    }
    out
}

// Recover brief voiced excursions with both shoulders on the original note.
// An octave glitch, discontinuity across a breath or vibrato cycle fails the arc.
pub(super) fn vocal_turns(notes: Vec<Event>, pitch: &[f64], key: usize) -> Vec<Event> {
    let mut result = Vec::with_capacity(notes.len());
    for n in notes {
        result.push(n);
        if n.end - n.t < 0.45 {
            continue;
        }
        let i = index(n.t);
        let delta: Vec<_> = pitch[i..index(n.end).min(pitch.len())]
            .iter()
            .map(|p| p - n.midi as f64)
            .collect();
        let bounded: Vec<_> = delta
            .iter()
            .map(|&d| if d.abs() < 5.6 { d } else { 0.0 })
            .collect();
        let shape: Vec<_> = gaussian(&bounded, 1.3).into_iter().map(f64::abs).collect();
        for k in peaks(&shape, 2.3, 14, 0.0) {
            if k < 14 || delta.len() - k < 6 {
                continue;
            }
            let left = &delta[k - 12..k - 3];
            let right = &delta[k + 3..(k + 10).min(delta.len())];
            if left.iter().filter(|d| d.abs() < 1.0).count() < 5
                || right.iter().filter(|d| d.abs() < 1.25).count() < 3
            {
                continue;
            }
            let arc = &delta[k - 3..k + 4];
            if arc.iter().any(|d| d.abs() > 5.6)
                || arc.windows(2).any(|w| (w[1] - w[0]).abs() > 2.3)
            {
                continue;
            }
            let target = n.midi as f64 + arc.iter().sum::<f64>() / arc.len() as f64;
            let distance = |m: i32| (m as f64 - target).abs() + 0.48 * f64::from(!in_scale(m, key));
            let top = (LOW..=HIGH)
                .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
                .unwrap();
            let begin = time(i + k - 4);
            let back = begin + 0.106;
            let last = result.last_mut().unwrap();
            if (top - n.midi).abs() < 2 || begin - last.t < 0.143 || back > n.end - 0.064 {
                continue;
            }
            last.end = begin;
            result.push(Event {
                t: begin,
                end: back,
                midi: top,
                velocity: n.velocity * 0.88,
                attack: 0.08,
                ..n
            });
            result.push(Event {
                t: back,
                velocity: n.velocity * 0.94,
                attack: 0.10,
                ..n
            });
        }
    }
    result
}
