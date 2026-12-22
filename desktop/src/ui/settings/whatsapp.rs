//! Link a WhatsApp account and choose the phones that can call it.
use super::pages::switch;
use super::*;
use crate::{
    config::{WhatsApp, dialable, masked},
    whatsapp::Status,
};

const CODE: f32 = 232.;
const ROW: f32 = 54.;

fn paragraph(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(Label::new(RichText::new(text).font(body(13.)).color(color)).wrap());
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
        heading(
            ui,
            "WhatsApp",
            if platform::DESKTOP_CONTROL {
                tr("Call OSKV with video to see this screen and speak your requests.")
            } else {
                tr("Call OSKV with video to speak your requests.")
            },
        );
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
            tr(
                "OSKV connects as an unofficial linked device. WhatsApp can suspend accounts that use one.",
            ),
            WARNING,
        );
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
        let unlinking = self.phone.as_ref().is_some_and(|p| p.link.unlinking());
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
        let right = device.right_center() - vec2(20., 17.);
        let last = rect(right.x - 96., right.y, 96., 34.);
        if !self.settings.unlink {
            if !unlinking && button(ui, last, tr("Unlink"), Kind::Normal) {
                self.settings.unlink = true;
            }
            return;
        }
        let first = last.translate(vec2(-104., 0.));
        if button(ui, first, tr("Cancel"), Kind::Normal) {
            self.settings.unlink = false;
        }
        if button(ui, last, tr("Unlink"), Kind::Danger) {
            self.settings.unlink = false;
            if let Some(phone) = &mut self.phone {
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
        self.refused_row(ui);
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
                .id(Id::new("whatsapp_number"))
                .hint_text(tr(
                    "Number with its country code, for example +1 418 555 0123",
                ))
                .desired_width(f32::INFINITY)
                .vertical_align(Align::Center)
                .font(body(14.))
                .char_limit(32)
                .frame(false),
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
    // user can tell whether this call was theirs.
    fn refused_row(&mut self, ui: &mut Ui) {
        let Some(caller) = self.phone.as_ref().and_then(|p| p.refused.clone()) else {
            return;
        };
        let title = format!("{} {}", tr("Unanswered call from"), masked(&caller));
        let [r] = rows(
            ui,
            [(
                title.as_str(),
                tr("Allow it only if you called just now from your own phone."),
            )],
        );
        let p = r.right_center() - vec2(220., 17.);
        if button(ui, rect(p.x, p.y, 96., 34.), tr("Ignore"), Kind::Normal) {
            self.forget_refused();
        }
        if button(
            ui,
            rect(p.x + 104., p.y, 96., 34.),
            tr("Allow"),
            Kind::Primary,
        ) && self.allow(&caller)
        {
            self.forget_refused();
        }
    }

    fn forget_refused(&mut self) {
        if let Some(phone) = &mut self.phone {
            phone.refused = None;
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

    fn change_whatsapp(&mut self, settings: WhatsApp) {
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

    fn texts(app: &mut App) -> String {
        let ctx = Context::default();
        setup(&ctx);
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(690., 1200.))),
            ..Default::default()
        };
        let frame = ctx.run(input, |ctx| {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| app.whatsapp_settings(ui));
        });
        let text = |shape: &epaint::ClippedShape| match &shape.shape {
            Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        };
        let all: Vec<_> = frame.shapes.iter().filter_map(text).collect();
        all.join("\n")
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
        app.phone.as_mut().unwrap().refused = Some("12025550199@lid".into());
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
        let mut app = app();
        let caller = "12025550199@lid";
        app.phone.as_mut().unwrap().refused = Some(caller.into());
        assert!(app.preferences.whatsapp.callers.is_empty());
        assert!(app.allow(caller));
        assert_eq!(app.preferences.whatsapp.callers, [caller]);
        assert!(!app.allow("418 555 0123"));
        assert!(app.notice.is_some());
        assert_eq!(app.preferences.whatsapp.callers.len(), 1);
    }

    #[test]
    fn the_code_has_a_margin_and_square_modules() {
        let ctx = Context::default();
        let area = Rect::from_min_size(pos2(10., 10.), Vec2::splat(CODE));
        let frame = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| paint_code(ui, area, "synthetic pairing code"));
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
