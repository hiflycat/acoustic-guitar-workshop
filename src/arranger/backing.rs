use std::collections::HashMap;

use super::{random::Random, shape, strum_sets, usable};
use crate::chart::{Chart, NAMES, TUNING};
use crate::plan::{Brush, Frets, Pick, Plan, Texture, Touch};

// B: bass; i, m, a: fingers from inside to top; D, d, u: full downstroke,
// upper strings and return. Each cell covers one or two beats.
const PATTERNS: [[&str; 8]; 3] = [
    [
        "Bmim", "Bimi", "Biam", "Bima", "Bmai", "Bimi", "Bmia", "Bimi",
    ],
    [
        "Bmdi", "Dimi", "Bimi", "Bmda", "Dmiu", "Bmad", "Bidu", "Dima",
    ],
    [
        "Didu", "Budu", "Dmid", "Dudu", "Bmdu", "Dmiu", "Dida", "DiDu",
    ],
];
const STROKES: &str = "Ddu";

struct Cell<'a> {
    chord: &'a str,
    frets: Frets,
    beat: usize,
    number: usize,
    end: f64,
    span: f64,
    mood: usize,
    pattern: &'static str,
    scale: f64,
    high: bool,
}

impl Cell<'_> {
    fn position(&self, string: usize) -> (usize, i32) {
        // Shapes end at string 1 and contain every string up to the bass.
        self.frets[self.frets.len() - string]
    }
}

#[derive(Clone, Copy)]
struct Action {
    at: f64,
    label: char,
    weight: f64,
    bass: Option<usize>,
    slot: i32,
}

struct Backing<'a, 'p> {
    chart: &'a Chart,
    style: &'a str,
    rng: &'p mut Random,
    plan: &'p mut Plan,
    last: [Option<usize>; 7],
    history: HashMap<&'a str, [u8; 2]>,
}

pub(super) fn accompany(chart: &Chart, style: &str, rng: &mut Random, plan: &mut Plan) {
    let mut hand = Backing {
        chart,
        style,
        rng,
        plan,
        last: [None; 7],
        history: HashMap::new(),
    };
    let beats = &chart.beats;
    let mut old = Frets::new();
    let mut i = 0;
    let mut number = 0;
    while i < beats.len() {
        let beat = &beats[i];
        let frets = shape(&beat.chord);
        if frets.is_empty() {
            hand.mark_texture(i, "rest");
            i += 1;
            old.clear();
            continue;
        }
        if !old.is_empty() && old != frets {
            hand.change(beat.t, &old, &frets);
        }
        let mut j = i + 1;
        if j < beats.len() && !beats[j].group && beats[j].chord == beat.chord {
            j += 1;
        }
        let end = beats.get(j).map_or(chart.duration, |b| b.t);
        let span = end - beat.t;
        let strength = beat.intensity;
        let mood = match style {
            "pick" => 0,
            "strum" => {
                if strength > 0.19 {
                    2
                } else {
                    1
                }
            }
            _ if strength > 0.635 => 2,
            _ if strength > 0.39 || number % 8 == 6 => 1,
            _ => 0,
        };
        let pattern = if style != "pick" && j == beats.len() && span > 0.25 {
            "D"
        } else if j == i + 1 {
            ["Bi", "Dm", "Du"][mood]
        } else {
            PATTERNS[mood][number % 8]
        };
        let cell = Cell {
            chord: &beat.chord,
            beat: i,
            number,
            end,
            span,
            mood,
            pattern,
            scale: (0.94 + 0.142 * strength) * hand.rng.uniform(0.963, 1.028),
            high: hand.rng.random() < 0.29 && frets.len() > 4,
            frets,
        };
        hand.play(&cell);
        old = cell.frets;
        number += 1;
        i = j;
    }

    // Releases use the final damped durations and consume draws in playing
    // order. Only then can we sort the layers by their actual onset times.
    for note in &mut plan.backing {
        note.rel = note.stop - ((note.stop - note.t) * 0.45).min(rng.uniform(0.050, 0.107));
    }
    plan.backing.sort_by(|a, b| a.t.total_cmp(&b.t));
}

