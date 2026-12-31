//! Render a fixed performance plan with the local instrument at 48 kHz.

mod bank;
mod mastering;
mod render;
mod touch;

pub use bank::samples_available;
pub use render::render;

const RATE: f64 = 48_000.0;
const METER: usize = 240; // 5 ms
type Frame = [f32; 2];

struct Buses {
    backing: Vec<Frame>,
    lead: Vec<Frame>,
}

impl Buses {
    fn silent(len: usize) -> Self {
        // Leave space for the final partial meter window. Padding at mastering
        // time should not require reallocating two song-length buffers.
        let track = || {
            let mut wave = vec![[0.0; 2]; len.next_multiple_of(METER)];
            wave.truncate(len);
            wave
        };
        Self {
            backing: track(),
            lead: track(),
        }
    }
}

// Keep timeline positions signed: a pick's pre-roll can precede frame zero.
fn position(seconds: f64) -> isize {
    (seconds * RATE).round_ties_even() as isize
}

fn frames(seconds: f64) -> usize {
    (seconds * RATE).round_ties_even() as usize
}

fn gain(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

fn db(level: f64) -> f64 {
    20.0 * level.max(1e-10).log10()
}

fn rms(wave: &[Frame]) -> f64 {
    let power: f64 = wave.iter().map(|[l, r]| f64::from(l * l + r * r)).sum();
    (power / (2 * wave.len()).max(1) as f64).sqrt()
}

fn pan(p: f64) -> Frame {
    [(1.0 - p).sqrt() as f32, (1.0 + p).sqrt() as f32]
}

fn scale(frame: &mut Frame, factor: f64) {
    frame[0] = (f64::from(frame[0]) * factor) as f32;
    frame[1] = (f64::from(frame[1]) * factor) as f32;
}

fn rise(i: usize, len: usize) -> f64 {
    let phase = std::f64::consts::FRAC_PI_2 * i as f64 / len.saturating_sub(1).max(1) as f64;
    phase.sin().powi(2)
}

fn fade(wave: &mut [Frame], incoming: bool) {
    let n = wave.len();
    for (i, frame) in wave.iter_mut().enumerate() {
        scale(frame, rise(if incoming { i } else { n - 1 - i }, n));
    }
}
