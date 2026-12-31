use std::collections::HashMap;

use super::Note;
use crate::{
    arranger::Random,
    chart::TOP_NOTE,
    plan::{Pick, Plan},
};

// The order of these calibrated layers, and of notes.json for unlisted
// frets, is significant for a seeded performance.
fn options(midi: i32) -> &'static str {
    match midi {
        40 => "1A01 1B01 2A01 2B01",
        44 => "1B04 2B04 2A04 1A04 2A03",
        45 => "1A04 1B04 2A04 2B04",
        47 => "2A06 2B06 2B05 2A05 1B06 3A05",
        49 => "1A07 1B07 2A06 2B06 2A07 2B07",
        51 => "1A08 1B08 2A08 2B08",
        52 => "1A09 1B09 1A08 3A09 2A08",
        54 => "1A09 1B09 2A09 2B09 2A10 3A09",
        56 => "1A11 1B11 2A11 2B11 3A11",
        57 => "1A12 1B12 2A12 2B12 3A12 1B11",
        59 => "1A13 1B13 2A13 2B13 3A13 1A14 2B14 1A12",
        61 => "1A14 1B14 2A14 2B14 2B15",
        63 => "2B15 1AB_01 1BB_01 2AII_04 2BII_04 2B16",
        64 => "2AII_04 2BII_04 1AB_01 1BB_01 2B16",
        66 => "1A17 1B17 2A17 2B17 1AB_02 2AB_03 2BB_03",
        68 => "1A18 1B18 1AB_03 1BB_03 2AB_03 2BB_03 2A19 2B19 1A19 1BB_04",
        69 => "2A19 2B19 1A19 1AB_04 1BB_04",
        71 => "2A21 2B21 3A21",
        73 => "2A21 2B21 1B22",
        // Rounder finger takes above the twelfth fret.
        76 => "2A23 2B23 1B23",
        77 => "2A23 2B23 2A24 2B24",
        78 => "2A24 2B24 1B24",
        _ => "",
    }
}

const EXCLUDE: &[&str] = &[
    "L3A_01", "L3A_03", "L3A_04", "L3A_07", "L3A_10", "L3A_15", "L3A_16", "L3A_19", "L1A_15",
    "L1A_21", "L1B_21", "L3A_22",
];

pub(super) fn pools(notes: &HashMap<String, Note>, order: &[String]) -> HashMap<i32, Vec<String>> {
    let mut patches = HashMap::new();
    for midi in 40..=TOP_NOTE {
        let mut pool: Vec<_> = options(midi)
            .split_whitespace()
            .map(|s| format!("L{}_{}", &s[..2], &s[2..]))
            .filter(|k| notes.get(k).is_some_and(|n| midi.abs_diff(n.n) <= 1))
            .collect();
        if pool.is_empty() {
            // Fill chromatic gaps using only the nearest usable recorded fret.
            let mut nearest = 1;
            for key in order {
                let n = &notes[key];
                let distance = midi.abs_diff(n.n);
                if distance > nearest
                    || n.c.abs() >= 25.0
                    || key.ends_with("_1")
                    || EXCLUDE.contains(&key.as_str())
                {
                    continue;
                }
                if distance < nearest {
                    pool.clear();
                    nearest = distance;
                }
                pool.push(key.clone());
            }
        }
        patches.insert(midi, pool);
    }
    patches
}

fn weight(key: &str) -> f64 {
    match key {
        "L2A_09" | "L2A_10" | "L2B_16" => 0.42,
        "L2B_09" => 0.38,
        "L3A_09" | "L2B_13" => 0.7,
        "L3A_11" => 1.27,
        "L2B_15" => 1.11,
        "L2A_II_04" => 1.06,
        "L1A_B_02" => 0.52,
        "L2B_B_02" => 0.55,
        "L2A_17" => 1.48,
        "L1A_13" => 0.78,
        "L1A12" => 0.76,
        "L2B_17" => 1.16,
        "L2A_B_03" => 1.32,
        "L1A_18" => 0.8,
        "L2A_19" => 1.26,
        "L1B_B_04" => 0.77,
        "L1B_22" => 0.6,
        _ => 1.0,
    }
}

fn variation(key: &str, pick: &Pick, target: f64) -> f64 {
    // Bank::open checked the layer digit and ASCII key before building pools.
    let layer = f64::from(key.as_bytes()[1] - b'0');
    let suffix = &key[4..];
    let duration = pick.stop - pick.t;
    let mut w = weight(key) * (-0.59 * (layer - target).powi(2)).exp();
    w *= match pick.midi {
        66 if duration > 0.56 && matches!(suffix, "B_02" | "II_05") => 0.01,
        71 if duration > 0.67 && key == "L3A_21" => 0.001,
        59 if duration > 0.52 && suffix == "13" => 0.68,
        _ => 1.0,
    };
    if !pick.art.is_empty() && matches!(suffix, "16" | "14") {
        w *= 0.60;
    }
    w
}

pub(super) fn select(
    patches: &HashMap<i32, Vec<String>>,
    plan: &Plan,
    rng: &mut Random,
) -> (Vec<String>, Vec<String>) {
    let mut backing = vec![String::new(); plan.backing.len()];
    let mut lead = vec![String::new(); plan.lead.len()];
    let mut events = Vec::with_capacity(backing.len() + lead.len());
    for (is_lead, picks, keys) in [
        (false, &plan.backing, &mut backing),
        (true, &plan.lead, &mut lead),
    ] {
        events.extend(picks.iter().zip(keys).map(|(p, key)| (p, is_lead, key)));
    }
    events.sort_by(|a, b| a.0.t.total_cmp(&b.0.t));

    let mut recent = HashMap::new();
    let mut played = HashMap::new();
    let mut cumulative = Vec::new();
    for (pick, is_lead, output) in events {
        let Some(pool) = patches.get(&pick.midi).filter(|pool| !pool.is_empty()) else {
            // Leave the key empty: take() reports the missing MIDI pitch.
            continue;
        };
        let target = if is_lead {
            1.6 + (pick.strength - 0.89) * 1.9
        } else {
            1.6 + (pick.strength - 0.41) * 2.1
        }
        .clamp(1.0, 2.5);
        let history = recent.entry((pick.midi, is_lead)).or_insert([""; 4]);
        cumulative.clear();
        let mut total = 0.0;
        for key in pool {
            let key = key.as_str();
            let mut w = variation(key, pick, target);
            if key == history[0] {
                w *= 0.0001;
            }
            if history[..2].contains(&key) {
                w *= 0.21;
            }
            if history.contains(&key) {
                w *= 0.65;
            }
            // A recent use on either guitar counts, including a neighbouring fret.
            if pick.t - played.get(key).copied().unwrap_or(-10.0) < 0.44 {
                w *= 0.003;
            }
            total += w;
            cumulative.push(total);
        }
        let draw = rng.random() * total;
        let index = cumulative
            .partition_point(|&w| w <= draw)
            .min(pool.len() - 1);
        let chosen = pool[index].as_str();
        history.rotate_right(1);
        history[0] = chosen;
        played.insert(chosen, pick.t);
        output.push_str(chosen);
    }
    (backing, lead)
}
