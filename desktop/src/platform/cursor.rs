//! The RoomKit pointer is a nonactivating, click-through window, not input.
//! ScreenCaptureKit excludes all windows of this process.
use super::{AIM_TIME, PointerPhase};
use crate::caption::StyledText;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::AnyObject,
};
use objc2_app_kit::*;
use objc2_foundation::{
    NSDictionary, NSMutableAttributedString, NSNumber, NSPoint, NSRange, NSRect, NSSize, NSString,
};
use std::{cell::RefCell, time::Instant};

pub fn reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn rounded_font(size: f64, weight: NSFontWeight) -> Retained<NSFont> {
    let base = NSFont::systemFontOfSize_weight(size, weight);
    let rounded = base
        .fontDescriptor()
        .fontDescriptorWithDesign(unsafe { NSFontDescriptorSystemDesignRounded });
    rounded
        .and_then(|d| NSFont::fontWithDescriptor_size(&d, size))
        .unwrap_or(base)
}

#[derive(Default)]
struct Paint {
    tip: NSPoint,
    shared: bool,
    label: &'static str,
    left: bool,
    above: bool,
    pulse: f64,
    caption: StyledText,
    area: NSRect,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Paint>]
    struct RoomKitPointerView;
    impl RoomKitPointerView {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            self.ivars().borrow().paint();
        }
    }
);

