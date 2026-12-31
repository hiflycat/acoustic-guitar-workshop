use super::random::Random;
use crate::chart::{Chart, Note, TUNING};
use crate::plan::{Pick, Plan, Touch};

struct Hand<'a> {
    pos: f64,
    last_slip: f64,
    rng: &'a mut Random,
    touches: &'a mut Vec<Touch>,
}

pub(super) fn play(chart: &Chart, rng: &mut Random, plan: &mut Plan) {
    let mut hand = Hand {
        pos: 4.0,
        last_slip: -2.0,
        rng,
        touches: &mut plan.touches,
    };
    let lead = &mut plan.lead;
    lead.reserve(chart.melody.len());
    for item in &chart.melody {
        if let Some(note) = hand.pick(item, lead.last_mut()) {
            lead.push(note);
        }
    }

    // A link can move its predecessor to another string. Finish all links
    // before optimizing fast solos; leave vocal phrasing and pickups alone.
    if chart.melody.iter().all(|n| n.source == "instrument")
        && lead.windows(2).any(|w| w[1].t - w[0].t < 0.25)
    {
        fit_fast_solo(lead);
    }
}

fn positions(midi: i32) -> impl Iterator<Item = (usize, i32)> {
    (1..=6).filter_map(move |string| {
        let fret = midi - TUNING[string];
        (0..=16).contains(&fret).then_some((string, fret))
    })
}

impl Hand<'_> {
    fn cost(&self, (string, fret): (usize, i32)) -> f64 {
        0.58 * (fret as f64 - self.pos).abs()
            + if fret == 0 { 0.53 } else { 0.0 }
            + 0.16 * string.abs_diff(2) as f64
            + 0.20 * (fret - 9).max(0) as f64
    }

    fn pick(&mut self, item: &Note, previous: Option<&mut Pick>) -> Option<Pick> {
        let t = item.t + self.rng.uniform(-0.006, 0.006);
        let attack = item.attack.unwrap_or(0.43);
        let strength = (0.936 + 0.15 * attack)
            * item.velocity
            * self.rng.uniform(0.96, 1.06)
            * if item.source == "voice" { 1.06 } else { 0.993 };
        let (string, _) =
            positions(item.midi).min_by(|&a, &b| self.cost(a).total_cmp(&self.cost(b)))?;
        let mut note = Pick {
            t,
            midi: item.midi,
            string,
            stop: (t + 3.5).min(item.end + self.rng.uniform(0.044, 0.108)),
            rel: (t + 3.32).min(item.end - 0.012),
            strength,
            kind: 'p',
            slot: -1,
            ..Pick::default()
        };
        if let Some(prev) = previous {
            self.connect(prev, &mut note, attack);
        }
        let fret = note.midi - TUNING[note.string];
        self.pos = 0.53 * self.pos + 0.47 * fret.max(2) as f64;
        Some(note)
    }

    fn connect(&mut self, prev: &mut Pick, note: &mut Pick, attack: f64) {
        let diff = note.midi - prev.midi;
        let dt = note.t - prev.t;
        let gap = note.t - prev.rel;
        // A linked predecessor is tied to its string. An ordinary pluck can
        // still be reassigned if that makes the new link playable.
        let cost = |(s, f)| self.cost((s, f)) + if s != prev.string { 0.55 } else { 0.0 };
        if 0.091 < dt
            && dt < 0.91
            && -0.055 < gap
            && gap < 0.120
            && (1..=5).contains(&diff.abs())
            && let Some((string, fret)) = positions(note.midi)
                .filter(|&(s, f)| {
                    (0..=14).contains(&(f - diff)) && (prev.art.is_empty() || prev.string == s)
                })
                .min_by(|&a, &b| cost(a).total_cmp(&cost(b)))
        {
            let slide = diff.abs() >= 2 && fret.min(fret - diff) > 0 && dt > 0.149;
            let bond = (1.43 - 1.27 * attack).min(1.32) * if gap > 0.07 { 0.55 } else { 1.0 };
            let prob = if diff < 0 { 0.73 } else { 0.53 } * bond;
            if slide && self.rng.random() < bond * if diff.abs() <= 3 { 0.15 } else { 0.25 } {
                note.art = "S".into();
            } else if diff.abs() <= 3
                && self.rng.random() < prob * if dt < 0.4 { 1.04 } else { 0.64 }
            {
                note.art = if diff > 0 { "H" } else { "P" }.into();
            }
            if !note.art.is_empty() {
                note.string = string;
                prev.string = string;
                self.link(prev, note);
                return;
            }
        }

        if diff == 0 && dt < 0.35 {
            note.strength *= self.rng.uniform(0.925, 1.012);
        }
        if gap < 0.125 {
            note.legato = if diff != 0 && dt < 0.38 && attack < 0.59 {
                0.58
            } else {
                0.15
            };
            if note.string == prev.string || diff == 0 {
                prev.rel = note.t - (dt * 0.41).min(self.rng.uniform(0.034, 0.072));
                prev.stop = note.t + self.rng.uniform(0.002, 0.011);
            } else if matches!(diff.abs(), 3..=5 | 7..=9 | 12) {
                prev.rel = note.t + self.rng.uniform(0.02, 0.082);
                prev.stop = prev.rel + self.rng.uniform(0.054, 0.098);
            }
        }
        let fret = note.midi - TUNING[note.string];
        if note.t - self.last_slip > 0.95
            && (fret as f64 - self.pos).abs() >= 3.0
            && dt < 2.1
            && self.rng.random() < 0.43
        {
            self.touches.push(Touch {
                t: note.t - self.rng.uniform(0.013, 0.035),
                lead: true,
                what: "position".into(),
                db: self.rng.uniform(-56.0, -50.0),
                strong: false,
                duration: Some(self.rng.uniform(0.05, 0.098)),
            });
            self.last_slip = note.t;
        }
    }

    fn link(&mut self, prev: &mut Pick, note: &mut Pick) {
        note.strength *= if note.art == "H" { 0.95 } else { 0.91 };
        let width = if note.art == "S" {
            self.rng.uniform(0.017, 0.023)
        } else {
            self.rng.uniform(0.010, 0.016)
        };
        prev.rel = note.t - 0.60 * width;
        prev.stop = prev.rel + width;
        let touch = match note.art.as_str() {
            "S" => {
                note.smove = (0.51 * (note.t - prev.t)).min(self.rng.uniform(0.061, 0.126));
                self.last_slip = note.t;
                Touch {
                    t: note.t + self.rng.uniform(-0.006, 0.007),
                    lead: true,
                    what: "slide-contact".into(),
                    db: self.rng.uniform(-52.0, -47.8),
                    strong: (note.midi - prev.midi).abs() > 3,
                    duration: Some(note.smove),
                }
            }
            "H" => Touch {
                t: note.t + 0.001,
                lead: true,
                what: "hammer-tap".into(),
                db: self.rng.uniform(-43.0, -38.7),
                ..Touch::default()
            },
            "P" => Touch {
                t: note.t - 0.002,
                lead: true,
                what: "pull-release".into(),
                db: self.rng.uniform(-49.0, -43.8),
                ..Touch::default()
            },
            _ => unreachable!("unknown articulation"),
        };
        self.touches.push(touch);
    }
}

