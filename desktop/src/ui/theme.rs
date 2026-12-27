//! RoomKit's dark media palette, typography and compact desktop controls.
use eframe::egui::*;

pub const NAVY: Color32 = Color32::from_rgb(15, 23, 42);
pub const RAIL: Color32 = Color32::from_rgb(17, 28, 49);
pub const SLATE: Color32 = Color32::from_rgb(30, 41, 59);
pub const LINE: Color32 = Color32::from_rgb(51, 65, 85);
pub const EDGE: Color32 = Color32::from_rgb(64, 77, 105);
pub const INK: Color32 = Color32::from_rgb(241, 245, 249);
pub const MUTED: Color32 = Color32::from_rgb(156, 173, 195);
pub const INDIGO: Color32 = Color32::from_rgb(99, 102, 241);
pub const LIGHT: Color32 = Color32::from_rgb(165, 180, 252);
pub const CYAN: Color32 = Color32::from_rgb(34, 211, 238);
pub const BLUE: Color32 = Color32::from_rgb(79, 70, 229);
pub const ROSE: Color32 = Color32::from_rgb(253, 164, 175);
pub const AMBER: Color32 = Color32::from_rgb(249, 191, 104);
pub const ACTIVE: Color32 = Color32::from_rgb(38, 49, 83);
pub const CLEAR: Color32 = Color32::TRANSPARENT;

