use super::*;

pub(super) const SURFACE: Color32 = Color32::from_rgb(32, 31, 40);
pub(super) const SIDEBAR: Color32 = Color32::from_rgb(26, 25, 34);
pub(super) const SOFT: Color32 = Color32::from_rgb(40, 38, 48);
pub(super) const BORDER: Color32 = Color32::from_rgb(54, 51, 63);
pub(super) const OUTLINE: Color32 = Color32::from_rgb(103, 97, 115);
pub(super) const TEXT: Color32 = Color32::from_rgb(240, 238, 246);
pub(super) const SECONDARY: Color32 = Color32::from_rgb(176, 170, 189);
pub(super) const ACCENT: Color32 = Color32::from_rgb(183, 166, 240);
pub(super) const SELECTED: Color32 = Color32::from_rgb(52, 43, 75);
pub(super) const SUCCESS: Color32 = Color32::from_rgb(154, 218, 177);
pub(super) const WARNING: Color32 = Color32::from_rgb(231, 201, 128);
pub(super) const ERROR: Color32 = Color32::from_rgb(255, 164, 173);

pub(in crate::ui) enum Kind {
    Normal,
    Primary,
    Danger,
}
pub(in crate::ui) fn button(ui: &mut Ui, r: Rect, name: &str, kind: Kind) -> bool {
    let response = hit(ui, r, name, name);
    let hover = response.hovered();
    let (fill, edge, fg) = match kind {
        Kind::Normal => (
            if hover { SOFT } else { CLEAR },
            if hover { SECONDARY } else { OUTLINE },
            TEXT,
        ),
        Kind::Primary => (
            if hover {
                Color32::from_rgb(201, 188, 253)
            } else {
                ACCENT
            },
            CLEAR,
            SIDEBAR,
        ),
        Kind::Danger => (if hover { SOFT } else { CLEAR }, ERROR, ERROR),
    };
    card(ui, r, 7, fill, edge);
    center(ui, r.center(), name, strong(13.), fg);
    response.clicked()
}
pub(super) fn icon_action(ui: &mut Ui, r: Rect, name: &str, glyph: Icon) -> bool {
    let res = hit(ui, r, name, name);
    icon(
        ui,
        r.center(),
        glyph,
        if res.hovered() { TEXT } else { SECONDARY },
        16.,
    );
    res.clicked()
}
pub(super) fn tracked(ui: &Ui, anchor: Pos2, text: &str, size: f32, spacing: f32, color: Color32) {
    let mut job = text::LayoutJob::default();
    job.append(
        text,
        0.,
        TextFormat {
            extra_letter_spacing: spacing,
            font_id: strong(size),
            color,
            ..Default::default()
        },
    );
    let galley = ui.painter().layout_job(job);
    ui.painter()
        .galley(anchor - vec2(0., galley.size().y / 2.), galley, color);
}
pub(super) fn focus_ring(ui: &Ui, field: Rect) {
    ui.painter()
        .rect_stroke(field, 7, Stroke::new(1.5_f32, ACCENT), StrokeKind::Inside);
}
pub(super) fn block(ui: &mut Ui, h: f32) -> Rect {
    ui.allocate_space(vec2(ui.available_width(), h)).1
}
pub(super) fn heading(ui: &mut Ui, name: &str, subtitle: &str) {
    let r = block(ui, 71.);
    label(ui, r.left_top() + vec2(0., 17.), name, strong(28.), TEXT);
    label(
        ui,
        r.left_top() + vec2(0., 48.),
        subtitle,
        body(13.),
        SECONDARY,
    );
}
pub(super) fn paragraph(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(Label::new(RichText::new(text).font(body(13.)).color(color)).wrap());
}
pub(super) fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.);
    let r = block(ui, 36.);
    label(ui, r.left_top() + vec2(0., 15.), title, strong(14.), TEXT);
}
pub(super) fn rows<const N: usize>(ui: &mut Ui, items: [(&str, &str); N]) -> [Rect; N] {
    let rect = block(ui, 70. * N as f32);
    card(ui, rect, 10, CLEAR, BORDER);
    ui.add_space(10.);
    std::array::from_fn(|i| {
        let row = Rect::from_min_size(rect.min + vec2(0., 70. * i as f32), vec2(rect.width(), 70.));
        if i > 0 {
            line(ui, row.left_top(), row.right_top(), BORDER);
        }
        let p = row.left_center() + vec2(20., 0.);
        label(ui, p - vec2(0., 10.), items[i].0, strong(14.), TEXT);
        label(ui, p + vec2(0., 10.), items[i].1, body(12.5), SECONDARY);
        row
    })
}
pub(super) fn value(ui: &Ui, r: Rect, text: &str, color: Color32) {
    ui.painter().text(
        r.right_center() - vec2(20., 0.),
        Align2::RIGHT_CENTER,
        text,
        strong(13.5),
        color,
    );
}
pub(super) fn key_link(ui: &mut Ui, at: Pos2, url: &'static str) {
    let text = tr("Get an API key");
    let bounds = ui
        .painter()
        .text(at, Align2::RIGHT_CENTER, text, strong(13.), ACCENT);
    if hit(ui, bounds.expand(3.), url, text)
        .on_hover_text(url)
        .clicked()
    {
        ui.ctx().open_url(OpenUrl::new_tab(url));
    }
}

