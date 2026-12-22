//! egui rendering for the floating X11 window and the in-bar fallback.
#[cfg(any(target_os = "linux", target_os = "windows"))]
use super::Scene;
use super::scene::*;
use crate::{
    caption::{Caption, StyledText},
    ui::{
        PAD, Page, size,
        theme::{body, strong},
    },
};
use eframe::egui::*;
use std::sync::Arc;

fn layout(ctx: &Context, styled: &StyledText, width: f32) -> Arc<Galley> {
    let mut job = text::LayoutJob::default();
    job.wrap.max_width = width;
    let normal = TextFormat {
        line_height: Some(LINE),
        extra_letter_spacing: KERN,
        ..TextFormat::simple(body(FONT), INK)
    };
    let mut last = 0;
    for (range, style) in &styled.spans {
        if last < range.start {
            job.append(&styled.text[last..range.start], 0., normal.clone());
        }
        last = range.end;
        let mut format = normal.clone();
        if style.code {
            format.font_id = FontId::monospace(CODE_FONT);
            format.color = CODE;
            format.background = TINT;
        } else if style.bold {
            format.font_id = strong(FONT);
        }
        format.italics = style.italic;
        if style.strike {
            format.strikethrough = Stroke::new(1_f32, format.color);
        }
        job.append(&styled.text[range.clone()], 0., format);
    }
    if last < styled.text.len() {
        job.append(&styled.text[last..], 0., normal);
    }
    ctx.fonts_mut(|fonts| fonts.layout_job(job))
}

fn draw(painter: &Painter, bubble: Bubble, text: Arc<Galley>) {
    let radius = bubble.radius().round() as u8;
    painter.add(SHADOW.as_shape(bubble.bounds, radius));
    painter.rect_filled(bubble.bounds, radius, Color32::WHITE);
    painter
        .with_clip_rect(bubble.clip)
        .galley(bubble.text.min, text, INK);
}

fn badge(painter: &Painter, badge: Badge, text: Arc<Galley>) {
    painter.rect(
        badge.bounds,
        Badge::RADIUS,
        Badge::fill(),
        Badge::stroke(),
        StrokeKind::Middle,
    );
    painter.circle_filled(badge.dot, Badge::DOT_RADIUS, CYAN);
    painter.galley(badge.text.min, text, Color32::WHITE);
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
impl Canvas for Painter {
    fn caption(&self, scene: &Scene) {
        let text = layout(self.ctx(), &scene.caption, scene.wrap_width());
        draw(self, scene.bubble(text.size()), text);
    }

    fn circle(&self, center: Pos2, radius: f32, fill: Color32, stroke: Stroke) {
        self.circle(center, radius, fill, stroke);
    }

    fn arrow(&self, points: [Pos2; 4], fill: Color32, outline: Stroke, edge: Stroke) {
        for stroke in [outline, edge] {
            self.add(Shape::closed_line(points.to_vec(), stroke));
        }
        // The pointer is concave. Split at the notch before tessellating.
        let mut mesh = Mesh::default();
        for point in points {
            mesh.colored_vertex(point, fill);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        self.add(mesh);
    }

    fn badge(&self, scene: &Scene, label: &str) {
        let text = self.layout_no_wrap(label.into(), strong(BADGE_FONT), Color32::WHITE);
        badge(self, scene.badge(text.size()), text);
    }
}

const GAP: f32 = 10.;

pub(in crate::ui) struct Inline {
    text: Arc<Galley>,
    width: f32,
    label: &'static str,
}

impl Inline {
    pub(super) fn new(ctx: &Context, caption: &Caption) -> Self {
        let width = Bubble::wrap_width(size(Page::Bar).x - 2. * PAD);
        Self {
            text: layout(ctx, &caption.styled(), width),
            width,
            label: caption.label(),
        }
    }

    pub(in crate::ui) fn height(&self) -> f32 {
        GAP + Bubble::size(self.text.size(), self.width).y + GAP + Badge::HEIGHT
    }

    pub(in crate::ui) fn show(self, ui: &Ui, bar: Rect) {
        let size = Bubble::size(self.text.size(), self.width);
        let origin = bar.center_bottom() + vec2(-size.x * 0.5, GAP);
        let bubble = Bubble::new(origin, self.text.size(), self.width);
        let painter = ui.painter();
        let text =
            painter.layout_no_wrap(Badge::label(self.label), strong(BADGE_FONT), Color32::WHITE);
        let bounds = Rect::from_center_size(
            bubble.bounds.center_bottom() + vec2(0., GAP + Badge::HEIGHT * 0.5),
            Badge::size(text.size().x),
        );
        draw(painter, bubble, self.text);
        badge(painter, Badge::new(bounds, text.size()), text);
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::*;

    #[test]
    fn long_replies_show_the_newest_four_lines_automatically() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.caption
            .finish("One  \nTwo  \nThree  \nFour  \nFive  \nSix".into(), false);
        app.caption.advance(Instant::now(), true);
        let frame = ctx.run(RawInput::default(), |ctx| {
            let bubble = app.update_overlay(ctx, true).unwrap();
            CentralPanel::default().show(ctx, |ui| {
                let bar = Rect::from_min_size(Pos2::ZERO, size(Page::Bar)).shrink(PAD);
                bubble.show(ui, bar);
            });
        });
        assert!(frame.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t)
            if t.galley.text().ends_with("Six") && (t.pos.y + t.galley.size().y - s.clip_rect.bottom()).abs() < 1.
                && (s.clip_rect.height() - 4. * 23.).abs() < 1.)));
    }

    #[test]
    fn reply_grows_below_the_bar_and_leaves_the_input_available() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Bar, None, None);
        let now = Instant::now();
        app.caption.append("The **capital**");
        app.caption.advance(now, true);
        let frame = ctx.run(RawInput::default(), |ctx| {
            let bubble = app.update_overlay(ctx, true).unwrap();
            let extra = bubble.height();
            app.layout(ctx, extra);
            assert_eq!(app.previous_size, size(Page::Bar) + vec2(0., extra));
            CentralPanel::default().show(ctx, |ui| {
                let bar = Rect::from_min_size(Pos2::ZERO, size(Page::Bar)).shrink(PAD);
                bubble.show(ui, bar);
            });
        });
        assert!(
            frame
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Text(t)
            if t.galley.text() == "The capital" && t.pos.y > size(Page::Bar).y))
        );
        app.caption.finish("An error. ".repeat(150), true);
        app.caption.advance(now, true);
        let _ = ctx.run(RawInput::default(), |ctx| {
            let bubble = app.update_overlay(ctx, true).unwrap();
            assert_eq!(bubble.label, tr("Interrupted"));
            assert_eq!(bubble.height(), 10. + 4. * 23. + 20. + 10. + 25.);
            app.caption.advance(now + Duration::from_secs(20), true);
            assert!(app.update_overlay(ctx, true).is_none());
        });
    }
}
