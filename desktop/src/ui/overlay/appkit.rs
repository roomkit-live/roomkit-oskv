//! Preserve AppKit text shaping, Spaces behavior and popup ordering. Only
//! this adapter converts top-left logical points to bottom-left coordinates.
mod text;
use super::{Host, scene::*};
use eframe::egui::{Color32, Context, Pos2, Rect, Stroke, pos2, vec2};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained, runtime::AnyObject,
};
use objc2_app_kit::*;
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use std::cell::RefCell;

fn color(value: Color32) -> Retained<NSColor> {
    let [r, g, b, a] = value.to_srgba_unmultiplied().map(|v| v as f64 / 255.);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

struct AppKit {
    height: f64,
}

impl AppKit {
    fn point(&self, point: Pos2) -> NSPoint {
        NSPoint::new(point.x as f64, self.height - point.y as f64)
    }
    fn rect(&self, rect: Rect) -> NSRect {
        NSRect::new(
            self.point(rect.left_bottom()),
            NSSize::new(rect.width() as f64, rect.height() as f64),
        )
    }

    fn bounds(&self, frame: NSRect) -> Rect {
        Rect::from_min_size(
            pos2(
                frame.origin.x as f32,
                (self.height - frame.origin.y - frame.size.height) as f32,
            ),
            vec2(frame.size.width as f32, frame.size.height as f32),
        )
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = RefCell<Option<Scene>>]
    struct RoomKitPointerView;
    impl RoomKitPointerView {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            if let Some(scene) = self.ivars().borrow().as_ref() {
                scene.paint(&AppKit { height: scene.frame.height() as f64 });
            }
        }
    }
);

fn stroke(path: &NSBezierPath, stroke: Stroke) {
    color(stroke.color).setStroke();
    path.setLineWidth(stroke.width as f64);
    path.stroke();
}

impl Canvas for AppKit {
    fn caption(&self, scene: &Scene) {
        let width = scene.wrap_width() as f64;
        let words = text::attributed(&scene.caption);
        let options = NSStringDrawingOptions::UsesLineFragmentOrigin
            | NSStringDrawingOptions::UsesFontLeading;
        let size = words
            .boundingRectWithSize_options_context(NSSize::new(width, f64::MAX), options, None)
            .size;
        let bubble = scene.bubble(vec2(size.width as f32, size.height as f32));
        let radius = bubble.radius() as f64;
        let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            self.rect(bubble.bounds),
            radius,
            radius,
        );
        NSGraphicsContext::saveGraphicsState_class();
        let shadow = NSShadow::new();
        shadow.setShadowColor(Some(&color(SHADOW.color)));
        shadow.setShadowBlurRadius(SHADOW.blur as f64);
        shadow.setShadowOffset(NSSize::new(
            SHADOW.offset[0] as f64,
            -f64::from(SHADOW.offset[1]),
        ));
        shadow.set();
        NSColor::whiteColor().setFill();
        pill.fill();
        NSGraphicsContext::restoreGraphicsState_class();

