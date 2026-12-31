//! One seeded performance shared by the renderer and the score.

use crate::chart::{Chart, NAMES, parts};
use crate::plan::{Frets, Plan};

#[path = "arranger/backing.rs"]
mod backing;
#[path = "arranger/melody.rs"]
mod melody;
#[path = "arranger/random.rs"]
mod random;
pub use random::Random;

#[cfg(test)]
#[path = "arranger/tests.rs"]
mod tests;

/// Plan a validated chart. The order of the lead matches the source notes.
/// Each brush is counted once, even when it also has individual backing
/// layers. Only backing notes of kind `p` count as plucked accompaniment.
pub fn plan(chart: &Chart, style: &str, seed: i64) -> Plan {
    plan_with_rng(chart, style, seed).0
}

/// Return the same score plan and the exact point at which the sampler
/// continues the performance's random sequence. No audio assets are loaded.
pub fn plan_with_rng(chart: &Chart, style: &str, seed: i64) -> (Plan, Random) {
    let mut rng = Random::new(seed);
    let mut plan = Plan::default();
    backing::accompany(chart, style, &mut rng, &mut plan);
    melody::play(chart, &mut rng, &mut plan);
    (plan, rng)
}

/// Return the sounding strings, bass first. All shapes use a contiguous set of
/// strings ending on the high E, including the movable barre shapes.
pub fn shape(chord: &str) -> Frets {
    let open = match chord {
        "E" => "022100",
        "Em" => "022000",
        "A" => "02220",
        "Am" => "02210",
        "D" => "0232",
        "Dm" => "0231",
        "G" => "320003",
        "C" => "32010",
        "E7" => "020100",
        "Em7" => "020000",
        "A7" => "02020",
        "Am7" => "02010",
        "D7" => "0212",
        "Dm7" => "0211",
        "G7" => "320001",
        "C7" => "32310",
        "B7" => "21202",
        _ => "",
    };
    if !open.is_empty() {
        return (1..=open.len())
            .rev()
            .zip(open.bytes().map(|b| i32::from(b - b'0')))
            .collect();
    }

    let (pitch, quality) = parts(chord);
    let Some(root) = NAMES.iter().position(|&n| n == pitch) else {
        return Frets::new();
    };
    let minor = quality.contains('m');
    let seventh = if quality.contains('7') { 0 } else { 2 };
    let six = (root as i32 - 4).rem_euclid(12);
    let five = (root as i32 - 9).rem_euclid(12);
    let (base, offsets): (i32, &[i32]) = if six < five {
        (six, &[0, 2, seventh, if minor { 0 } else { 1 }, 0, 0])
    } else {
        (five, &[0, 2, seventh, if minor { 1 } else { 2 }, 0])
    };
    (1..=offsets.len())
        .rev()
        .zip(offsets.iter().map(|f| base + f))
        .collect()
}

/// Whole-chord recordings in full, upper-string and return-stroke order.
pub fn strum_sets(chord: &str) -> Option<[&'static [u8]; 3]> {
    match chord {
        "E" => Some([&[2, 11, 20], &[11, 12, 20, 21], &[21, 22, 11]]),
        "B" => Some([&[1, 2, 12, 21], &[1, 12, 19, 21], &[12, 19, 21, 2, 1]]),
        "A" => Some([&[1, 11, 2], &[11, 12, 22, 1], &[2, 4, 12, 22]]),
        "C#m" => Some([&[1, 3, 19, 22], &[1, 3, 10, 12, 19], &[12, 3, 21, 22, 2]]),
        "G#m" => Some([&[10, 11, 12], &[1, 3, 10, 11, 12], &[19, 21, 3, 10, 1]]),
        _ => None,
    }
}

/// Limit playback to the first attack on multi-attack recordings.
pub fn usable(key: &str) -> Option<f64> {
    match key {
        "E-11" => Some(0.94),
        "E-20" => Some(1.18),
        "B-19" => Some(0.51),
        "E-21" => Some(0.72),
        "G#m-3" => Some(0.61),
        _ => None,
    }
}
