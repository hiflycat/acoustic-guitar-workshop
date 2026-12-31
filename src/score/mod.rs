//! A4 guitar scores. Rhythmic spelling and page layout both use the same
//! immutable performance plan as the audio renderer.

mod engrave;
mod layout;
mod notation;
mod pdf;
mod symbols;
#[cfg(test)]
mod tests;

use crate::arranger::shape;
use crate::chart::{Chart, NAMES, spell};
use crate::lyrics;
use crate::plan::{Plan, Texture};
use anyhow::{Context, Result, bail, ensure};
use layout::{L, LEFT, R, Row, Word};
use notation::{BACKING, LEAD, Measure, Q};
use pdf::Align::{Center, FitCenter, FitLeft, Left, Right};
use pdf::Font::{Bold, Cn, Display, Sans, Strong};
use pdf::{ACCENT, Canvas, INK, NOTE, W};
use std::path::Path;

const GAP: f64 = 7.9;
const BOTTOM: f64 = 5. * GAP;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Song,
    Lead,
    Duo,
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Song => "弹唱谱",
            Self::Lead => "旋律六线谱",
            Self::Duo => "双吉他谱",
        }
    }
}

/// Engrave the planned fingering, articulation and strum directions without
/// opening a sample bank. Returns the number of pages written.
pub fn export(file: &Path, chart: &Chart, plan: &Plan, title: &str, mode: &str) -> Result<usize> {
    let mode = match mode {
        "song" => Mode::Song,
        "lead" => Mode::Lead,
        "duo" => Mode::Duo,
        _ => bail!("未知的谱面类型：{mode}"),
    };
    let key = spell(&chart.major_scale, &chart.major_scale);
    let pitch = NAMES
        .iter()
        .position(|&name| name == chart.major_scale)
        .context("编配中的调号有误。")?;
    let tonic = 60 + (pitch as i32 + 6) % 12 - 6;
    let tracks = notation::performance(chart, plan)?;
    ensure!(
        mode != Mode::Lead || !tracks[LEAD].is_empty(),
        "没有识别到可单独出谱的旋律，请选择弹唱谱或双吉他谱。"
    );
    let (meter, mut bars) = notation::measures(chart, &tracks, mode)?;
    // Trim complete bars of recording tail only. Keep rests within the song.
    while bars.len() > 1
        && bars
            .last()
            .unwrap()
            .parts
            .iter()
            .flatten()
            .all(|m| m.hit.is_none())
    {
        bars.pop();
    }
    let onsets: Vec<_> = bars
        .iter()
        .flat_map(|b| &b.parts[LEAD])
        .filter(|m| m.hit.is_some() && !m.tied)
        .map(|m| m.tick)
        .collect();
    let words = lyrics::align(chart, &onsets, bars.last().unwrap().end);
    let rows = layout::systems(&bars, mode, tonic, &words)?;
    let pages = layout::pages(&rows, mode)?;
    let mut sheet = Sheet {
        pdf: Canvas::new(&format!("{title} · {key} 调 · {}", mode.name()))?,
        mode,
        key,
        chart,
        title,
        meter,
        bars: &bars,
        textures: &plan.textures,
        attacks: [0; 2],
        sweeps: 0,
        printed: Vec::with_capacity(words.len()),
    };
    for (i, page) in pages.iter().enumerate() {
        sheet.pdf.begin_page();
        sheet.header(i + 1, pages.len());
        for &(j, top) in page {
            sheet.row(&rows[j], top);
        }
        sheet.pdf.end_page();
    }
    ensure!(sheet.printed.into_iter().eq(&words), "歌词未完整写入乐谱。");
    let backing = if mode == Mode::Lead {
        0
    } else {
        tracks[BACKING].len()
    };
    ensure!(
        sheet.attacks == [tracks[LEAD].len(), backing]
            && (mode == Mode::Lead || sheet.sweeps == plan.brushes.len()),
        "谱面的起音或扫弦数量和演奏不一致。"
    );
    sheet.pdf.save(file)?;
    Ok(pages.len())
}

