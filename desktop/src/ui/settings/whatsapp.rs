//! Link a WhatsApp account and choose the phones that can call it.
use super::pages::switch;
use super::*;
use crate::{
    config::{WhatsApp, dialable, masked},
    ui::phone::Refused,
    whatsapp::Status,
};

const CODE: f32 = 232.;
const ROW: f32 = 54.;

pub(super) fn summary() -> &'static str {
    if platform::DESKTOP_CONTROL {
        tr("Call OSKV with video to see this screen and speak your requests.")
    } else {
        tr("Call OSKV with video to speak your requests.")
    }
}

/// What to know before turning WhatsApp on, and again before linking.
pub(super) fn risks(ui: &mut Ui) {
    paragraph(
        ui,
        tr(
            "Use a second WhatsApp account. An account cannot call itself, so you call this one from your usual phone.",
        ),
        SECONDARY,
    );
    ui.add_space(8.);
    paragraph(
        ui,
        tr("OSKV connects as an unofficial linked device. WhatsApp can ban accounts that use one."),
        WARNING,
    );
}

/// Black on white with its margin, whatever the theme. Phones need both.
fn paint_code(ui: &Ui, area: Rect, payload: &str) {
    ui.painter().rect_filled(area, 10, Color32::WHITE);
    let Ok(code) = qrcode::QrCode::new(payload) else {
        return;
    };
    let side = code.width();
    let cell = area.width() / (side + 8) as f32;
    let origin = area.min + Vec2::splat(cell * 4.);
    for (i, module) in code.to_colors().into_iter().enumerate() {
        if module == qrcode::Color::Dark {
            let at = origin + vec2((i % side) as f32, (i / side) as f32) * cell;
            // Neighbours overlap a little, or thin lines appear between them.
            let module = Rect::from_min_size(at, Vec2::splat(cell + 0.3));
            ui.painter().rect_filled(module, 0, Color32::BLACK);
        }
    }
}

impl App {
    pub(super) fn whatsapp_settings(&mut self, ui: &mut Ui) {
        heading(ui, "WhatsApp", summary());
        let Some(status) = self.phone.as_ref().map(|phone| phone.link.status()) else {
            let title = (tr("Linked account"), tr("Unavailable in the local demo."));
            let [row] = rows(ui, [title]);
            value(ui, row, tr("Demo"), SECONDARY);
            return;
        };
        match self.preferences.whatsapp.account.clone() {
            Some(account) => {
                self.linked_account(ui, &account, &status);
                self.callers(ui, status == Status::Ready);
            }
            None => self.link_account(ui, &status),
        }
    }

    fn link_account(&mut self, ui: &mut Ui, status: &Status) {
        section(ui, tr("Link an account"));
        risks(ui);
        ui.add_space(16.);
        let Some(phone) = &mut self.phone else { return };
        match status {
            Status::Code(payload) => {
                let area = block(ui, CODE);
                paint_code(ui, area.with_max_x(area.left() + CODE), payload);
                let steps = [
                    tr("1. Open WhatsApp on the phone of that account."),
                    tr("2. Open Linked devices, then Link a device."),
                    tr("3. Scan this code. It changes every few seconds."),
                ];
                let left = area.left() + CODE + 26.;
                for (i, step) in steps.into_iter().enumerate() {
                    let at = pos2(left, area.top() + 24. + 30. * i as f32);
                    label(ui, at, step, body(13.), TEXT);
                }
                let r = rect(left, area.bottom() - 34., 96., 34.);
                if button(ui, r, tr("Cancel"), Kind::Normal) {
                    phone.link.cancel_pairing();
                }
            }
            Status::Connecting | Status::Ready => {
                paragraph(ui, tr("Connecting to WhatsApp…"), ACCENT);
            }
            Status::Off | Status::Failed(_) => {
                if let Status::Failed(reason) = status {
                    paragraph(ui, tr(reason), ERROR);
                    ui.add_space(10.);
                }
                let r = block(ui, 36.);
                let r = r.with_max_x(r.left() + 200.);
                if button(ui, r, tr("Show the code"), Kind::Primary) {
                    phone.link.pair();
                }
            }
        }
    }