        NSGraphicsContext::saveGraphicsState_class();
        NSBezierPath::bezierPathWithRect(self.rect(bubble.clip)).addClip();
        words.drawWithRect_options_context(self.rect(bubble.text), options, None);
        NSGraphicsContext::restoreGraphicsState_class();
    }

    fn circle(&self, center: Pos2, radius: f32, fill: Color32, line: Stroke) {
        let bounds = Rect::from_center_size(center, vec2(radius * 2., radius * 2.));
        let circle = NSBezierPath::bezierPathWithOvalInRect(self.rect(bounds));
        color(fill).setFill();
        circle.fill();
        if line.width > 0. {
            stroke(&circle, line);
        }
    }

    fn arrow(&self, points: [Pos2; 4], fill: Color32, outline: Stroke, edge: Stroke) {
        let arrow = NSBezierPath::bezierPath();
        arrow.moveToPoint(self.point(points[0]));
        for &point in &points[1..] {
            arrow.lineToPoint(self.point(point));
        }
        arrow.closePath();
        arrow.setLineJoinStyle(NSLineJoinStyle::Round);
        stroke(&arrow, outline);
        stroke(&arrow, edge);
        color(fill).setFill();
        arrow.fill();
    }

    fn badge(&self, scene: &Scene, label: &str) {
        let text = NSString::from_str(label);
        let font = text::rounded_font(BADGE_FONT as f64, unsafe { NSFontWeightSemibold });
        let white = NSColor::whiteColor();
        // SAFETY: The two standard AppKit string keys take NSFont and NSColor.
        let attrs: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
            NSDictionary::from_slices(
                &[NSFontAttributeName, NSForegroundColorAttributeName],
                &[&*font as &AnyObject, &*white as &AnyObject],
            )
        };
        let size = unsafe { text.sizeWithAttributes(Some(&attrs)) };
        let badge = scene.badge(vec2(size.width as f32, size.height as f32));
        let radius = Badge::RADIUS as f64;
        let pill = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            self.rect(badge.bounds),
            radius,
            radius,
        );
        color(Badge::fill()).setFill();
        pill.fill();
        stroke(&pill, Badge::stroke());
        self.circle(badge.dot, Badge::DOT_RADIUS, CYAN, Stroke::NONE);
        unsafe {
            text.drawAtPoint_withAttributes(self.point(badge.text.left_bottom()), Some(&attrs))
        };
    }
}

struct Surface {
    window: Retained<NSWindow>,
    view: Retained<RoomKitPointerView>,
}

impl Surface {
    fn new(mtm: MainThreadMarker, level: NSWindowLevel) -> Self {
        let rect = NSRect::new(NSPoint::default(), NSSize::new(420., 140.));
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
        window.setLevel(level);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::IgnoresCycle,
        );
        let view = RoomKitPointerView::alloc(mtm).set_ivars(RefCell::default());
        // SAFETY: The subclass has no additional initializer requirements.
        let view: Retained<RoomKitPointerView> =
            unsafe { msg_send![super(view),initWithFrame:rect] };
        window.setContentView(Some(&view));
        Self { window, view }
    }

    fn hide(&mut self) {
        if self.view.ivars().take().is_some() {
            self.window.orderOut(None);
        }
    }

    fn show(&mut self, screen: &AppKit, scene: Option<Scene>) {
        let Some(scene) = scene else {
            self.hide();
            return;
        };
        if self.view.ivars().borrow().as_ref() == Some(&scene) {
            return;
        }
        let frame = screen.rect(scene.frame);
        let opening = self.view.ivars().replace(Some(scene)).is_none();
        self.window.setFrame_display(frame, false);
        self.view.setNeedsDisplay(true);
        if opening {
            self.window.orderFrontRegardless();
        }
    }
}

pub(super) struct Window {
    pointer: Surface,
    reply: Surface,
    screen: AppKit,
}

impl Window {
    pub fn new() -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let height = NSScreen::screens(mtm).firstObject()?.frame().size.height;
        Some(Self {
            pointer: Surface::new(mtm, NSPopUpMenuWindowLevel + 1),
            reply: Surface::new(mtm, NSPopUpMenuWindowLevel),
            screen: AppKit { height },
        })
    }
}

impl Host for Window {
    fn mouse(&self) -> Option<Pos2> {
        let mouse = NSEvent::mouseLocation();
        Some(pos2(mouse.x as f32, (self.screen.height - mouse.y) as f32))
    }

    fn area(&self, tip: Pos2) -> Option<Rect> {
        let screens = NSScreen::screens(self.pointer.view.mtm());
        let screen = screens
            .iter()
            .find(|s| self.screen.bounds(s.frame()).contains(tip))
            .or_else(|| screens.firstObject())?;
        Some(self.screen.bounds(screen.visibleFrame()))
    }

    fn hide(&mut self) {
        self.pointer.hide();
        self.reply.hide();
    }

    fn present(&mut self, _: &Context, pointer: Option<Scene>, reply: Option<Scene>) -> bool {
        self.reply.show(&self.screen, reply);
        self.pointer.show(&self.screen, pointer);
        true
    }
}