/// Minimize fast fret travel across the whole line while retaining every
/// pitch, slide and hammer/pull link. String 0 is the initial empty state.
fn fit_fast_solo(notes: &mut [Pick]) {
    let mut route = Vec::with_capacity(notes.len());
    let mut costs = [f64::INFINITY; 7];
    costs[0] = 0.0;
    for (i, note) in notes.iter().enumerate() {
        let fast = i > 0 && note.t - notes[i - 1].t < 0.25;
        let mut row = [0; 7];
        let mut next = [f64::INFINITY; 7];
        for (string, fret) in positions(note.midi) {
            if note.art == "S" && notes[i - 1].midi.min(note.midi) <= TUNING[string] {
                continue;
            }
            for (previous, &cost) in costs.iter().enumerate() {
                if !cost.is_finite() || (!note.art.is_empty() && previous != string) {
                    continue;
                }
                let travel = if fast {
                    let last = notes[i - 1].midi - TUNING[previous];
                    let delta = if fret != 0 && last != 0 {
                        (fret - last).abs()
                    } else {
                        1
                    };
                    0.10 * delta as f64
                        + 1.5 * (delta - 4).max(0) as f64
                        + 0.14 * string.abs_diff(previous) as f64
                } else {
                    0.0
                };
                let total = cost + travel + if string != note.string { 0.5 } else { 0.0 };
                if total < next[string] {
                    next[string] = total;
                    row[string] = previous;
                }
            }
        }
        costs = next;
        route.push(row);
    }
    let mut string = (1..=6)
        .min_by(|&a, &b| costs[a].total_cmp(&costs[b]))
        .unwrap();
    for (note, row) in notes.iter_mut().zip(route).rev() {
        note.string = string;
        string = row[string];
    }

    // A string may still ring when a later attack returns after a skip.
    let mut ringing: [Option<usize>; 7] = [None; 7];
    for i in 0..notes.len() {
        let string = notes[i].string;
        let edge = notes[i].t - 0.008;
        if let Some(j) = ringing[string]
            && notes[i].art.is_empty()
            && notes[j].stop > edge
        {
            let old = &mut notes[j];
            old.stop = edge;
            old.rel = old.rel.min(edge - ((edge - old.t) * 0.4).min(0.045));
        }
        ringing[string] = Some(i);
    }
}