pub(super) fn link_row(
    ui: &mut Ui,
    r: Rect,
    id: &str,
    text: &str,
    color: Color32,
    glyph: Icon,
) -> bool {
    let res = hit(ui, r.shrink(2.), id, id);
    if res.hovered() {
        ui.painter()
            .rect_filled(r.shrink(1.), 8, Color32::from_white_alpha(8));
    }
    value(ui, r.with_max_x(r.right() - 24.), text, color);
    icon(ui, r.right_center() - vec2(25., 0.), glyph, color, 16.);
    res.clicked()
}
pub(super) fn multiline(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    max: usize,
    id: &str,
    h: f32,
) -> bool {
    let r = block(ui, h);
    card(ui, r, 8, SOFT, OUTLINE);
    let mut area = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r.shrink(13.))
            .layout(Layout::top_down(Align::Min)),
    );
    let response = ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut area, |ui| {
            ui.add(
                TextEdit::multiline(text)
                    .id(Id::unique(id))
                    .hint_text(RichText::new(hint).font(body(14.)))
                    .font(body(14.))
                    .frame(FIELD)
                    .desired_width(f32::INFINITY)
                    .desired_rows(1)
                    .min_size(r.shrink(14.).size())
                    .char_limit(max),
            )
        })
        .inner;
    if response.has_focus() {
        focus_ring(ui, r);
    }
    let count = block(ui, 32.);
    ui.painter().text(
        count.right_center(),
        Align2::RIGHT_CENTER,
        format!("{} / {max}", text.chars().count()),
        body(12.),
        SECONDARY,
    );
    response.changed()
}

pub(super) fn ellipsis(ui: &Ui, at: Pos2, s: &str, font: FontId, color: Color32, max: f32) -> f32 {
    let mut job = text::LayoutJob::simple(s.to_owned(), font, color, f32::INFINITY);
    job.wrap = text::TextWrapping::truncate_at_width(max);
    let text = ui.painter().layout_job(job);
    let size = text.size();
    ui.painter()
        .galley(at - vec2(0., size.y * 0.5), text, color);
    size.x
}

pub(super) fn segmented<T: Copy + PartialEq, const N: usize>(
    ui: &mut Ui,
    strip: Rect,
    choice: &mut T,
    options: [(T, &str); N],
) {
    card(ui, strip, 8, SOFT, BORDER);
    let w = (strip.width() - 6.) / N as f32;
    for (i, (scope, name)) in options.into_iter().enumerate() {
        let r = rect(
            strip.left() + 3. + i as f32 * w,
            strip.top() + 3.,
            w,
            strip.height() - 6.,
        );
        let response = hit(ui, r, name, name);
        if response.clicked() {
            *choice = scope;
        }
        let selected = *choice == scope;
        if selected || response.hovered() {
            ui.painter()
                .rect_filled(r, 6, if selected { SELECTED } else { BORDER });
        }
        center(
            ui,
            r.center(),
            name,
            strong(12.5),
            if selected { ACCENT } else { TEXT },
        );
    }
}

pub(super) fn search_field(
    ui: &mut Ui,
    field: Rect,
    id: Id,
    query: &mut String,
    hint: &str,
    reserve: f32,
) -> Response {
    card(ui, field, 7, SOFT, OUTLINE);
    icon(
        ui,
        field.left_center() + vec2(16., 0.),
        Icon::Search,
        SECONDARY,
        16.,
    );
    let mut search = ui.place(
        field
            .shrink2(vec2(34., 4.))
            .with_max_x(field.right() - 34. - reserve),
        TextEdit::singleline(query)
            .id(id)
            .char_limit(256)
            .font(body(13.))
            .margin(0)
            .align(Align2::LEFT_CENTER)
            .frame(Frame::NONE)
            .desired_width(f32::INFINITY)
            .hint_text(RichText::new(hint).font(body(13.))),
    );
    if search.has_focus() {
        focus_ring(ui, field);
    }
    if !query.is_empty() {
        let clear = Rect::from_center_size(field.right_center() - vec2(17., 0.), Vec2::splat(27.));
        if ui
            .push_id(id, |ui| {
                icon_action(ui, clear, tr("Clear search"), Icon::Close)
            })
            .inner
        {
            query.clear();
            search.request_focus();
            search.mark_changed();
        }
    }
    search
}
