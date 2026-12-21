//! OSKV settings. Only the centre column scrolls.
mod controls;
mod models;
mod pages;
pub(super) use models::SetupTask;

use super::*;
use crate::i18n::normalize;
use controls::*;

#[derive(Default)]
pub(super) struct State {
    pub query: String,
    pub license_open: bool,
    models: Vec<String>,
    listing: Option<std::sync::mpsc::Receiver<Result<Vec<String>>>>,
}

const RAIL_WIDTH: f32 = 226.;
const HEADER: f32 = 52.;
const FOOTER: f32 = 56.;
const GUTTER: f32 = 32.;
const WORKSPACE: &str = "Workspace";
const SYSTEM: &str = "System";

struct Section {
    page: Page,
    title: &'static str,
    group: &'static str,
    glyph: Icon,
    keywords: &'static str,
}

const SECTIONS: [Section; 5] = [
    Section {
        page: Page::Settings,
        title: "General",
        group: WORKSPACE,
        glyph: Icon::Grid,
        keywords: "general control computer access macos screen accessibility approval gesture permission",
    },
    Section {
        page: Page::Personalize,
        title: "Personalization",
        group: WORKSPACE,
        glyph: Icon::Sliders,
        keywords: "shortcut keyboard microphone dictation voice space instructions language conversation",
    },
    Section {
        page: Page::Keys,
        title: "Providers and keys",
        group: WORKSPACE,
        glyph: Icon::Key,
        keywords: "api openai uzu qwen4 keychain model speech mlx cohere",
    },
    Section {
        page: Page::Feedback,
        title: "Feedback",
        group: SYSTEM,
        glyph: Icon::Message,
        keywords: "experience problem report feedback",
    },
    Section {
        page: Page::About,
        title: "About",
        group: SYSTEM,
        glyph: Icon::Info,
        keywords: "license mit version roomkit oskv copyright",
    },
];

impl Section {
    fn current(&self, page: Page) -> bool {
        page == self.page
            || (self.page == Page::Keys && matches!(page, Page::Edit(_) | Page::Model))
    }
    fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let text = normalize(&format!(
            "{} {} {} {} {} {}",
            self.group,
            self.title,
            self.keywords,
            tr(self.group),
            tr(self.title),
            tr(self.keywords)
        ));
        query.split_whitespace().all(|word| text.contains(word))
    }
}

