//! Keep the reply in the bar's own window so it cannot steal keyboard focus.
use super::*;
use std::sync::Arc;

const GAP: f32 = 8.;
const INSET: f32 = 16.;
const HEADER: f32 = 34.;
const MAX_BODY: f32 = 210.;

pub(super) struct Bubble {
    text: Arc<Galley>,
    error: bool,
    title: &'static str,
}

impl App {
    pub(super) fn has_inline_reply(&self) -> bool {
        cfg!(target_os = "linux") && self.page == Page::Bar && !self.caption.visible().is_empty()
    }
}

impl Bubble {
    pub(super) fn for_bar(ctx: &Context, app: &App) -> Option<Self> {
        if !app.has_inline_reply() {
            return None;
        }
        let job = layout_text(app.caption.styled());
        Some(Self {
            text: ctx.fonts_mut(|fonts| fonts.layout_job(job)),
            error: app.caption.is_error(),
            title: app.caption.label(),
        })
    }

    pub(super) fn height(&self) -> f32 {
        GAP + HEADER + self.text.size().y.ceil().min(MAX_BODY) + INSET
    }

    pub(super) fn show(self, ui: &mut Ui, bar: Rect, caption: &mut Caption) {
        let bounds = Rect::from_min_size(
            bar.left_bottom() + vec2(0., GAP),
            vec2(bar.width(), self.height() - GAP),
        );
        let accent = if self.error { ROSE } else { LIGHT };
        surface(ui, bounds, 16, EDGE.lerp_to_gamma(accent, 0.35));
        label(
            ui,
            bounds.min + vec2(INSET, 18.),
            self.title,
            strong(12.),
            accent,
        );
        let close = Rect::from_center_size(bounds.right_top() + vec2(-19., 18.), Vec2::splat(24.));
        if icon_btn(ui, close, tr("Dismiss reply"), Icon::Close, CLEAR, MUTED) {
            caption.clear();
            ui.ctx().request_repaint();
        }
        let content = Rect::from_min_max(
            bounds.min + vec2(INSET, HEADER),
            bounds.max - Vec2::splat(INSET),
        );
        let mut body = ui.new_child(UiBuilder::new().max_rect(content));
        body.set_clip_rect(content);
        ScrollArea::vertical()
            .id_salt("reply")
            .max_height(MAX_BODY)
            .show(&mut body, |ui| {
                ui.add(Label::new(self.text).selectable(true));
            });
    }
}

fn layout_text(styled: crate::caption::StyledText) -> text::LayoutJob {
    let mut job = text::LayoutJob::default();
    job.wrap.max_width = size(Page::Bar).x - 2. * (PAD + INSET) - 10.;
    let normal = TextFormat::simple(body(14.), INK);
    let mut last = 0;
    for (range, style) in styled.spans {
        if last < range.start {
            job.append(&styled.text[last..range.start], 0., normal.clone());
        }
        last = range.end;
        let mut format = normal.clone();
        if style.code {
            format.font_id = FontId::monospace(13.);
            format.color = CYAN;
        } else if style.bold {
            format.font_id = strong(14.);
        }
        format.italics = style.italic;
        if style.strike {
            format.strikethrough = Stroke::new(1_f32, MUTED);
        }
        job.append(&styled.text[range], 0., format);
    }
    if last < styled.text.len() {
        job.append(&styled.text[last..], 0., normal);
    }
    job
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn reply_grows_below_the_bar_and_leaves_the_input_available() {
        let ctx = Context::default();
        setup(&ctx);
        let mut app = App::initialize(None, Page::Bar, None, None);
        let now = Instant::now();
        app.caption.append("The **capital**");
        app.caption.advance(now, true);
        let frame = ctx.run(RawInput::default(), |ctx| {
            let bubble = Bubble::for_bar(ctx, &app).unwrap();
            let extra = bubble.height();
            app.layout(ctx, extra);
            assert_eq!(app.previous_size, size(Page::Bar) + vec2(0., extra));
            CentralPanel::default().show(ctx, |ui| {
                let bar = Rect::from_min_size(Pos2::ZERO, size(Page::Bar)).shrink(PAD);
                bubble.show(ui, bar, &mut app.caption);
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
            let bubble = Bubble::for_bar(ctx, &app).unwrap();
            assert!(bubble.error);
            assert_eq!(bubble.height(), GAP + HEADER + MAX_BODY + INSET);
            app.caption.advance(now + Duration::from_secs(20), true);
            assert!(Bubble::for_bar(ctx, &app).is_none());
        });
    }
}