struct Sheet<'a> {
    pdf: Canvas,
    mode: Mode,
    key: String,
    chart: &'a Chart,
    title: &'a str,
    meter: usize,
    bars: &'a [Measure<'a>],
    textures: &'a [Texture],
    attacks: [usize; 2],
    sweeps: usize,
    printed: Vec<&'a Word>,
}

impl<'a> Sheet<'a> {
    fn header(&self, index: usize, count: usize) {
        let c = &self.pdf;
        let name = self.mode.name();
        if index == 1 {
            let (artist, title) = self.title.rsplit_once(" - ").unwrap_or(("", self.title));
            let title = if title.is_empty() { self.title } else { title };
            c.text(
                W / 2.,
                49.,
                title,
                Display(24.),
                INK,
                FitCenter(R - L - 20.),
            );
            c.text(L, 70., name, Strong(10.5), ACCENT, Left);
            let gap = match self.mode {
                Mode::Song => 47.,
                Mode::Lead => 68.,
                Mode::Duo => 57.,
            };
            c.text(L + gap, 70., artist, Cn(10.), NOTE, FitLeft(185.));
            let source = self
                .chart
                .source_scale
                .as_deref()
                .unwrap_or(&self.chart.major_scale);
            let info = format!(
                "原调 {}    选调 {}    标准调弦    Capo 0",
                spell(source, source),
                self.key
            );
            c.text(R, 70., &info, Cn(9.2), NOTE, Right);
            c.line(L, 80., R, 80., NOTE, 0.65);
        } else {
            c.text(L, 29., self.title, Strong(10.), INK, FitLeft(315.));
            let meta = format!(
                "{name}    /    {} 调    {}/4    {:.0} BPM",
                self.key, self.meter, self.chart.bpm
            );
            c.text(R, 29., &meta, Cn(8.5), NOTE, Right);
            c.line(L, 38., R, 38., NOTE, 0.55);
        }
        c.line(L, 799., R, 799., [0xaa, 0xb1, 0xaf], 0.5);
        let foot = match self.mode {
            Mode::Song => {
                "× 拨弦    ↑ 下扫    ↓ 回扫    简谱：H 击弦    P 勾弦    S 滑音    0 休止    — 延长一拍"
            }
            Mode::Lead => "H 击弦    P 勾弦    S 滑音    同音弧线连奏    双斜线符干为二分音符",
            Mode::Duo => "上行旋律，下行伴奏    H 击弦    P 勾弦    S 滑音    ↑ 下扫    ↓ 回扫",
        };
        c.text(L, 815., foot, Cn(8.15), NOTE, Left);
        c.text(
            R,
            815.,
            &format!("木吉他工坊     {index} / {count}"),
            Cn(8.3),
            NOTE,
            Right,
        );
    }

    fn diagram(&self, cx: f64, top: f64, chord: &str) {
        let c = &self.pdf;
        c.text(
            cx,
            top - 39.,
            &spell(chord, &self.chart.major_scale),
            Bold(11.6),
            INK,
            Center,
        );
        let frets = shape(chord);
        let base = frets.iter().map(|&(_, f)| f).min().unwrap_or(0);
        let first = if frets.iter().any(|&(_, f)| f > 4) {
            base.max(1)
        } else {
            1
        };
        let (dx, dy) = (4.82, 5.65);
        let (x, y) = (cx - dx * 2.5, top - 31.);
        if first > 1 {
            c.text(x - 1.9, y + 4.8, &first.to_string(), Bold(6.9), INK, Right);
        }
        for k in 0..5 {
            let v = y + dy * k as f64;
            let weight = if k == 0 && first == 1 { 1.12 } else { 0.46 };
            c.line(x, v, x + dx * 5., v, INK, weight);
        }
        // The sixth string is on the left. A full barre joins the outer
        // fingers that share the lowest stopped fret.
        let level = |fret: i32| y + (f64::from(fret - first) + 0.5) * dy;
        let mut barre = vec![];
        for k in 0..6 {
            let u = x + dx * k as f64;
            c.line(u, y, u, y + dy * 4., INK, 0.43);
            match frets.iter().find(|&&(s, _)| s == 6 - k) {
                None => c.cross(u, y - 3.4, 1.23, 0.63),
                Some((_, 0)) => c.dot(u, y - 3.4, 1.42, false),
                Some(&(_, fret)) => {
                    c.dot(u, level(fret), 1.85, true);
                    if fret == base {
                        barre.push(u);
                    }
                }
            }
        }
        if barre.len() >= 2 {
            c.line(
                barre[0],
                level(base),
                barre[barre.len() - 1],
                level(base),
                INK,
                3.35,
            );
        }
    }

