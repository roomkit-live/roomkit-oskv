//! Shape styled UTF-8 captions with native fonts and UTF-16 ranges.
use super::*;
use crate::caption::StyledText;
use objc2_foundation::{NSMutableAttributedString, NSNumber, NSRange};

pub(super) fn rounded_font(size: f64, weight: NSFontWeight) -> Retained<NSFont> {
    let base = NSFont::systemFontOfSize_weight(size, weight);
    let rounded = base
        .fontDescriptor()
        .fontDescriptorWithDesign(unsafe { NSFontDescriptorSystemDesignRounded });
    rounded
        .and_then(|d| NSFont::fontWithDescriptor_size(&d, size))
        .unwrap_or(base)
}

pub(super) fn attributed(caption: &StyledText) -> Retained<NSMutableAttributedString> {
    let font = rounded_font(FONT as f64, unsafe { NSFontWeightMedium });
    let ink = color(INK);
    let style = NSMutableParagraphStyle::new();
    style.setMinimumLineHeight(LINE as f64);
    style.setMaximumLineHeight(LINE as f64);
    let kern = NSNumber::new_f64(KERN as f64);
    let text = NSString::from_str(&caption.text);
    // SAFETY: Each AppKit text key has its documented value type and the
    // attributes are retained through both measurement and drawing.
    let attrs: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
        NSDictionary::from_slices(
            &[
                NSFontAttributeName,
                NSForegroundColorAttributeName,
                NSParagraphStyleAttributeName,
                NSKernAttributeName,
            ],
            &[
                &*font as &AnyObject,
                &*ink as &AnyObject,
                &*style as &AnyObject,
                &*kern as &AnyObject,
            ],
        )
    };
    let words = unsafe {
        NSMutableAttributedString::initWithString_attributes(
            NSMutableAttributedString::alloc(),
            &text,
            Some(&attrs),
        )
    };
    apply_spans(&words, caption);
    words
}

fn apply_spans(words: &NSMutableAttributedString, caption: &StyledText) {
    let mut byte = 0;
    let mut offset = 0;
    for (range, format) in &caption.spans {
        // NSRange counts UTF-16 code units. The parser's spans are
        // sorted byte ranges in the rendered (not source) string.
        offset += caption.text[byte..range.start].encode_utf16().count();
        let length = caption.text[range.clone()].encode_utf16().count();
        let span = NSRange::new(offset, length);
        offset += length;
        byte = range.end;
        // SAFETY: Each span is in bounds and the attribute values match
        // their AppKit keys. No HTML, links or attachments are imported.
        unsafe {
            let weight = if format.bold {
                NSFontWeightBold
            } else {
                NSFontWeightMedium
            };
            let styled = if format.code {
                let code = color(CODE);
                let tint = color(TINT);
                words.addAttribute_value_range(NSForegroundColorAttributeName, &code, span);
                words.addAttribute_value_range(NSBackgroundColorAttributeName, &tint, span);
                NSFont::monospacedSystemFontOfSize_weight(CODE_FONT as f64, weight)
            } else if format.italic {
                let base = NSFont::systemFontOfSize_weight(FONT as f64, weight);
                let descriptor = base.fontDescriptor();
                let italic = descriptor.fontDescriptorWithSymbolicTraits(
                    descriptor.symbolicTraits() | NSFontDescriptorSymbolicTraits::TraitItalic,
                );
                NSFont::fontWithDescriptor_size(&italic, FONT as f64).unwrap_or(base)
            } else {
                rounded_font(FONT as f64, weight)
            };
            words.addAttribute_value_range(NSFontAttributeName, &styled, span);
            if format.strike {
                words.addAttribute_value_range(
                    NSStrikethroughStyleAttributeName,
                    &NSNumber::new_i32(1),
                    span,
                );
            }
        }
    }
}
