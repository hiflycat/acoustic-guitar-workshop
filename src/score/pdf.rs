//! Quartz PDF writer. Engraving coordinates are points from the top left;
//! only this module converts them to Core Graphics' bottom-left origin.

use anyhow::{Context, Result};
use objc2_core_foundation::{
    CFAttributedString, CFBoolean, CFDictionary, CFMutableData, CFRetained, CFString, CFType,
    CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGContext as CG, CGDataConsumer, CGPDFContextBeginPage, CGPDFContextClose, CGPDFContextCreate,
    CGPDFContextEndPage, kCGPDFContextAuthor, kCGPDFContextSubject, kCGPDFContextTitle,
};
use objc2_core_text::{
    CTFont, CTLine, CTLineTruncationType, kCTFontAttributeName,
    kCTForegroundColorFromContextAttributeName,
};
use std::path::Path;
use std::ptr::{null, null_mut};

pub(super) const W: f64 = 210. * 72. / 25.4;
pub(super) const H: f64 = 297. * 72. / 25.4;

pub(super) type Color = [u8; 3];
pub(super) const INK: Color = [0x17, 0x19, 0x1a];
pub(super) const WIRE: Color = [0x38, 0x3c, 0x3c];
pub(super) const NOTE: Color = [0x4c, 0x57, 0x57];
pub(super) const ACCENT: Color = [0x25, 0x59, 0x51];
pub(super) const WHITE: Color = [255; 3];

#[derive(Clone, Copy)]
pub(super) enum Font {
    Cn(f64),
    Strong(f64),
    Sans(f64),
    Bold(f64),
    Lyric(f64),
    Display(f64),
    Roman(f64),
}

pub(super) enum Align {
    Left,
    Center,
    Right,
    FitLeft(f64),
    FitCenter(f64),
}

impl Font {
    pub fn word(text: &str, size: f64) -> Self {
        if text.chars().any(|c| c as u32 > 255) {
            Self::Lyric(size)
        } else {
            Self::Sans(size)
        }
    }

    fn line(self, text: &str) -> CFRetained<CTLine> {
        let (name, size) = match self {
            Self::Cn(s) => ("STHeitiSC-Light", s),
            Self::Strong(s) => ("STHeitiSC-Medium", s),
            Self::Sans(s) => ("AvenirNext-Medium", s),
            Self::Bold(s) => ("AvenirNext-DemiBold", s),
            Self::Lyric(s) => ("STSongti-SC-Bold", s),
            Self::Display(s) => ("STSongti-SC-Black", s),
            Self::Roman(s) => ("TimesNewRomanPS-BoldMT", s),
        };
        // SAFETY: Null selects the default matrix/allocator. The dictionary
        // retains a CTFont and CFBoolean under their Core Text string keys.
        unsafe {
            let font = CTFont::with_name(&CFString::from_str(name), size, null());
            let attrs = CFDictionary::<CFString, CFType>::from_slices(
                &[
                    kCTFontAttributeName,
                    kCTForegroundColorFromContextAttributeName,
                ],
                &[font.as_ref(), CFBoolean::new(true).as_ref()],
            );
            let string = CFAttributedString::new(
                None,
                Some(&CFString::from_str(text)),
                Some(attrs.as_opaque()),
            )
            .expect("CFAttributedStringCreate");
            CTLine::with_attributed_string(&string)
        }
    }

    pub fn width(self, text: &str) -> f64 {
        width(&self.line(text))
    }
}

fn width(line: &CTLine) -> f64 {
    // SAFETY: All three optional vertical metric outputs can be null.
    unsafe { line.typographic_bounds(null_mut(), null_mut(), null_mut()) }
}

pub(super) enum Segment {
    Line(f64, f64),
    Curve(f64, f64, f64, f64, f64, f64),
}

pub(super) struct Canvas {
    ctx: CFRetained<CG>,
    data: CFRetained<CFMutableData>,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, H - y - h), CGSize::new(w, h))
}

impl Canvas {
    pub fn new(title: &str) -> Result<Self> {
        // Keep Quartz output in memory so ordinary Rust I/O reports failures
        // (including a full disk) and layout errors leave no partial score.
        let data = CFMutableData::new(None, 0).context("无法分配 PDF 缓冲区。")?;
        let consumer =
            CGDataConsumer::with_cf_data(Some(&data)).context("无法创建 PDF 输出流。")?;
        // SAFETY: The A4 media box is valid for this call. All three metadata
        // entries are pairs of CFStrings. Quartz retains the consumer.
        let ctx = unsafe {
            let info = CFDictionary::<CFString, CFString>::from_slices(
                &[
                    kCGPDFContextTitle,
                    kCGPDFContextAuthor,
                    kCGPDFContextSubject,
                ],
                &[
                    &CFString::from_str(title),
                    &CFString::from_str("木吉他工坊"),
                    &CFString::from_str("和弦、节奏与吉他六线谱"),
                ],
            );
            CGPDFContextCreate(Some(&consumer), &rect(0., 0., W, H), Some(info.as_opaque()))
        }
        .context("无法创建 PDF。")?;
        Ok(Self { ctx, data })
    }