    fn linked_account(&mut self, ui: &mut Ui, account: &str, status: &Status) {
        section(ui, tr("Linked account"));
        let enabled = self.preferences.whatsapp.enabled;
        let Some(phone) = &self.phone else { return };
        let (unlinking, stopped) = (phone.link.unlinking(), phone.link.stopped());
        let failed = phone.still_linked && !unlinking;
        let state = match status {
            Status::Failed(reason) => tr(reason),
            _ if unlinking => tr("Unlinking…"),
            Status::Ready => tr("Online. OSKV answers the phones below."),
            _ if enabled => tr("Connecting to WhatsApp…"),
            _ => tr("Offline. Nobody can call OSKV."),
        };
        let number = masked(&format!("+{account}"));
        let [toggle, device] = rows(
            ui,
            [
                (tr("Answer video calls"), state),
                (
                    &number,
                    if self.settings.unlink {
                        tr("Unlink this account from OSKV?")
                    } else if failed {
                        tr("This account is still linked.")
                    } else {
                        tr("Its keys stay on this computer.")
                    },
                ),
            ],
        );
        if switch(ui, toggle, tr("Answer video calls"), enabled) && !unlinking {
            let mut settings = self.preferences.whatsapp.clone();
            settings.enabled = !enabled;
            self.change_whatsapp(settings);
        }
        if failed {
            paragraph(
                ui,
                tr(
                    "WhatsApp did not confirm the removal. Remove OSKV under Linked devices on the phone, then choose Forget. It only deletes the keys on this computer.",
                ),
                WARNING,
            );
        }
        if stopped {
            let r = block(ui, 36.);
            let r = r.with_max_x(r.left() + 200.);
            if button(ui, r, tr("Try again"), Kind::Primary) {
                self.connect_phone();
            }
        }
        let right = device.right_center() - vec2(20., 17.);
        let last = rect(right.x - 96., right.y, 96., 34.);
        if !self.settings.unlink && !failed {
            if !unlinking && button(ui, last, tr("Unlink"), Kind::Normal) {
                self.settings.unlink = true;
            }
            return;
        }
        let Some(phone) = &mut self.phone else { return };
        let first = last.translate(vec2(-104., 0.));
        if button(ui, first, tr("Cancel"), Kind::Normal) {
            self.settings.unlink = false;
            phone.still_linked = false;
        }
        let remove = if failed { tr("Forget") } else { tr("Unlink") };
        if button(ui, last, remove, Kind::Danger) {
            self.settings.unlink = false;
            phone.still_linked = false;
            if failed {
                phone.link.forget(account.to_owned());
            } else {
                phone.link.unlink(account.to_owned());
            }
        }
    }

    fn callers(&mut self, ui: &mut Ui, online: bool) {
        section(ui, tr("Phones that can call"));
        paragraph(
            ui,
            tr(
                "Whoever holds one of these phones sees this screen and controls this computer. Every other call keeps ringing unanswered.",
            ),
            SECONDARY,
        );
        ui.add_space(10.);
        self.refused_rows(ui);
        for caller in self.preferences.whatsapp.callers.clone() {
            self.caller_row(ui, &caller, online);
        }
        let area = block(ui, 40.);
        let add = area.with_min_x(area.right() - 96.);
        let field = area.with_max_x(add.left() - 10.);
        card(ui, field, 7, SOFT, OUTLINE);
        let response = ui.place(
            field.shrink2(vec2(12., 3.)),
            TextEdit::singleline(&mut self.settings.number)
                .id(Id::unique("whatsapp_number"))
                .hint_text(
                    RichText::new(tr(
                        "Number with its country code, for example +1 418 555 0123",
                    ))
                    .font(body(14.)),
                )
                .desired_width(f32::INFINITY)
                .align(Align2::LEFT_CENTER)
                .font(body(14.))
                .char_limit(32)
                .frame(FIELD),
        );
        if response.has_focus() {
            focus_ring(ui, field);
        }
        let entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if button(ui, add, tr("Add"), Kind::Primary) || entered {
            let number = self.settings.number.clone();
            if self.allow(&number) {
                self.settings.number.clear();
            }
        }
    }