impl<'a> Backing<'a, '_> {
    fn change(&mut self, t: f64, old: &Frets, new: &Frets) {
        let mut largest = 0;
        let mut sum = 0;
        // Align the high E strings and count travel on wound strings only.
        for ((_, a), (_, b)) in old.iter().rev().zip(new.iter().rev()).skip(2) {
            let distance = (a - b).abs();
            largest = largest.max(distance);
            sum += distance;
        }
        let probability = 0.14 + 0.152 * largest as f64 + 0.038 * sum as f64;
        if self.rng.random() < probability.min(0.88) {
            let strong = (largest > 2 || sum > 6) && self.rng.random() < 0.46;
            let db = if strong {
                self.rng.uniform(-48.1, -44.0)
            } else {
                self.rng.uniform(-54.3, -49.0)
            };
            self.plan.touches.push(Touch {
                t: t - self.rng.uniform(0.012, 0.048),
                what: "change".into(),
                db,
                strong,
                ..Touch::default()
            });
            if self.rng.random() < 0.25 {
                self.plan.touches.push(Touch {
                    t: t - 0.017,
                    what: "set-finger".into(),
                    db: self.rng.uniform(-54.0, -48.0),
                    ..Touch::default()
                });
            }
        }
    }

    fn actions(&mut self, cell: &Cell<'_>) -> Vec<Action> {
        let mut actions = Vec::with_capacity(7);
        let drift = self.rng.uniform(-0.006, 0.006);
        for (k, mut label) in cell.pattern.chars().enumerate() {
            let i = cell.beat + k / 2;
            let beat = &self.chart.beats[i];
            let dt = self
                .chart
                .beats
                .get(i + 1)
                .map_or(self.chart.duration, |b| b.t)
                - beat.t;
            let offbeat = k % 2 == 1;
            let [punch, shift] = beat.groove.unwrap_or([[0.58, 0.0], [0.42, 0.0]])[k % 2];
            let at = beat.t
                + if offbeat { dt * 0.5 + 0.005 } else { 0.0 }
                + drift
                + self.rng.uniform(-0.004, 0.004)
                + if offbeat { shift } else { shift * 0.46 };
            if self.style == "auto" && k > 0 && "du".contains(label) && punch < 0.15 {
                label = if offbeat { 'a' } else { 'm' };
            } else if self.style != "pick"
                && cell.mood != 0
                && offbeat
                && punch > 0.82
                && "mia".contains(label)
            {
                label = 'u';
            }

            // Accept a bass inversion only if a wound bass string can play it
            // without changing the chord grip.
            let bass = beat.bass.as_deref().filter(|_| !offbeat).and_then(|name| {
                cell.frets.iter().find_map(|&(s, fret)| {
                    (s >= 4 && NAMES[(TUNING[s] + fret) as usize % 12] == name).then_some(s)
                })
            });
            if bass.is_some() && label == 'D' && self.style == "auto" && cell.mood < 2 {
                label = 'B';
            }
            let slot = (i * 4 + (k % 2) * 2) as i32;
            actions.push(Action {
                at,
                label,
                weight: 0.84 + 0.29 * punch,
                bass,
                slot,
            });
            if cell.mood == 0
                && "ia".contains(label)
                && cell.pattern.len() == 4
                && k > 0
                && dt > 0.585
                && self.rng.random() < 0.24
            {
                actions.push(Action {
                    at: at + dt * 0.25 + self.rng.uniform(-0.008, 0.007),
                    label: 'm',
                    weight: 0.86,
                    bass: None,
                    slot: slot + 1,
                });
            }
        }
        actions
    }

    fn play(&mut self, cell: &Cell<'a>) {
        let actions = self.actions(cell);
        let first_pick = self.plan.backing.len();
        let first_brush = self.plan.brushes.len();
        for (i, &action) in actions.iter().enumerate() {
            if cell.end - action.at < 0.081 {
                continue;
            }
            let edge = cell.end - self.rng.uniform(0.008, 0.036);
            let next = actions[i + 1..]
                .iter()
                .find(|a| STROKES.contains(a.label))
                .map_or(edge, |a| a.at);
            if let Some(mode) = STROKES.find(action.label) {
                let mut stop = edge.min(next);
                if mode == 2 {
                    stop = stop.min(action.at + cell.span * 0.21);
                }
                self.sweep(cell, action, mode, stop);
            } else {
                self.pluck(cell, action, edge, next);
            }
        }
        // A pinch has two plucks in one slot. Layered strokes contribute only
        // one brush gesture to the score and to the texture changes.
        let slots: Vec<_> = self.plan.backing[first_pick..]
            .iter()
            .filter(|n| n.kind == 'p')
            .map(|n| n.slot)
            .collect();
        let pattern = match (self.plan.brushes.len() > first_brush, slots.is_empty()) {
            (true, true) => "brush",
            (true, false) => "mix",
            (false, true) => "rest",
            (false, false) if slots.windows(2).any(|w| w[0] == w[1]) => "roll",
            (false, false) => "pick",
        };
        self.mark_texture(cell.beat, pattern);
    }

    fn mark_texture(&mut self, beat: usize, pattern: &str) {
        if self
            .plan
            .textures
            .last()
            .is_none_or(|t| t.pattern != pattern)
        {
            self.plan.textures.push(Texture {
                beat,
                pattern: pattern.into(),
            });
        }
    }

    fn pluck(&mut self, cell: &Cell<'_>, a: Action, edge: f64, next: f64) {
        let frets = &cell.frets;
        let (mut s, power) = match a.label {
            'B' => (a.bass.unwrap_or(frets[0].0), 0.71),
            'i' => (frets[1].0.min(4), 0.45),
            'm' => (if cell.high { 2 } else { frets[2].0.min(3) }, 0.46),
            'a' => (if cell.high { 1 } else { frets[3].0.min(2) }, 0.414),
            _ => unreachable!("unknown picking pattern"),
        };
        if self.last[s].is_some_and(|j| a.at - self.plan.backing[j].t < 0.26) {
            let others: Vec<_> = [3, 2, 1].into_iter().filter(|&q| q != s).collect();
            s = self.rng.choice(&others);
        }

        // Soften and redirect an inner note that would double the lead or
        // clash by a semitone. Keep the bass on its intended pitch.
        let mut weight = a.weight;
        let h = self.chart.melody.partition_point(|n| n.t < a.at + 0.09);
        if h > 0 && a.label != 'B' {
            let lead = &self.chart.melody[h - 1];
            if lead.end > a.at && (TUNING[s] + cell.position(s).1 - lead.midi).abs() <= 1 {
                if let Some(&(other, _)) = frets[frets.len() - 4..]
                    .iter()
                    .filter(|&&(q, f)| {
                        (TUNING[q] + f - lead.midi).abs() >= 3
                            && self.last[q].is_none_or(|j| a.at - self.plan.backing[j].t > 0.18)
                    })
                    .min_by_key(|(q, _)| q.abs_diff(s))
                {
                    s = other;
                }
                weight *= 0.87;
            }
        }
        self.pick(
            a.at,
            edge.min(next + 0.018),
            cell.position(s),
            power * cell.scale * weight,
            'p',
            a.slot,
        );
        if a.label == 'B' && cell.mood == 0 && cell.number % 6 == 3 {
            self.pick(
                a.at + 0.007,
                edge,
                cell.position(2),
                0.31 * cell.scale,
                'p',
                a.slot,
            );
        }
    }

    fn pick(
        &mut self,
        t: f64,
        stop: f64,
        (string, fret): (usize, i32),
        force: f64,
        kind: char,
        slot: i32,
    ) {
        if stop - t < 0.055 || t >= self.chart.duration {
            return;
        }
        let notes = &mut self.plan.backing;
        if let Some(j) = self.last[string] {
            let old = &mut notes[j];
            if old.stop > t - 0.012 {
                old.stop = (old.t + 0.048).max(t - 0.012);
            }
        }
        self.last[string] = Some(notes.len());
        notes.push(Pick {
            t,
            stop,
            midi: TUNING[string] + fret,
            string,
            strength: force * self.rng.uniform(0.94, 1.055),
            kind,
            slot,
            ..Pick::default()
        });
    }

    fn sweep(&mut self, cell: &Cell<'a>, a: Action, mode: usize, end: f64) {
        let grip = &cell.frets;
        let frets = match mode {
            0 => grip.clone(),
            1 => grip[grip.len() - 4..].to_vec(),
            _ => grip.iter().rev().take(3).copied().collect(),
        };
        let mut weight = [0.855, 0.648, 0.384][mode] * cell.scale;
        if cell.pattern == "D" {
            weight *= 0.86;
        }
        weight *= a.weight;
        let key = if let Some(sets) = strum_sets(cell.chord) {
            let key = self.strum_key(cell.chord, sets[mode], end - a.at);
            if mode == 0 {
                let gain = match cell.chord {
                    "E" => 0.52,
                    "A" => 0.42,
                    "B" => 0.32,
                    "C#m" => 0.29,
                    "G#m" => 0.45,
                    _ => unreachable!("missing strum bass gain"),
                };
                self.pick(a.at + 0.003, end, grip[0], weight * gain, 'v', a.slot);
            }
            Some(key)
        } else {
            // Build the stroke from the actual fretted pitches, preserving
            // direction, string-to-string delay and the first-string accent.
            let mut at = a.at - 0.012;
            let speed = if mode == 2 {
                self.rng.uniform(0.006, 0.010)
            } else {
                self.rng.uniform(0.008, 0.013)
            };
            let kind = if mode == 2 { '^' } else { 'v' };
            for (j, &position) in frets.iter().enumerate() {
                let amp = weight * if j == 0 { 1.16 } else { 0.94 } / (frets.len() as f64).sqrt();
                self.pick(at, end, position, amp, kind, a.slot);
                at += speed * self.rng.uniform(0.76, 1.21);
            }
            None
        };
        self.plan.brushes.push(Brush {
            t: a.at,
            end,
            mode,
            weight,
            slot: a.slot,
            frets,
            key,
        });
    }

    fn strum_key(&mut self, chord: &'a str, ids: &[u8], duration: f64) -> String {
        let mut options: Vec<_> = ids
            .iter()
            .copied()
            .filter(|id| usable(&format!("{chord}-{id}")).unwrap_or(2.0) > duration.min(0.84))
            .collect();
        if options.is_empty() {
            options.extend_from_slice(ids);
        }
        // Take IDs are positive; zero means no history for that stroke.
        let history = self.history.entry(chord).or_default();
        let mut total = 0.0;
        let cumulative: Vec<_> = options
            .iter()
            .map(|&id| {
                total += if id == history[0] {
                    0.005
                } else if id == history[1] {
                    0.29
                } else {
                    1.0
                };
                total
            })
            .collect();
        let draw = self.rng.random() * total;
        let index = cumulative
            .partition_point(|&w| w <= draw)
            .min(options.len() - 1);
        let id = options[index];
        *history = [id, history[0]];
        format!("{chord}-{id}")
    }
}