    fn chords(&self, row: &Row<'_>, top: f64) {
        for (i, pos) in row.bars.iter().enumerate() {
            let bar = pos.bar;
            let repeat = i == 0 && bar.changes.first() != Some(&bar.start);
            for tick in repeat
                .then_some(bar.start)
                .into_iter()
                .chain(bar.changes.iter().copied())
            {
                let x = pos.x[&tick];
                let chord = &self.chart.beats[tick / Q].chord;
                if chord == "-" {
                    if tick != 0 {
                        let y = top - if self.mode == Mode::Song { 35. } else { 23. };
                        self.pdf.text(x, y, "N.C.", Sans(9.), NOTE, Center);
                    }
                } else if self.mode == Mode::Song {
                    self.diagram(x, top, chord);
                } else {
                    self.pdf.text(
                        x,
                        top - 24.,
                        &spell(chord, &self.chart.major_scale),
                        Bold(12.2),
                        INK,
                        Center,
                    );
                }
            }
        }
    }

    fn texture_labels(&self, row: &Row<'_>, top: f64) {
        let start = row.bars[0].bar.start;
        let end = row.bars.last().unwrap().bar.end;
        let at = self
            .textures
            .partition_point(|t| t.beat * Q <= start)
            .saturating_sub(1);
        let mut labels: Vec<_> = self.textures[at..]
            .iter()
            .take_while(|t| t.beat * Q < end)
            .map(|t| match t.pattern.as_str() {
                "rest" => "休止",
                "pick" => "分解",
                "mix" => "拨扫",
                "roll" => "双音",
                "brush" => "扫弦",
                _ => "交替",
            })
            .collect();
        labels.dedup();
        if labels.len() > 3 {
            labels = vec!["交替"];
        }
        for (j, label) in labels.iter().enumerate() {
            let y = top + 22. + (j as f64 - (labels.len() - 1) as f64 / 2.) * 11.;
            self.pdf
                .text(LEFT - 12., y, label, Strong(7.6), ACCENT, Center);
        }
    }

    fn row(&mut self, row: &Row<'a>, top: f64) {
        let bar = row.bars[0].bar;
        let c = &self.pdf;
        if row.start == 0 {
            c.text(
                L,
                top - 36.,
                &format!("1 = {}", self.key),
                Bold(10.9),
                INK,
                Left,
            );
            c.quarter(L + 3., top - 20.);
            c.text(
                L + 9.,
                top - 18.,
                &format!("= {:.0}", self.chart.bpm),
                Bold(9.4),
                INK,
                Left,
            );
        } else {
            c.text(L, top - 22., &bar.number.to_string(), Bold(9.3), NOTE, Left);
            let t = self.chart.beats[bar.start / Q].t.round_ties_even() as usize;
            c.text(
                L,
                top - 10.,
                &format!("{:02}:{:02}", t / 60, t % 60),
                Sans(7.3),
                NOTE,
                Left,
            );
        }
        self.chords(row, top);
        match self.mode {
            Mode::Song => {
                self.texture_labels(row, top);
                self.part(row, top, BACKING);
                self.part(row, top + 75., LEAD);
            }
            Mode::Lead => self.part(row, top, LEAD),
            Mode::Duo => {
                self.part(row, top, LEAD);
                self.pdf
                    .line(LEFT, top, LEFT, top + 72. + BOTTOM, INK, 1.35);
                self.part(row, top + 72., BACKING);
            }
        }
        for (j, line) in row.labels.iter().enumerate() {
            let y = top + layout::lyric_baseline(self.mode) + j as f64 * 13.;
            for label in line {
                self.pdf
                    .text(label.x, y, &label.word.1, label.font, INK, Center);
                self.printed.push(label.word);
            }
        }
    }
}