    fn caller_row(&mut self, ui: &mut Ui, caller: &str, online: bool) {
        let r = block(ui, ROW);
        card(ui, r, 10, CLEAR, BORDER);
        ui.add_space(8.);
        let at = r.left_center() + vec2(20., 0.);
        label(ui, at, &masked(caller), strong(14.), TEXT);
        ui.push_id(caller, |ui| {
            let remove = rect(r.right() - 116., r.center().y - 17., 96., 34.);
            if button(ui, remove, tr("Remove"), Kind::Normal) {
                let mut settings = self.preferences.whatsapp.clone();
                settings.callers.retain(|known| known != caller);
                self.change_whatsapp(settings);
            }
            let call = remove.translate(vec2(-104., 0.));
            if online && dialable(caller) && button(ui, call, tr("Call"), Kind::Normal) {
                self.notice = self.dial(caller.to_owned()).err();
            }
        });
    }

    // WhatsApp can hide the number of a caller behind an identifier. Only the
    // user can tell which call was theirs, from its time.
    fn refused_rows(&mut self, ui: &mut Ui) {
        let Some(phone) = &self.phone else { return };
        for Refused { caller, at } in phone.refused.clone() {
            let title = format!("{} {}", tr("Unanswered call from"), masked(&caller));
            let time = at.format("%H:%M");
            let advice = tr("Allow it only if you made this call.");
            let [r] = rows(ui, [(&title, &format!("{} {time}. {advice}", tr("At")))]);
            let p = r.right_center() - vec2(220., 17.);
            // A click belongs to one caller, even if the rows move meanwhile.
            let done = ui.push_id(("refused", &caller), |ui| {
                let first = rect(p.x, p.y, 96., 34.);
                let last = first.translate(vec2(104., 0.));
                let ignored = button(ui, first, tr("Ignore"), Kind::Normal);
                let allowed = button(ui, last, tr("Allow"), Kind::Primary);
                ignored || (allowed && self.allow(&caller))
            });
            if done.inner
                && let Some(phone) = &mut self.phone
            {
                phone.forget_refused(&caller);
            }
        }
    }

    fn allow(&mut self, caller: &str) -> bool {
        let mut settings = self.preferences.whatsapp.clone();
        match settings.allow(caller) {
            Ok(()) => self.change_whatsapp(settings),
            Err(reason) => self.notice = Some(reason),
        }
        self.notice.is_none()
    }

    pub(super) fn change_whatsapp(&mut self, settings: WhatsApp) {
        self.notice = self.save_whatsapp(settings).err();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::initialize(None, Page::WhatsApp, None, None);
        app.phone = Some(phone::Phone::new(std::path::PathBuf::new()));
        app
    }

    fn painted() -> Context {
        let ctx = Context::default();
        setup(&ctx);
        ctx
    }

