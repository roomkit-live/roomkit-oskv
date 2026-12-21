use super::*;

impl App {
    pub(super) fn permissions(&mut self, ui: &mut Ui) {
        mark(ui, pos2(48., 46.), 24.);
        label(
            ui,
            pos2(73., 46.),
            tr("Access to your Mac"),
            title(20.),
            INK,
        );
        icon(ui, pos2(325., 46.), Icon::Check, CYAN, 16.);
        label(
            ui,
            pos2(341., 46.),
            tr("OpenAI key detected"),
            strong(12.5),
            CYAN,
        );
        if icon_btn(
            ui,
            rect(505., 29., 34., 34.),
            tr("Back to the bar"),
            Icon::Close,
            CLEAR,
            MUTED,
        ) {
            self.navigate(Page::Bar);
            return;
        }
        card(ui, rect(37., 76., 494., 116.), 14, RAIL, LINE);
        self.permission_rows(ui, 106.);
        let hint = if self.text.is_empty() {
            tr("Enable access in macOS, then retry the command.")
        } else {
            tr("Your text is saved. Send it again after granting access.")
        };
        label(ui, pos2(38., 218.), hint, body(13.), MUTED);
    }

    fn permission_rows(&mut self, ui: &mut Ui, first: f32) {
        for (screen, granted, y, glyph, name) in [
            (
                true,
                self.access.0,
                first,
                Icon::Screen,
                tr("Screen Recording"),
            ),
            (
                false,
                self.access.1,
                first + 56.,
                Icon::Pointer,
                tr("Accessibility"),
            ),
        ] {
            if !granted {
                let row = hit(
                    ui,
                    rect(43., y - 25., 482., 50.),
                    name,
                    &format!("{} {name}", tr("Set up")),
                );
                if row.hovered() {
                    card(ui, row.rect, 9, SLATE, CLEAR);
                }
                if row.clicked() {
                    platform::request(screen);
                    self.refresh_access();
                }
            }
            icon(ui, pos2(70., y), glyph, LIGHT, 20.);
            label(ui, pos2(100., y), name, strong(14.), INK);
            if granted {
                icon(ui, pos2(435., y), Icon::Check, CYAN, 17.);
                label(ui, pos2(452., y), tr("Enabled"), strong(13.), CYAN);
            } else {
                label(ui, pos2(424., y), tr("Allow"), strong(13.), LIGHT);
                icon(ui, pos2(504., y), Icon::Arrow, LIGHT, 16.);
            }
            if screen {
                line(ui, pos2(100., y + 28.), pos2(513., y + 28.), LINE);
            }
        }
    }
}