fn box_at(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

// Both points are in AppKit screen coordinates. Use a little hysteresis
// so a hand resting near a target doesn't toggle the artwork every frame.
fn share_pointer(tip: NSPoint, mouse: NSPoint, was_shared: bool) -> bool {
    let distance = (tip.x - mouse.x).hypot(tip.y - mouse.y);
    distance <= if was_shared { 14. } else { 10. }
}

fn glide(elapsed: f64, approaching: bool, reduced: bool) -> (f64, bool) {
    // Leave the end of the existing travel budget for AppKit to paint the
    // halo before the synchronous mouse move and click verification.
    let duration = AIM_TIME.as_secs_f64() - if approaching { 0.020 } else { 0. };
    let t = if reduced {
        1.
    } else {
        (elapsed / duration).min(1.)
    };
    (t * t * (3. - 2. * t), approaching && t >= 1.)
}

impl Paint {
    fn bubble(&self) {
        const PAD: f64 = 17.;
        const LINE: f64 = 23.;
        let area = self.area;
        let width = 430_f64.min(area.size.width - 2. * PAD);
        if width <= 0. {
            return;
        }
        let font = rounded_font(19., unsafe { NSFontWeightMedium });
        let ink = NSColor::colorWithSRGBRed_green_blue_alpha(0.09, 0.11, 0.18, 1.);
        let style = NSMutableParagraphStyle::new();
        style.setMinimumLineHeight(LINE);
        style.setMaximumLineHeight(LINE);
        let kern = NSNumber::new_f64(-0.15);
        let text = NSString::from_str(&self.caption.text);
        let options = NSStringDrawingOptions::UsesLineFragmentOrigin
            | NSStringDrawingOptions::UsesFontLeading;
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
        let mut byte = 0;
        let mut offset = 0;
        for (range, format) in &self.caption.spans {
            // NSRange counts UTF-16 code units. The parser's spans are
            // sorted byte ranges in the rendered (not source) string.
            offset += self.caption.text[byte..range.start].encode_utf16().count();
            let length = self.caption.text[range.clone()].encode_utf16().count();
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
                    let code = NSColor::colorWithSRGBRed_green_blue_alpha(0.23, 0.19, 0.68, 1.);
                    let tint = NSColor::colorWithSRGBRed_green_blue_alpha(0.93, 0.94, 1., 1.);
                    words.addAttribute_value_range(NSForegroundColorAttributeName, &code, span);
                    words.addAttribute_value_range(NSBackgroundColorAttributeName, &tint, span);
                    NSFont::monospacedSystemFontOfSize_weight(16., weight)
                } else if format.italic {
                    let base = NSFont::systemFontOfSize_weight(19., weight);
                    let descriptor = base.fontDescriptor();
                    let italic = descriptor.fontDescriptorWithSymbolicTraits(
                        descriptor.symbolicTraits() | NSFontDescriptorSymbolicTraits::TraitItalic,
                    );
                    NSFont::fontWithDescriptor_size(&italic, 19.).unwrap_or(base)
                } else {
                    rounded_font(19., weight)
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
        let size = words
            .boundingRectWithSize_options_context(NSSize::new(width, f64::MAX), options, None)
            .size;
        let height = size.height.ceil().max(LINE);
        // A short list should hug its longest line, not fill the display width.
        let w = (size.width.ceil() + 2.).min(width) + 2. * PAD;
        let h = height.min(4. * LINE) + 20.;
        let x = (self.tip.x - PAD).clamp(
            area.origin.x,
            (area.origin.x + area.size.width - w).max(area.origin.x),
        );
        let above = self.tip.y + if self.above { 48. } else { 18. };
        let y = if above + h <= area.origin.y + area.size.height {
            above.max(area.origin.y)
        } else {
            (self.tip.y - 51. - h).max(area.origin.y)
        };
        let radius = (h / 2.).min(22.);
        let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            box_at(x, y, w, h),
            radius,
            radius,
        );
        NSGraphicsContext::saveGraphicsState_class();
        let shadow = NSShadow::new();
        shadow.setShadowColor(Some(&NSColor::blackColor().colorWithAlphaComponent(0.22)));
        shadow.setShadowBlurRadius(7.);
        shadow.setShadowOffset(NSSize::new(0., -2.));
        shadow.set();
        NSColor::whiteColor().setFill();
        pill.fill();
        NSGraphicsContext::restoreGraphicsState_class();

        // AppKit's origin is at the bottom. Clip the top of a long message
        // so the newest four lines remain readable without a scroll control.
        NSGraphicsContext::saveGraphicsState_class();
        NSBezierPath::bezierPathWithRect(box_at(x + PAD, y + 10., w - 2. * PAD, h - 20.)).addClip();
        words.drawWithRect_options_context(box_at(x + PAD, y + 10., width, height), options, None);
        NSGraphicsContext::restoreGraphicsState_class();
    }

    fn paint(&self) {
        if !self.caption.text.is_empty() {
            self.bubble();
        }
        let (x, y) = (self.tip.x, self.tip.y);
        let cyan = |a| NSColor::colorWithSRGBRed_green_blue_alpha(0.07, 0.84, 0.92, a);
        let circle = |cx: f64, cy: f64, r: f64| {
            NSBezierPath::bezierPathWithOvalInRect(box_at(cx - r, cy - r, 2. * r, 2. * r))
        };
        let outline = NSColor::colorWithSRGBRed_green_blue_alpha(0.04, 0.08, 0.15, 0.54);
        // The native pointer is composited above other apps. Frame it instead
        // of stacking two arrows. Only the artwork moves off the hot spot.
        let (cx, cy, radius) = if self.shared {
            (x + 3., y - 5., 14.)
        } else {
            (x, y, 6.)
        };
        if self.shared {
            let halo = circle(cx, cy, radius);
            cyan(0.16).setFill();
            halo.fill();
            outline.setStroke();
            halo.setLineWidth(5.);
            halo.stroke();
            cyan(1.).setStroke();
            halo.setLineWidth(2.5);
            halo.stroke();
        }
        if self.pulse < 1. {
            let ring = circle(cx, cy, radius + self.pulse * (32. - radius));
            ring.setLineWidth(3.);
            cyan(1. - self.pulse).setStroke();
            ring.stroke();
        }
        if !self.shared {
            let arrow = NSBezierPath::bezierPath();
            arrow.moveToPoint(NSPoint::new(x, y));
            for (dx, dy) in [(7., -26.), (12., -15.), (24., -12.5)] {
                arrow.lineToPoint(NSPoint::new(x + dx, y + dy));
            }
            arrow.closePath();
            arrow.setLineJoinStyle(NSLineJoinStyle::Round);
            outline.setStroke();
            arrow.setLineWidth(6.);
            arrow.stroke();
            NSColor::whiteColor().setStroke();
            arrow.setLineWidth(3.5);
            arrow.stroke();
            cyan(1.).setFill();
            arrow.fill();
        }
        if self.label.is_empty() {
            return;
        }
        let text = NSString::from_str(&format!("RoomKit  ·  {}", self.label));
        let font = rounded_font(11.5, unsafe { NSFontWeightSemibold });
        let white = NSColor::whiteColor();
        // SAFETY: The two standard AppKit string keys take NSFont and NSColor.
        let attrs: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
            NSDictionary::from_slices(
                &[NSFontAttributeName, NSForegroundColorAttributeName],
                &[&*font as &AnyObject, &*white as &AnyObject],
            )
        };
        let size = unsafe { text.sizeWithAttributes(Some(&attrs)) };
        let w = size.width.ceil() + 26.;
        let bx = if self.left { x - w - 7. } else { x + 19. };
        let by = if self.above { y + 12. } else { y - 42. };
        let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            box_at(bx, by, w, 25.),
            12.,
            12.,
        );
        NSColor::colorWithSRGBRed_green_blue_alpha(0.055, 0.09, 0.17, 0.97).setFill();
        pill.fill();
        NSColor::colorWithSRGBRed_green_blue_alpha(0.42, 0.5, 0.8, 0.65).setStroke();
        pill.stroke();
        cyan(1.).setFill();
        circle(bx + 10., by + 12.5, 3.).fill();
        unsafe {
            text.drawAtPoint_withAttributes(
                NSPoint::new(bx + 17., by + (25. - size.height) * 0.5),
                Some(&attrs),
            )
        };
    }
}

