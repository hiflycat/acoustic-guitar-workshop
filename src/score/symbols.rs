//! Vector music symbols. These stay sharp when a part is enlarged or printed.

use super::notation::Mark;
use super::pdf::Segment::{Curve, Line};
use super::{BOTTOM, Canvas, GAP, INK};

impl Canvas {
    pub(super) fn arc(&self, x: f64, u: f64, y: f64, h: f64) {
        let d = u - x;
        if d < 3. {
            return;
        }
        let h = h.min(d * 0.32);
        self.path(
            x,
            y,
            &[
                Curve(x + 0.21 * d, y - h, u - 0.21 * d, y - h, u, y),
                Curve(u - 0.24 * d, y - h + 1.2, x + 0.24 * d, y - h + 1.2, x, y),
            ],
        );
    }

    pub(super) fn cross(&self, x: f64, y: f64, s: f64, weight: f64) {
        self.line(x - s, y - s, x + s, y + s, INK, weight);
        self.line(x - s, y + s, x + s, y - s, INK, weight);
    }

    pub(super) fn arrow(&self, x: f64, from: f64, to: f64) {
        let sign = if to > from { 1. } else { -1. };
        self.line(x, from, x, to - sign * 2.2, INK, 1.15);
        self.path(
            x,
            to,
            &[
                Line(x - 2.88, to - 6.4 * sign),
                Line(x, to - 4.95 * sign),
                Line(x + 2.88, to - 6.4 * sign),
            ],
        );
    }

    pub(super) fn rest(&self, x: f64, top: f64, mark: &Mark<'_>) {
        let y = top + BOTTOM / 2.;
        match mark.base {
            64 | 32 => {
                let v = top + 2. * GAP - if mark.base == 32 { 3.15 } else { 0. };
                self.rect(x - 3.85, v, 7.7, 3.15, INK);
            }
            16 => self.path(
                x - 1.4,
                y - 9.,
                &[
                    Line(x + 3.5, y - 3.6),
                    Line(x + 0.5, y + 0.7),
                    Line(x + 3.7, y + 4.1),
                    Curve(x + 0.6, y + 2.6, x - 3.7, y + 3.5, x, y + 8.7),
                    Curve(x - 7., y + 3.5, x - 3.2, y - 1.4, x + 2., y + 2.5),
                    Line(x - 3.2, y - 1.8),
                    Line(x + 0.3, y - 6.1),
                ],
            ),
            _ => {
                let last = (mark.flags() - 1) as f64;
                let x = x + 0.5;
                for j in 0..mark.flags() {
                    let u = x + 0.95 * (last - j as f64);
                    let v = y - 3.15 - last * 2.2 + 4.05 * j as f64;
                    self.dot(u - 2., v, 1.52, true);
                    self.path(
                        u - 3.2,
                        v + 0.6,
                        &[
                            Curve(u - 1., v + 2.35, u + 1.2, v + 0.65, u + 2.7, v - 1.1),
                            Line(u + 2.4, v + 0.27),
                            Curve(u + 1.65, v + 1.75, u - 1.8, v + 3., u - 3.2, v + 0.6),
                        ],
                    );
                }
                self.line(
                    x + 2.45 + 0.95 * last,
                    y - 4.1 - last * 2.2,
                    x - 0.75,
                    y + 5. + last * 1.95,
                    INK,
                    0.91,
                );
            }
        }
    }

    pub(super) fn flag(&self, x: f64, y: f64) {
        self.path(
            x - 0.36,
            y + 0.9,
            &[
                Curve(x + 1.1, y - 1.8, x + 7.3, y - 2.3, x + 5.1, y - 9.1),
                Curve(x + 5.05, y - 4.67, x + 1.05, y - 4.65, x - 0.36, y - 2.25),
            ],
        );
    }

    pub(super) fn accidental(&self, x: f64, y: f64, offset: i8) {
        match offset {
            1 => {
                for a in [0., 2.35] {
                    self.line(x - 1.45 + a, y + 3.7, x - 0.75 + a, y - 3.9, INK, 0.62);
                }
                for a in [0., 2.75] {
                    self.line(x - 2.4, y - 0.8 + a, x + 2.4, y - 2.2 + a, INK, 1.08);
                }
            }
            -1 => {
                self.line(x - 1.3, y - 5., x - 1.3, y + 3.6, INK, 0.74);
                self.path(
                    x - 1.4,
                    y - 0.65,
                    &[
                        Curve(x + 2.5, y - 3.75, x + 3.2, y + 1.3, x - 1.4, y + 3.9),
                        Curve(x + 1.6, y + 0.3, x + 0.7, y - 1.65, x - 1.4, y + 0.6),
                    ],
                );
            }
            _ => {
                self.line(x - 1.35, y - 4.1, x - 1.35, y + 2.1, INK, 0.7);
                self.line(x + 1.35, y - 2.4, x + 1.35, y + 4.1, INK, 0.7);
                for a in [0., 3.2] {
                    self.line(x - 1.35, y - 1. + a, x + 1.35, y - 2.15 + a, INK, 1.02);
                }
            }
        }
    }
}