/// Around the text of a field whose border is drawn by its page.
pub const FIELD: Frame = Frame {
    inner_margin: Margin::symmetric(4, 2),
    ..Frame::NONE
};

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    for (name, bytes) in [
        ("Body", &include_bytes!("../../assets/Inter.ttf")[..]),
        (
            "Strong",
            &include_bytes!("../../assets/Inter-SemiBold.ttf")[..],
        ),
        (
            "Title",
            &include_bytes!("../../assets/SpaceGrotesk.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(bytes).into());
        let mut family = fonts.families[&FontFamily::Proportional].clone();
        family.insert(0, name.into());
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .insert(0, "Body".into());
    ctx.set_fonts(fonts);
    let mut style = Style {
        visuals: Visuals::dark(),
        ..Default::default()
    };
    style.visuals.override_text_color = Some(INK);
    style.visuals.weak_text_color = Some(MUTED);
    style.visuals.selection.bg_fill = BLUE;
    style.visuals.selection.stroke.color = CYAN;
    style.visuals.extreme_bg_color = NAVY;
    style.visuals.window_fill = SLATE;
    style.visuals.window_stroke = Stroke::new(1_f32, LINE);
    style.visuals.window_corner_radius = 10.into();
    style.text_styles.insert(TextStyle::Body, body(13.));
    style.text_styles.insert(TextStyle::Button, strong(13.));
    style.interaction.tooltip_delay = 0.42;
    ctx.set_global_style(style);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}
pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Strong".into()))
}
pub fn title(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("Title".into()))
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
pub fn card(ui: &Ui, r: Rect, radius: u8, fill: Color32, edge: Color32) {
    ui.painter().rect(
        r,
        radius,
        fill,
        Stroke::new(1_f32, edge),
        StrokeKind::Inside,
    );
}
pub fn label(ui: &Ui, pt: Pos2, text: &str, font: FontId, color: Color32) {
    ui.painter()
        .text(pt, Align2::LEFT_CENTER, text, font, color);
}
/// The first `max` characters of a name, with an ellipsis if it is longer.
pub fn shorten(name: &str, max: usize) -> String {
    match name.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_owned(),
    }
}
pub fn center(ui: &Ui, pt: Pos2, text: &str, font: FontId, color: Color32) {
    ui.painter()
        .text(pt, Align2::CENTER_CENTER, text, font, color);
}
pub fn line(ui: &Ui, a: Pos2, b: Pos2, color: Color32) {
    ui.painter().line_segment([a, b], Stroke::new(1_f32, color));
}
pub fn mark(ui: &Ui, c: Pos2, size: f32) {
    brand_mark(
        ui,
        c,
        size,
        LIGHT,
        [CYAN, LIGHT, INDIGO, Color32::from_rgb(73, 76, 165)],
    );
}
pub fn brand_mark(ui: &Ui, c: Pos2, size: f32, border: Color32, tiles: [Color32; 4]) {
    let unit = size / 32.;
    let p = ui.painter();
    p.rect_stroke(
        Rect::from_center_size(c, Vec2::splat(size)),
        (7. * unit) as u8,
        Stroke::new((2. * unit).max(1.5), border),
        StrokeKind::Inside,
    );
    for (i, col) in tiles.into_iter().enumerate() {
        let off = vec2((i % 2) as f32 - 0.5, (i / 2) as f32 - 0.5) * 11. * unit;
        p.rect_filled(
            Rect::from_center_size(c + off, Vec2::splat(unit * 8.5)),
            (2.2 * unit) as u8,
            col,
        );
    }
}
/// The mark of a service, from a bundled PNG that is read once.
pub fn artwork(ui: &Ui, at: Pos2, png: &'static [u8], width: f32) {
    let id = Id::unique(("artwork", png.as_ptr()));
    let texture = ui
        .ctx()
        .data(|d| d.get_temp::<TextureHandle>(id))
        .unwrap_or_else(|| {
            let img = image::load_from_memory(png)
                .expect("bundled artwork")
                .into_rgba8();
            let pixels =
                ColorImage::from_rgba_unmultiplied([img.width() as _, img.height() as _], &img);
            let handle = ui
                .ctx()
                .load_texture("artwork", pixels, TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(id, handle.clone()));
            handle
        });
    let size = texture.resolution_vec2();
    ui.painter().image(
        texture.id(),
        Rect::from_center_size(at, size * (width / size.x)),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}
pub fn hit(ui: &mut Ui, r: Rect, id: &str, name: &str) -> Response {
    let response = ui
        .interact(r, ui.scope_id().with(id), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    if response.has_focus() {
        ui.painter().rect_stroke(
            r.expand(2.),
            9.,
            Stroke::new(1.5_f32, CYAN),
            StrokeKind::Outside,
        );
    }
    response
}
#[derive(Clone, Copy)]
pub enum Icon {
    Close,
    Back,
    Wave,
    Send,
    Stop,
    Key,
    Screen,
    Pointer,
    Grid,
    Usage,
    Search,
    Down,
    Check,
    Chevron,
    Mic,
    MicOff,
    HangUp,
    Arrow,
    Sliders,
    Info,
    Message,
    Lock,
    Phone,
    Flask,
}
pub fn icon(ui: &Ui, at: Pos2, kind: Icon, color: Color32, size: f32) {
    use Icon::*;
    let p = ui.painter();
    let s = size / 24.;
    let xy = |x: f32, y: f32| at + vec2(x - 12., y - 12.) * s;
    let stroke = Stroke::new((1.85 * s).max(1.4), color);
    let path = |pts: &[(f32, f32)]| {
        p.add(Shape::line(
            pts.iter().map(|&(x, y)| xy(x, y)).collect(),
            stroke,
        ));
    };
    let ring = |x, y, r: f32| {
        p.circle_stroke(xy(x, y), r * s, stroke);
    };
    let outline = |x, y, w: f32, h: f32, r: f32| {
        p.rect_stroke(
            Rect::from_min_size(xy(x, y), vec2(w, h) * s),
            r * s,
            stroke,
            StrokeKind::Middle,
        );
    };
    match kind {
        Close => {
            path(&[(5., 5.), (19., 19.)]);
            path(&[(5., 19.), (19., 5.)]);
        }
        Wave => {
            for (i, h) in [3., 7., 10., 5., 2.5].into_iter().enumerate() {
                p.rect_filled(
                    Rect::from_center_size(xy(3. + 4.5 * i as f32, 12.), vec2(2.5, 2. * h) * s),
                    2.,
                    color,
                );
            }
        }
        Send => {
            path(&[(4., 12.), (12., 4.), (20., 12.)]);
            path(&[(12., 4.), (12., 21.)]);
        }
        Stop => {
            p.rect_filled(Rect::from_center_size(at, Vec2::splat(13. * s)), 3., color);
        }
        Check => path(&[(4., 12.), (9., 17.), (20., 6.)]),
        Key => {
            ring(16., 8., 5.5);
            path(&[
                (12., 12.),
                (3., 21.),
                (3., 17.),
                (7., 17.),
                (7., 14.),
                (10., 14.),
            ]);
            p.circle_filled(xy(17.5, 6.5), 1.2 * s, color);
        }
        Lock => {
            outline(4.5, 10., 15., 11., 2.);
            path(&[
                (8., 10.),
                (8., 6.5),
                (9., 4.),
                (12., 3.),
                (15., 4.),
                (16., 6.5),
                (16., 10.),
            ]);
        }
        Screen => {
            outline(2., 4., 20., 13., 2.);
            path(&[(12., 17.), (12., 21.)]);
            path(&[(7., 21.), (17., 21.)]);
        }
        Pointer => path(&[(4., 3.), (21., 11.), (13.5, 13.5), (11., 21.), (4., 3.)]),
        Search => {
            ring(10., 10., 7.);
            path(&[(15., 15.), (21., 21.)]);
        }
        Usage => {
            path(&[(3., 3.), (3., 21.), (22., 21.)]);
            for (x, y) in [(8., 12.), (13., 6.), (18., 9.)] {
                path(&[(x, 17.), (x, y)]);
            }
        }
        Grid => {
            for x in [3., 14.] {
                for y in [3., 14.] {
                    outline(x, y, 7., 7., 2.);
                }
            }
        }
        Down => path(&[(5., 9.), (12., 16.), (19., 9.)]),
        HangUp => {
            let arc = (0..=20)
                .map(|i| {
                    let t = i as f32 / 10. - 1.;
                    xy(12. + 9. * t, 8.5 + 4.5 * t * t)
                })
                .collect();
            p.add(Shape::line(arc, Stroke::new(3.5 * s, color)));
            for side in [-1., 1.] {
                p.line_segment(
                    [xy(12. + 8.7 * side, 14.5), xy(12. + 6. * side, 13.)],
                    Stroke::new(5.4 * s, color),
                );
            }
        }
        MicOff => {
            path(&[
                (9., 6.),
                (9., 5.),
                (10., 3.),
                (12., 2.),
                (14., 3.),
                (15., 5.),
                (15., 11.),
            ]);
            path(&[(9., 10.), (9., 12.), (10., 14.), (12., 15.), (14., 15.)]);
            path(&[(5., 10.), (5., 13.), (7., 17.), (12., 19.), (16., 18.)]);
            path(&[(19., 10.), (19., 13.), (18., 15.)]);
            path(&[(12., 19.), (12., 22.)]);
            path(&[(2., 2.), (22., 22.)]);
        }
        Mic => {
            outline(9., 2., 6., 13., 3.);
            path(&[
                (5., 10.),
                (5., 13.),
                (7., 17.),
                (12., 19.),
                (17., 17.),
                (19., 13.),
                (19., 10.),
            ]);
            path(&[(12., 19.), (12., 22.)]);
        }
        Phone => {
            outline(6., 2., 12., 20., 3.);
            path(&[(10.5, 18.5), (13.5, 18.5)]);
        }
        Flask => {
            path(&[(8.5, 3.), (15.5, 3.)]);
            path(&[
                (10., 3.),
                (10., 9.5),
                (4.5, 19.),
                (5.8, 21.),
                (18.2, 21.),
                (19.5, 19.),
                (14., 9.5),
                (14., 3.),
            ]);
            path(&[(7.4, 15.), (16.6, 15.)]);
        }
        Chevron => path(&[(9., 5.), (16., 12.), (9., 19.)]),
        Back => path(&[(15., 5.), (8., 12.), (15., 19.)]),
        Arrow => {
            path(&[(5., 19.), (18., 6.)]);
            path(&[(7., 6.), (18., 6.), (18., 17.)]);
        }
        Info => {
            ring(12., 12., 9.5);
            path(&[(12., 11.), (12., 17.)]);
            p.circle_filled(xy(12., 7.5), 1.2 * s, color);
        }
        Sliders => {
            for (x, y) in [(9., 7.), (15., 17.)] {
                path(&[(2., y), (x - 3., y)]);
                ring(x, y, 3.);
                path(&[(x + 3., y), (22., y)]);
            }
        }
        Message => path(&[
            (3., 4.),
            (21., 4.),
            (21., 17.),
            (10., 17.),
            (4., 21.),
            (4., 17.),
            (3., 17.),
            (3., 4.),
        ]),
    }
}
pub fn icon_btn(ui: &mut Ui, r: Rect, name: &str, kind: Icon, fill: Color32, fg: Color32) -> bool {
    let res = hit(ui, r, name, name);
    let color = if res.hovered() {
        if fill == CLEAR {
            SLATE
        } else {
            fill.gamma_multiply(0.85)
        }
    } else {
        fill
    };
    ui.painter()
        .circle_filled(r.center(), r.width() * 0.5, color);
    icon(ui, r.center(), kind, fg, (r.width() * 0.75).min(21.));
    res.on_hover_text(name).clicked()
}
pub fn surface(ui: &mut Ui, r: Rect, radius: u8, edge: Color32) {
    let shadow = epaint::Shadow {
        offset: [0, 5],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(97),
    };
    ui.painter().add(shadow.as_shape(r, radius));
    card(ui, r, radius, NAVY, edge);
    let mut mesh = Mesh::default();
    let base = r.shrink(1.);
    for i in 0..=32 {
        let off = (i as f32 / 32. - 0.5) * std::f32::consts::PI;
        let alpha = (off.cos() * 40.) as u8;
        let x = base.center().x + off.sin() * (base.width() / 2. - radius as f32);
        mesh.colored_vertex(
            pos2(x, base.top()),
            Color32::from_rgba_unmultiplied(99, 102, 241, alpha),
        );
        mesh.colored_vertex(pos2(x, base.top() + base.height().min(82.)), CLEAR);
        if i > 0 {
            let n = i * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n, n + 1)
        }
    }
    ui.painter().add(Shape::mesh(mesh));
}

// Trace the top edge and right half-circle, then mirror for the return trip.
// Using distance along the outline keeps the reflection moving at a steady pace.
fn capsule_point(r: Rect, distance: f32) -> Pos2 {
    let radius = r.height() / 2.;
    let straight = r.width() - r.height();
    let half = straight + std::f32::consts::PI * radius;
    let d = distance.rem_euclid(2. * half);
    let along = d % half;
    let offset = if along <= straight {
        vec2(along - straight / 2., -radius)
    } else {
        let angle = (along - straight) / radius - std::f32::consts::FRAC_PI_2;
        vec2(straight / 2., 0.) + radius * Vec2::angled(angle)
    };
    r.center() + if d < half { offset } else { -offset }
}

pub fn working_glint(ui: &Ui, bounds: Rect, seconds: f32) {
    let r = bounds.shrink(0.5);
    let distance = seconds * 96.;
    let head = capsule_point(r, distance);
    let points = (-24..=24)
        .map(|i| capsule_point(r, distance + i as f32 * 2.))
        .collect();
    let stroke = epaint::PathStroke::new_uv(1.25_f32, move |_, p| {
        let weight = (1. - p.distance_sq(head) / 32_f32.powi(2)).max(0.);
        CYAN.gamma_multiply(weight * weight)
    });
    ui.painter().add(Shape::line(points, stroke));
}