pub struct Cursor {
    window: Retained<NSWindow>,
    view: Retained<RoomKitPointerView>,
    size: NSSize,
    position: NSPoint,
    start: NSPoint,
    end: NSPoint,
    since: Instant,
    label: &'static str,
    visible: bool,
    clicked: bool,
}

impl Cursor {
    pub fn new() -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let size = NSScreen::screens(mtm).firstObject()?.frame().size;
        let rect = box_at(0., 0., 420., 140.);
        // SAFETY: own the window via Retained. Closing does not release it.
        let window = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect,
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(true);
        window.setLevel(NSPopUpMenuWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let view = RoomKitPointerView::alloc(mtm).set_ivars(RefCell::default());
        // SAFETY: The subclass has no additional initializer requirements.
        let view: Retained<RoomKitPointerView> =
            unsafe { msg_send![super(view),initWithFrame:rect] };
        window.setContentView(Some(&view));
        let position = NSEvent::mouseLocation();
        Some(Self {
            window,
            view,
            size,
            position,
            start: position,
            end: position,
            since: Instant::now(),
            label: "",
            visible: false,
            clicked: false,
        })
    }
    pub fn mouse_point(&self) -> (u32, u32) {
        let mouse = NSEvent::mouseLocation();
        (mouse.x as u32, (self.size.height - mouse.y) as u32)
    }
    pub fn aim(&mut self, (x, y): (u32, u32), label: &'static str) {
        self.start = if self.visible {
            self.position
        } else {
            NSEvent::mouseLocation()
        };
        self.end = NSPoint::new(x as f64, self.size.height - y as f64);
        self.since = Instant::now();
        self.label = label;
        self.clicked = false;
    }
    pub fn pulse(&mut self, label: &'static str) {
        self.start = self.end;
        self.label = label;
        self.since = Instant::now();
        self.clicked = true;
    }
    fn hide(&mut self) {
        self.label = "";
        if self.visible {
            self.view.ivars().borrow_mut().caption = StyledText::default();
            self.window.orderOut(None);
            self.visible = false;
        }
    }