    /// Every text of the page and where it is.
    fn page(app: &mut App, ctx: &Context, events: Vec<eframe::egui::Event>) -> Vec<(String, Rect)> {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(690., 1200.))),
            events,
            ..Default::default()
        };
        let frame = run_frame(ctx, input, |ui| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ui, |ui| app.whatsapp_settings(ui));
        });
        let text = |shape: &epaint::ClippedShape| match &shape.shape {
            Shape::Text(text) => Some((
                text.galley.text().to_owned(),
                shape.shape.visual_bounding_rect(),
            )),
            _ => None,
        };
        frame.shapes.iter().filter_map(text).collect()
    }

    fn texts(app: &mut App) -> String {
        let all = page(app, &painted(), vec![]);
        let all: Vec<_> = all.into_iter().map(|(text, _)| text).collect();
        all.join("\n")
    }

    /// Click the first button with this name.
    fn click(app: &mut App, name: &str) {
        use eframe::egui::Event;
        let ctx = painted();
        let shown = page(app, &ctx, vec![]);
        let named = shown.iter().find(|(text, _)| text == name);
        let pos = named.expect(name).1.center();
        for pressed in [true, false] {
            let button = Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            page(app, &ctx, vec![Event::PointerMoved(pos), button]);
        }
    }

    fn linked(app: &mut App) {
        app.preferences.whatsapp = WhatsApp {
            opted_in: true,
            account: Some("14185550100".into()),
            ..Default::default()
        };
    }

    #[test]
    fn a_linked_account_never_shows_whole_numbers() {
        let mut app = app();
        assert!(texts(&mut app).contains(tr("Show the code")));
        let mut settings = WhatsApp {
            account: Some("14185550100".into()),
            ..Default::default()
        };
        settings.allow("+14185550123").unwrap();
        app.save_whatsapp(settings).unwrap();
        let phone = app.phone.as_mut().unwrap();
        phone.refuse("12025550199@lid", chrono::Local::now());
        let shown = texts(&mut app);
        for end in ["0100", "0123", "0199"] {
            assert!(shown.contains(&format!("••••{end}")), "{shown}");
        }
        assert!(!shown.contains("418555") && !shown.contains("202555"));
        // Nothing can be dialed before the account is online.
        assert!(!shown.lines().any(|line| line == tr("Call")));
    }

    #[test]
    fn a_refused_caller_is_allowed_by_the_user_only() {
        use chrono::{Local, TimeDelta};
        let mut app = app();
        linked(&mut app);
        let phone = app.phone.as_mut().unwrap();
        let (mine, stranger) = ("12025550199@lid", "12025550188@lid");
        let at = Local::now();
        phone.refuse(mine, at);
        phone.refuse(stranger, at + TimeDelta::minutes(1));
        let shown = texts(&mut app);
        for (end, at) in [("0199", at), ("0188", at + TimeDelta::minutes(1))] {
            let time = format!("{} {}. ", tr("At"), at.format("%H:%M"));
            let mut lines = shown.lines().skip_while(|line| !line.ends_with(end));
            assert!(lines.nth(1).unwrap().starts_with(&time), "{shown}");
        }
        assert!(app.preferences.whatsapp.callers.is_empty());
        let left = |app: &App| -> Vec<_> {
            let refused = &app.phone.as_ref().unwrap().refused;
            refused.iter().map(|r| r.caller.clone()).collect()
        };
        click(&mut app, tr("Allow"));
        assert_eq!(app.preferences.whatsapp.callers, [mine]);
        assert_eq!(left(&app), [stranger]);
        click(&mut app, tr("Ignore"));
        assert_eq!(app.preferences.whatsapp.callers, [mine]);
        assert!(left(&app).is_empty());
        assert!(!app.allow("418 555 0123"));
        assert!(app.notice.is_some());
        assert_eq!(app.preferences.whatsapp.callers.len(), 1);
    }

    #[test]
    fn an_account_that_stays_linked_can_be_forgotten_here() {
        let mut app = app();
        linked(&mut app);
        assert!(!texts(&mut app).contains(tr("Forget")));
        for choice in [tr("Cancel"), tr("Forget")] {
            app.phone.as_mut().unwrap().still_linked = true;
            assert!(texts(&mut app).contains(tr("This account is still linked.")));
            click(&mut app, choice);
            let phone = app.phone.as_ref().unwrap();
            assert!(!phone.still_linked);
            assert_eq!(phone.link.unlinking(), choice == tr("Forget"));
        }
        assert!(texts(&mut app).contains(tr("Unlinking…")));
    }

    #[test]
    fn a_refused_login_offers_another_try() {
        let mut app = app();
        linked(&mut app);
        app.preferences.whatsapp.enabled = true;
        app.connect_phone();
        assert!(!texts(&mut app).contains(tr("Try again")));
        app.phone.as_mut().unwrap().link.test_refused();
        let shown = texts(&mut app);
        let reason = "WhatsApp refused this connection. Update OSKV, then try again.";
        assert!(shown.contains(tr(reason)), "{shown}");
        click(&mut app, tr("Try again"));
        let status = app.phone.as_ref().unwrap().link.status();
        assert_eq!(status, Status::Connecting);
    }

    #[test]
    fn the_code_has_a_margin_and_square_modules() {
        let ctx = Context::default();
        let area = Rect::from_min_size(pos2(10., 10.), Vec2::splat(CODE));
        let frame = run_frame(&ctx, RawInput::default(), |ui| {
            CentralPanel::default().show(ui, |ui| paint_code(ui, area, "synthetic pairing code"));
        });
        let dark: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Rect(r) if r.fill == Color32::BLACK => Some(r.rect),
                _ => None,
            })
            .collect();
        assert!(dark.len() > 200);
        let margin = area.shrink(CODE / 40.);
        assert!(dark.iter().all(|module| margin.contains_rect(*module)));
    }
}