    pub fn begin_page(&self) {
        // SAFETY: This is a PDF context and uses its default page dictionary.
        unsafe { CGPDFContextBeginPage(Some(&self.ctx), None) };
        self.rect(0., 0., W, H, WHITE);
    }

    pub fn end_page(&self) {
        CGPDFContextEndPage(Some(&self.ctx));
    }

    pub fn save(self, file: &Path) -> Result<()> {
        CGPDFContextClose(Some(&self.ctx));
        drop(self.ctx);
        std::fs::write(file, self.data.to_vec())
            .with_context(|| format!("无法写入吉他谱：{}", file.display()))
    }

    fn fill(&self, color: Color) {
        let [r, g, b] = color.map(|v| f64::from(v) / 255.);
        CG::set_rgb_fill_color(Some(&self.ctx), r, g, b, 1.);
    }

    fn stroke(&self, color: Color, weight: f64) {
        let [r, g, b] = color.map(|v| f64::from(v) / 255.);
        CG::set_rgb_stroke_color(Some(&self.ctx), r, g, b, 1.);
        CG::set_line_width(Some(&self.ctx), weight);
    }

    pub fn text(&self, x: f64, y: f64, text: &str, font: Font, color: Color, align: Align) {
        if text.is_empty() {
            return;
        }
        let mut line = font.line(text);
        if let Align::FitCenter(limit) | Align::FitLeft(limit) = align
            && width(&line) > limit
        {
            // SAFETY: The ellipsis is a live Core Text line with the same font.
            let token = font.line("…");
            line = unsafe { line.truncated_line(limit, CTLineTruncationType::End, Some(&token)) }
                .unwrap_or(token);
        }
        let x = match align {
            Align::Left | Align::FitLeft(_) => x,
            Align::Center | Align::FitCenter(_) => x - width(&line) / 2.,
            Align::Right => x - width(&line),
        };
        self.fill(color);
        CG::set_text_position(Some(&self.ctx), x, H - y);
        // SAFETY: The line and active PDF context remain alive during drawing.
        unsafe { line.draw(&self.ctx) };
    }

    pub fn line(&self, x: f64, y: f64, u: f64, v: f64, color: Color, weight: f64) {
        self.stroke(color, weight);
        let ctx = Some(&*self.ctx);
        CG::move_to_point(ctx, x, H - y);
        CG::add_line_to_point(ctx, u, H - v);
        CG::stroke_path(ctx);
    }

    pub fn rect(&self, x: f64, y: f64, w: f64, h: f64, color: Color) {
        self.fill(color);
        CG::fill_rect(Some(&self.ctx), rect(x, y, w, h));
    }

    pub fn dot(&self, x: f64, y: f64, r: f64, fill: bool) {
        let bounds = rect(x - r, y - r, 2. * r, 2. * r);
        if fill {
            self.fill(INK);
            CG::fill_ellipse_in_rect(Some(&self.ctx), bounds);
        } else {
            self.stroke(INK, 0.53);
            CG::stroke_ellipse_in_rect(Some(&self.ctx), bounds);
        }
    }

    pub fn path(&self, x: f64, y: f64, segments: &[Segment]) {
        self.fill(INK);
        let ctx = Some(&*self.ctx);
        CG::move_to_point(ctx, x, H - y);
        for s in segments {
            match *s {
                Segment::Line(u, v) => CG::add_line_to_point(ctx, u, H - v),
                Segment::Curve(a, b, c, d, u, v) => {
                    CG::add_curve_to_point(ctx, a, H - b, c, H - d, u, H - v)
                }
            }
        }
        CG::close_path(ctx);
        CG::fill_path(ctx);
    }

    pub fn quarter(&self, x: f64, y: f64) {
        let ctx = Some(&*self.ctx);
        self.fill(INK);
        CG::save_g_state(ctx);
        CG::translate_ctm(ctx, x, H - y);
        CG::rotate_ctm(ctx, 23_f64.to_radians());
        CG::fill_ellipse_in_rect(
            ctx,
            CGRect::new(CGPoint::new(-3.2, -2.05), CGSize::new(6.4, 4.1)),
        );
        CG::restore_g_state(ctx);
        self.line(x + 2.78, y - 0.9, x + 2.78, y - 10., INK, 0.85);
    }
}
