//! Shape styled captions with DirectWrite and the fonts of Windows.
use super::super::scene::*;
use crate::caption::StyledText;
use eframe::egui::{Pos2, Rect, Vec2, vec2};
use windows::{
    Win32::Graphics::{Direct2D::ID2D1SolidColorBrush, DirectWrite::*},
    core::{HSTRING, PCWSTR, Result, w},
};

const TEXT: PCWSTR = w!("Segoe UI");
const MONOSPACE: PCWSTR = w!("Consolas");

pub(super) struct Fonts(IDWriteFactory);

impl Fonts {
    pub fn new() -> Result<Self> {
        // SAFETY: no pointer arguments.
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.map(Self)
    }

    fn layout(
        &self,
        text: &str,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        width: Option<f32>,
    ) -> Result<IDWriteTextLayout> {
        let words: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the strings outlive the calls that copy them.
        unsafe {
            let format = self.0.CreateTextFormat(
                TEXT,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &HSTRING::from(crate::i18n::language()),
            )?;
            if width.is_none() {
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }
            let width = width.unwrap_or(f32::MAX);
            self.0.CreateTextLayout(&words, &format, width, f32::MAX)
        }
    }

    pub fn label(&self, text: &str) -> Result<Text> {
        Ok(Text {
            layout: self.layout(text, BADGE_FONT, DWRITE_FONT_WEIGHT_SEMI_BOLD, None)?,
            code: Vec::new(),
        })
    }

    pub fn caption(&self, caption: &StyledText, width: f32) -> Result<Text> {
        let layout = self.layout(&caption.text, FONT, DWRITE_FONT_WEIGHT_NORMAL, Some(width))?;
        let mut code = Vec::new();
        // SAFETY: every range lies inside the text of the layout.
        unsafe {
            layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, LINE, LINE * 0.8)?;
            for (range, (_, style)) in ranges(caption).into_iter().zip(&caption.spans) {
                if style.bold {
                    layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range)?;
                }
                if style.italic {
                    layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range)?;
                }
                if style.strike {
                    layout.SetStrikethrough(true, range)?;
                }
                if style.code {
                    layout.SetFontFamilyName(MONOSPACE, range)?;
                    layout.SetFontSize(CODE_FONT, range)?;
                    code.push(range);
                }
            }
        }
        Ok(Text { layout, code })
    }
}

/// A shaped text and its ranges of code.
pub(super) struct Text {
    pub layout: IDWriteTextLayout,
    code: Vec<DWRITE_TEXT_RANGE>,
}

impl Text {
    pub fn size(&self) -> Result<Vec2> {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the pointer refers to a local during the call.
        unsafe { self.layout.GetMetrics(&raw mut metrics) }?;
        Ok(vec2(
            metrics.widthIncludingTrailingWhitespace,
            metrics.height,
        ))
    }

    pub fn color_code(&self, brush: &ID2D1SolidColorBrush) -> Result<()> {
        self.code.iter().try_for_each(|&range| {
            // SAFETY: the layout keeps its own reference to the brush.
            unsafe { self.layout.SetDrawingEffect(brush, range) }
        })
    }

    /// The background of the code, one rectangle per line, for a text drawn at
    /// `origin`.
    pub fn code(&self, origin: Pos2) -> Result<Vec<Rect>> {
        let mut found = Vec::new();
        for range in &self.code {
            let (start, length) = (range.startPosition, range.length);
            let mut count = 0;
            // SAFETY: the first call only counts. The second writes at most
            // `count` elements into a buffer of that size.
            let lines = unsafe {
                let _ = self
                    .layout
                    .HitTestTextRange(start, length, 0., 0., None, &raw mut count);
                let mut lines = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
                self.layout.HitTestTextRange(
                    start,
                    length,
                    0.,
                    0.,
                    Some(&mut lines),
                    &raw mut count,
                )?;
                lines
            };
            found.extend(lines.iter().map(|line| {
                let corner = origin + vec2(line.left, line.top);
                Rect::from_min_size(corner, vec2(line.width, line.height))
            }));
        }
        Ok(found)
    }
}

// DirectWrite counts UTF-16 code units. The spans are sorted byte ranges.
fn ranges(caption: &StyledText) -> Vec<DWRITE_TEXT_RANGE> {
    let units = |text: &str| text.encode_utf16().count() as u32;
    let (mut byte, mut offset) = (0, 0);
    caption
        .spans
        .iter()
        .map(|(range, _)| {
            offset += units(&caption.text[byte..range.start]);
            let length = units(&caption.text[range.clone()]);
            let found = DWRITE_TEXT_RANGE {
                startPosition: offset,
                length,
            };
            offset += length;
            byte = range.end;
            found
        })
        .collect()
}