impl App {
    pub(super) fn settings_panel(&mut self, ui: &mut Ui, bounds: Rect) {
        let cut = bounds.left() + RAIL_WIDTH;
        let rail = bounds.with_max_x(cut);
        let main = bounds.with_min_x(cut);
        let canvas = ui.painter().with_clip_rect(bounds.expand(PAD));
        let shadow = epaint::Shadow {
            offset: [0, 4],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(85),
        };
        canvas.add(shadow.as_shape(bounds, 13));
        canvas.rect_filled(bounds, 13, SURFACE);
        canvas.rect_filled(
            rail,
            CornerRadius {
                nw: 13,
                sw: 13,
                ne: 0,
                se: 0,
            },
            SIDEBAR,
        );
        canvas.rect_stroke(bounds, 13, Stroke::new(1_f32, BORDER), StrokeKind::Inside);
        line(ui, rail.right_top(), rail.right_bottom(), BORDER);
        let style = ui.style_mut();
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.selection.bg_fill = SELECTED;
        style.visuals.selection.stroke = Stroke::new(1_f32, ACCENT);
        style.visuals.widgets.active.fg_stroke.color = ACCENT;
        style.visuals.widgets.hovered.fg_stroke.color = ACCENT;
        style.visuals.hyperlink_color = ACCENT;
        style.visuals.faint_bg_color = SOFT;
        style.visuals.extreme_bg_color = SOFT;

        if self.page == Page::Personalize {
            self.capture_shortcut(ui);
        }
        self.sidebar(ui, rail);
        let page = self.page;
        let Some(section) = SECTIONS.iter().find(|s| s.current(page)) else {
            return;
        };
        let top = main.top() + HEADER;
        let bottom = main.bottom() - FOOTER;
        line(ui, pos2(cut, top), pos2(main.right(), top), BORDER);
        line(ui, pos2(cut, bottom), pos2(main.right(), bottom), BORDER);
        let mut crumb = format!(
            "{}  /  {}  /  {}",
            tr("Settings"),
            tr(section.group),
            tr(section.title)
        );
        if let Page::Edit(p) = page {
            crumb.push_str(&format!("  /  {}", p.name));
        }
        label(
            ui,
            pos2(cut + GUTTER, top - HEADER / 2.),
            &crumb,
            strong(12.),
            SECONDARY,
        );

        let content = Rect::from_min_max(pos2(cut, top + 1.), pos2(main.right() - 1., bottom));
        let mut body = ui.new_child(
            UiBuilder::new()
                .id_salt(("settings", page))
                .max_rect(content)
                .layout(Layout::top_down(Align::Min)),
        );
        body.set_clip_rect(content);
        body.spacing_mut().item_spacing = Vec2::ZERO;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(&mut body, |ui| {
                Frame::NONE
                    .inner_margin(Margin::symmetric(GUTTER as i8, 26))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        match page {
                            Page::Settings => self.general(ui),
                            Page::Keys => self.providers(ui),
                            Page::Model => self.model_editor(ui),
                            Page::Personalize => self.personalization(ui),
                            Page::Edit(p) => self.key_editor(ui, p),
                            Page::Feedback => self.report(ui),
                            Page::About => self.about(ui),
                            _ => {}
                        }
                    });
            });
        if self.page == page {
            self.footer(ui, main.with_min_y(bottom));
        }
    }

    fn sidebar(&mut self, ui: &mut Ui, r: Rect) {
        let x = r.left();
        let y = r.top();
        let at = pos2(x + 37., y + 42.);
        ui.painter()
            .rect_filled(Rect::from_center_size(at, Vec2::splat(30.)), 7, NAVY);
        let dim = Color32::from_rgb(71, 76, 168);
        brand_mark(
            ui,
            at,
            32.,
            INDIGO,
            [INDIGO, dim, dim, Color32::from_rgb(49, 58, 115)],
        );
        tracked(ui, pos2(x + 64., y + 42.), "roomkit.", 25., -1., TEXT);
        label(
            ui,
            pos2(x + 21., y + 89.),
            tr("Settings"),
            strong(14.),
            TEXT,
        );
        let field = rect(x + 11., y + 107., r.width() - 23., 37.);
        card(ui, field, 7, SOFT, OUTLINE);
        icon(
            ui,
            pos2(x + 25., field.center().y),
            Icon::Search,
            SECONDARY,
            16.,
        );
        let search = ui.place(
            field.shrink2(vec2(34., 4.)),
            TextEdit::singleline(&mut self.settings.query)
                .id(Id::new("settings_search"))
                .char_limit(80)
                .font(body(13.))
                .margin(0)
                .vertical_align(Align::Center)
                .frame(false)
                .desired_width(f32::INFINITY)
                .hint_text(RichText::new(tr("Search…")).color(SECONDARY)),
        );
        if search.has_focus() {
            focus_ring(ui, field);
        }
        if !self.settings.query.is_empty() {
            let clear =
                Rect::from_center_size(field.right_center() - vec2(17., 0.), Vec2::splat(27.));
            if icon_action(ui, clear, tr("Clear search"), Icon::Close) {
                self.settings.query.clear();
                search.request_focus();
            }
        }
        let enter = search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let query = normalize(self.settings.query.trim());
        let mut group = "";
        let mut next = y + 149.;
        let mut chosen = None;
        for section in &SECTIONS {
            if !section.matches(&query) {
                continue;
            }
            if group != section.group {
                group = section.group;
                tracked(
                    ui,
                    pos2(x + 32., next + 21.),
                    &tr(group).to_uppercase(),
                    10.,
                    1.,
                    SECONDARY,
                );
                next += 39.;
            }
            let area = rect(x + 10., next, r.width() - 21., 33.);
            let item = hit(ui, area, section.title, tr(section.title));
            let active = section.current(self.page);
            let color = if active { ACCENT } else { SECONDARY };
            if active || item.hovered() {
                ui.painter()
                    .rect_filled(area, 7, if active { SELECTED } else { SOFT });
            }
            icon(
                ui,
                pos2(x + 34., area.center().y),
                section.glyph,
                color,
                18.,
            );
            label(
                ui,
                pos2(x + 53., area.center().y),
                tr(section.title),
                body(13.),
                color,
            );
            if item.clicked() || (enter && chosen.is_none()) {
                chosen = Some(section.page);
            }
            next += 36.;
        }
        if group.is_empty() {
            label(
                ui,
                pos2(x + 22., y + 173.),
                tr("No matching settings"),
                body(12.5),
                SECONDARY,
            );
        }
        if let Some(chosen) = chosen {
            self.settings.query.clear();
            if self.page != chosen {
                self.navigate(chosen);
            }
        }
        label(
            ui,
            pos2(x + 22., r.bottom() - 26.),
            if self.demo() {
                tr("OSKV  ·  Demo")
            } else {
                tr("OSKV  ·  Voice assistant")
            },
            body(11.5),
            SECONDARY,
        );
    }

    fn footer(&mut self, ui: &mut Ui, r: Rect) {
        let y = r.center().y;
        let right = r.right() - 18.;
        let hint = match self.page {
            _ if self.demo() => tr("Local demo. Settings are temporary."),
            Page::Settings => tr("Changes take effect immediately."),
            Page::Keys | Page::Edit(_) => tr("Keys are stored in the system keychain."),
            Page::Personalize | Page::Model => tr("Changes are saved on this Mac."),
            Page::Feedback => tr("Nothing is sent automatically."),
            _ => "OSKV  ·  © 2026 Sylvain Boily",
        };
        let editing = matches!(self.page, Page::Edit(_) | Page::Model)
            || (self.page == Page::Personalize
                && (self.draft != self.preferences || self.recording_shortcut));
        let width = if editing { 202. } else { 81. };
        let hint_area = Rect::from_min_max(
            pos2(r.left() + GUTTER, y - 21.),
            pos2(right - width - 12., y + 21.),
        );
        ui.new_child(
            UiBuilder::new()
                .max_rect(hint_area)
                .layout(Layout::left_to_right(Align::Center)),
        )
        .add(
            Label::new(
                RichText::new(self.notice.map(tr).unwrap_or(hint))
                    .font(body(12.))
                    .color(if self.notice.is_some() {
                        WARNING
                    } else {
                        SECONDARY
                    }),
            )
            .wrap()
            .halign(Align::Min),
        );
        if editing {
            if button(
                ui,
                rect(right - 202., y - 17., 84., 34.),
                tr("Cancel"),
                Kind::Normal,
            ) {
                if matches!(self.page, Page::Edit(_) | Page::Model) {
                    self.navigate(Page::Keys);
                } else {
                    self.navigate(Page::Personalize);
                }
                return;
            }
            let (name, kind) = if self.remove {
                (tr("Delete"), Kind::Danger)
            } else {
                (tr("Save"), Kind::Primary)
            };
            if button(ui, rect(right - 110., y - 17., 110., 34.), name, kind) {
                match self.page {
                    Page::Edit(p) => self.save_key(p),
                    Page::Model => self.save_model(),
                    Page::Personalize if self.recording_shortcut => {
                        self.notice = Some("Choose a shortcut or cancel recording.")
                    }
                    Page::Personalize => match self.save_personalization() {
                        Err(error) => self.notice = Some(error),
                        Ok(()) => {
                            self.navigate(Page::Personalize);
                            self.notice = None;
                        }
                    },
                    _ => {}
                }
            }
        } else if button(
            ui,
            rect(right - 81., y - 17., 81., 34.),
            tr("Done"),
            Kind::Normal,
        ) {
            self.navigate(Page::Bar);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_ignores_french_accents_and_handles_key_editor() {
        let matching = |text: &str| {
            SECTIONS
                .iter()
                .filter(|s| s.matches(&normalize(text)))
                .map(|s| s.page)
                .collect::<Vec<_>>()
        };
        assert_eq!(matching("API KEYS"), [Page::Keys]);
        assert_eq!(matching("Qwen4 Uzu"), [Page::Keys]);
        assert_eq!(matching("license MIT"), [Page::About]);
        assert_eq!(matching("shortcut"), [Page::Personalize]);
        assert!(SECTIONS[2].current(Page::Edit(crate::providers::OPENAI_KEY)));
    }
    #[test]
    fn credential_editor_clears_draft_and_removal_only_affects_selected_key() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.navigate(Page::Edit(crate::providers::OPENAI_KEY));
        app.secret.push_str("demo-dummy-key-test-123456");
        app.save_key(crate::providers::OPENAI_KEY);
        assert_eq!(app.page, Page::Keys);
        assert!(app.secret.is_empty());
        assert!(app.key_saved);
        app.navigate(Page::Edit(crate::providers::OPENAI_KEY));
        app.remove = true;
        app.save_key(crate::providers::OPENAI_KEY);
        assert!(!app.key_saved);
    }
}