    // Reserve the full width from the first letter, so the bar doesn't
    // move again as the message grows. Return top-left screen coordinates.
    pub fn caption_bounds(&self) -> Option<(f32, f32, f32, f32)> {
        if !self.visible || self.view.ivars().borrow().caption.text.is_empty() {
            return None;
        }
        let frame = self.window.frame();
        Some((
            frame.origin.x as f32,
            (self.size.height - frame.origin.y - frame.size.height) as f32,
            frame.size.width as f32,
            frame.size.height as f32,
        ))
    }
    pub fn tick(&mut self, phase: PointerPhase, caption: &crate::caption::Caption) {
        if phase == PointerPhase::Idle && caption.visible().is_empty() {
            self.hide();
            return;
        }
        let mouse = NSEvent::mouseLocation();
        let was_shared = self.visible && self.view.ivars().borrow().shared;
        if !caption.visible().is_empty() {
            if !self.visible {
                self.position = mouse;
            }
            let shared = share_pointer(self.position, mouse, was_shared);
            let styled = caption.styled();
            if self.visible && shared == was_shared && {
                let paint = self.view.ivars().borrow();
                paint.caption == styled && paint.label == caption.label()
            } {
                return;
            }
            self.label = "";
            self.clicked = false;
            self.present(caption.label(), 1., styled, shared);
            return;
        }
        let elapsed = self.since.elapsed().as_secs_f64();
        let listening = phase == PointerPhase::Listening;
        if listening
            || self.label.is_empty()
            || self.label == crate::i18n::tr("Listening")
            || self.label == crate::i18n::tr("Working")
            || (self.clicked && elapsed > 0.55)
        {
            self.label = if listening {
                crate::i18n::tr("Listening")
            } else {
                crate::i18n::tr("Working")
            };
            self.start = mouse;
            self.end = self.start;
            self.clicked = false;
        }
        let reduced = reduce_motion();
        let (t, arriving) = glide(elapsed, phase == PointerPhase::Approaching, reduced);
        self.position = NSPoint::new(
            self.start.x + (self.end.x - self.start.x) * t,
            self.start.y + (self.end.y - self.start.y) * t,
        );
        // During review the approval prompt is the pointer's only label.
        self.present(
            if phase == PointerPhase::Reviewing {
                ""
            } else {
                self.label
            },
            if self.clicked && !reduced {
                elapsed / 0.38
            } else {
                1.
            },
            StyledText::default(),
            arriving || share_pointer(self.position, mouse, was_shared),
        );
    }

    fn present(&mut self, label: &'static str, pulse: f64, caption: StyledText, shared: bool) {
        let (mut x, mut y) = (self.position.x, self.position.y);
        let mut area = NSRect::default();
        let frame = if caption.text.is_empty() {
            box_at(x - 210., y - 70., 420., 140.)
        } else {
            // Anchor the text to the last pointer position, even after the
            // job is released and the user moves their own mouse.
            let screen = NSScreen::screens(self.view.mtm()).firstObject();
            let visible = screen.map_or(NSRect::new(NSPoint::default(), self.size), |s| {
                s.visibleFrame()
            });
            x = x.clamp(0., self.size.width);
            y = y.clamp(0., self.size.height);
            // Keep enough space for the badge even when it flips to the left.
            let ox = (x - 40.).clamp(0., (self.size.width - 520.).max(0.));
            let oy = y - 200.;
            area = box_at(
                visible.origin.x + 12. - ox,
                visible.origin.y + 12. - oy,
                visible.size.width - 24.,
                visible.size.height - 24.,
            );
            box_at(ox, oy, 520., 400.)
        };
        self.view.ivars().replace(Paint {
            tip: NSPoint::new(x - frame.origin.x, y - frame.origin.y),
            shared,
            label,
            left: x > self.size.width - 202.,
            above: y < 49.,
            pulse,
            caption,
            area,
        });
        self.window.setFrame_display(frame, false);
        self.view.setNeedsDisplay(true);
        if !self.visible {
            self.window.orderFrontRegardless();
            self.visible = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_upcoming_move_prepares_the_halo_before_dispatch() {
        assert!(!glide(0.04, true, false).1);
        assert_eq!(glide(0.10, true, false), (1., true));
        assert!(!glide(0.09, true, false).1);
        assert_eq!(glide(1., false, false), (1., false));
        assert_eq!(glide(0., true, true), (1., true));
        assert_eq!(glide(0., false, true), (1., false));
    }

    #[test]
    fn native_pointer_can_leave_and_rejoin_a_stationary_caption() {
        let tip = NSPoint::new(756., 491.);
        let near = NSPoint::new(756.5, 490.5);
        let edge = NSPoint::new(756., 503.);
        let away = NSPoint::new(602., 540.);
        assert!(share_pointer(tip, tip, false));
        assert!(share_pointer(tip, edge, true));
        assert!(!share_pointer(tip, away, true));
        assert!(!share_pointer(tip, edge, false));
        assert!(share_pointer(tip, near, false));
    }
}
