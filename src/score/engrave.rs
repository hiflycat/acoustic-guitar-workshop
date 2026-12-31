//! TAB and numbered notation. The same mark list drives both staves,
//! including beams, carries across systems, and the final attack audit.

use super::layout::{Figure, LEFT, Placed, Row};
use super::notation::{BACKING, LEAD, Mark, Q};
use super::pdf::Align::Center;
use super::pdf::Font::{Bold, Roman, Strong};
use super::pdf::{ACCENT, INK, NOTE, WHITE, WIRE};
use super::{BOTTOM, GAP, Mode, Sheet};

struct Item<'a> {
    mark: &'a Mark<'a>,
    x: f64,
    hold: bool,
}

impl Sheet<'_> {
    pub(super) fn part(&mut self, row: &Row<'_>, top: f64, part: usize) {
        let numbered = self.mode == Mode::Song && part == LEAD;
        if numbered {
            self.pdf
                .text(LEFT + 7., top + 2.9, "简谱", Strong(8.25), NOTE, Center);
        } else {
            self.staff(row, top, part);
        }
        let mut items = Vec::new();
        for pos in &row.bars {
            let (y, v) = if numbered {
                (top - 6.4, top + 7.3)
            } else {
                (top, top + BOTTOM)
            };
            self.barline(pos, y, v);
            let start = items.len();
            for (j, m) in pos.bar.parts[part].iter().enumerate() {
                let x = if m.whole_rest() {
                    (pos.left + pos.right) / 2.
                } else {
                    pos.x[&m.tick]
                };
                if m.hit.is_some() && !m.tied {
                    self.attacks[part] += 1;
                }
                if numbered {
                    self.numbered(pos, j, x, top);
                } else {
                    self.tab_symbol(m, x, top, part);
                }
                let hold = numbered && matches!(pos.figures[j], Figure::Hold);
                items.push(Item { mark: m, x, hold });
            }
            if !numbered {
                self.beams(&items[start..], top);
            }
        }
        self.ties(row, &items, top, part);
    }

    fn staff(&self, row: &Row<'_>, top: f64, part: usize) {
        let c = &self.pdf;
        let right = row.bars.last().unwrap().right;
        for k in 0..6 {
            let y = top + GAP * k as f64;
            c.line(LEFT, y, right, y, WIRE, 0.48);
        }
        c.line(LEFT, top, LEFT, top + BOTTOM, INK, 0.85);
        for (i, ch) in ["T", "A", "B"].iter().enumerate() {
            let (cx, cy) = (LEFT + 7.5, top + 8.1 + i as f64 * 12.);
            c.rect(cx - 5., cy - 5.5, 10., 11., WHITE);
            c.text(cx, cy + 3.6, ch, Bold(10.7), INK, Center);
        }
        if row.start == 0 {
            c.rect(LEFT + 15.2, top + 3., 13.7, BOTTOM - 6., WHITE);
            for (k, n) in [self.meter, 4].iter().enumerate() {
                c.text(
                    LEFT + 22.,
                    top + 17.5 + k as f64 * 15.,
                    &n.to_string(),
                    Roman(18.),
                    INK,
                    Center,
                );
            }
        }
        if self.mode == Mode::Duo {
            let label = if part == LEAD {
                ["旋", "律"]
            } else {
                ["伴", "奏"]
            };
            for (k, ch) in label.iter().enumerate() {
                c.text(
                    LEFT - 11.,
                    top + 17. + k as f64 * 12.,
                    ch,
                    Strong(9.),
                    NOTE,
                    Center,
                );
            }
        }
    }

    fn barline(&self, pos: &Placed<'_>, y: f64, v: f64) {
        let c = &self.pdf;
        if pos.bar.end == self.bars.last().unwrap().end {
            c.line(pos.right - 4., y, pos.right - 4., v, INK, 0.75);
            c.rect(pos.right - 1.95, y, 1.95, v - y, INK);
        } else {
            c.line(pos.right, y, pos.right, v, INK, 0.77);
        }
    }

    fn tab_symbol(&mut self, m: &Mark<'_>, x: f64, top: f64, part: usize) {
        let c = &self.pdf;
        let Some(h) = m.hit else {
            c.rest(x, top, m);
            return;
        };
        let song = self.mode == Mode::Song;
        let bottom = top + BOTTOM;
        let string_y = |s: usize| top + (s - 1) as f64 * GAP;
        let strings = h.frets.iter().map(|&(s, _)| s);
        let wire = string_y(strings.clone().min().unwrap());
        let last = string_y(strings.max().unwrap());
        let brush = part == BACKING && !h.art.is_empty() && !m.tied;
        if m.base < 64 {
            let start = if brush && song {
                last + 4.4
            } else {
                wire + 3.7
            };
            c.line(x, start, x, bottom + 13., INK, 0.78);
            if m.base == 32 {
                for y in [bottom + 7.6, bottom + 10.3] {
                    c.line(x - 3.6, y + 1.4, x + 3.6, y - 1.4, INK, 1.5);
                }
            }
        }
        if brush {
            self.sweeps += 1;
            let u = if song { x } else { x - 7.35 };
            if h.art == "u" {
                c.arrow(u, wire - 1.4, last + 2.2);
            } else {
                c.arrow(u, last + 1.4, wire - 2.2);
            }
        }
        if song && m.tied {
            // A sustained brush must not print a second stroke.
            c.line(
                x - 2.65,
                top + 2.5 * GAP,
                x + 2.65,
                top + 2.5 * GAP,
                INK,
                1.2,
            );
        } else if !song || !brush {
            for &(s, fret) in &h.frets {
                let cy = string_y(s);
                if song {
                    c.rect(x - 3.22, cy - 3.27, 6.44, 6.54, WHITE);
                    c.cross(x, cy, 2.36, 1.11);
                } else {
                    let w = if fret > 9 { 12.45 } else { 7.12 };
                    c.rect(x - w / 2., cy - 3.78, w, 7.56, WHITE);
                    c.text(x, cy + 3.36, &fret.to_string(), Bold(9.8), INK, Center);
                }
            }
        }
        if m.dotted() {
            c.dot(
                x + if h.double_digit() { 8.7 } else { 6.1 },
                wire + 3.85,
                1.02,
                true,
            );
        }
    }

    fn numbered(&self, pos: &Placed<'_>, j: usize, x: f64, y: f64) {
        let c = &self.pdf;
        let marks = &pos.bar.parts[LEAD];
        let m = &marks[j];
        let Figure::Digit {
            step,
            octave,
            accidental,
        } = pos.figures[j]
        else {
            c.line(x - 3.3, y, x + 3.3, y, INK, 1.12);
            return;
        };
        if let Some(offset) = accidental {
            c.accidental(x - 6.15, y - 2.2, offset);
        }
        c.text(x, y + 3.86, &step.to_string(), Bold(11.3), INK, Center);
        if m.dotted() {
            c.dot(x + 5.6, y + 1.75, 1.04, true);
        }
        for k in 0..octave.abs() {
            let v = if octave > 0 {
                y - 6.45 - f64::from(k) * 2.65
            } else {
                y + 7.25 + m.flags() as f64 * 2.17 + f64::from(k) * 2.6
            };
            c.dot(x, v, 0.86, true);
        }
        for depth in 1..=m.flags() {
            let end = match marks.get(j + 1) {
                Some(next) if m.tick / Q == next.tick / Q && next.flags() >= depth => {
                    pos.x[&next.tick]
                }
                _ if m.dotted() => x + 7.,
                _ => x + 4.2,
            };
            let v = y + 5.95 + (depth - 1) as f64 * 2.18;
            c.line(x - 4.2, v, end, v, INK, 0.76);
        }
    }

    fn beams(&self, items: &[Item<'_>], top: f64) {
        let c = &self.pdf;
        let base = top + BOTTOM + 12.25;
        let connected = |m: &Mark<'_>| m.hit.is_some() && m.flags() > 0;
        for group in items.chunk_by(|a, b| {
            a.mark.tick / Q == b.mark.tick / Q && connected(a.mark) == connected(b.mark)
        }) {
            if !connected(group[0].mark) {
                continue;
            }
            if let [item] = group {
                for k in 0..item.mark.flags() {
                    c.flag(item.x, base - k as f64 * 3.5);
                }
                continue;
            }
            let layers = group.iter().map(|m| m.mark.flags()).max().unwrap();
            for layer in 1..=layers {
                let y = base - 3.25 * (layer - 1) as f64;
                for (j, item) in group.iter().enumerate() {
                    let (m, x) = (item.mark, item.x);
                    if m.flags() < layer {
                        continue;
                    }
                    if let Some(next) = group.get(j + 1).filter(|n| n.mark.flags() >= layer) {
                        c.line(x - 0.35, y, next.x + 0.35, y, INK, 1.95);
                    } else if j == 0 || group[j - 1].mark.flags() < layer {
                        // Isolated secondary beam: point the hook into its beat.
                        let back = j > 0 && (j + 1 == group.len() || m.tick % (2 * m.base) != 0);
                        let gap = group[if back { j - 1 } else { j + 1 }].x - x;
                        c.line(x, y, x + (gap * 0.48).clamp(-6., 6.), y, INK, 1.95);
                    }
                }
            }
        }
    }

    fn ties(&self, row: &Row<'_>, items: &[Item<'_>], top: f64, part: usize) {
        let c = &self.pdf;
        let numbered = self.mode == Mode::Song && part == LEAD;
        let y = top - if numbered { 10. } else { 6.25 };
        let before = row
            .start
            .checked_sub(1)
            .and_then(|i| self.bars[i].parts[part].last());
        let after = self
            .bars
            .get(row.start + row.bars.len())
            .and_then(|bar| bar.parts[part].first());
        for (j, item) in items.iter().enumerate() {
            let (m, x) = (item.mark, item.x);
            let Some(h) = m.hit else {
                continue;
            };
            let art = if !m.tied && part == LEAD {
                h.art.as_str()
            } else {
                ""
            };
            if item.hold || (!m.tied && art.is_empty()) {
                continue;
            }
            let (prev, u) = if j == 0 {
                (before, x - 13.)
            } else {
                (Some(items[j - 1].mark), items[j - 1].x)
            };
            let Some(prev) = prev.and_then(|m| m.hit) else {
                continue;
            };
            if numbered {
                c.arc(u + 1.2, x - 1.2, y, 4.6);
                c.text((u + x) / 2., top - 14.7, art, Bold(6.8), ACCENT, Center);
                continue;
            }
            c.arc(u + 1.1, x - 1.1, y, 4.9);
            c.text((u + x) / 2., top - 12.5, art, Bold(7.9), INK, Center);
            if art == "S" && j > 0 {
                let wire = top + (h.frets[0].0 - 1) as f64 * GAP;
                let dy = if h.midi() > prev.midi() { 2.15 } else { -2.15 };
                let a = u + if prev.double_digit() { 6.7 } else { 4.15 };
                let b = x - if h.double_digit() { 6.7 } else { 4.15 };
                if b - a >= 2.2 {
                    c.line(a, wire + dy, b, wire - dy, INK, 0.84);
                }
            }
        }
        if let Some(next) = after
            && (next.tied || (part == LEAD && next.hit.is_some_and(|h| !h.art.is_empty())))
        {
            c.arc(
                items.last().unwrap().x + 1.,
                row.bars.last().unwrap().right - 1.55,
                y,
                4.,
            );
        }
    }
}
