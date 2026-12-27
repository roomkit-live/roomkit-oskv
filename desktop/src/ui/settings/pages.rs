use super::*;
use crate::config::INSTRUCTION_LIMIT;
const LICENSE: &str = include_str!("../../../../LICENSE");
fn version() -> String {
    format!(
        "{}  ·  build {}",
        env!("CARGO_PKG_VERSION"),
        option_env!("OSKV_BUILD_NUMBER").unwrap_or("dev")
    )
}
fn system() -> String {
    let os = if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        std::env::consts::OS
    };
    let cpu = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "Apple Silicon"
    } else {
        std::env::consts::ARCH
    };
    format!("{os}  ·  {cpu}")
}
fn open_folder(dir: &std::path::Path) -> bool {
    if cfg!(target_os = "windows") {
        // Explorer exits with an error status even after opening the folder.
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        return std::process::Command::new(std::path::Path::new(&root).join("explorer.exe"))
            .arg(dir)
            .spawn()
            .is_ok();
    }
    std::process::Command::new(if cfg!(target_os = "linux") {
        "/usr/bin/xdg-open"
    } else {
        "/usr/bin/open"
    })
    .arg(dir)
    .status()
    .is_ok_and(|s| s.success())
}
fn meta() -> String {
    format!("OSKV {}\n{}", version(), system())
}
pub(super) fn switch(ui: &mut Ui, toggle: Rect, name: &str, on: bool) -> bool {
    let track = Rect::from_center_size(toggle.right_center() - vec2(40., 0.), vec2(39., 22.));
    let res = hit(ui, toggle.shrink(2.), name, name);
    ui.painter()
        .rect_filled(track, 12, if on { ACCENT } else { OUTLINE });
    ui.painter().circle_filled(
        track.center() + vec2(if on { 8.5 } else { -8.5 }, 0.),
        8.,
        if on { SELECTED } else { TEXT },
    );
    res.clicked()
}

fn open_telemetry_folder() -> Result<()> {
    let dir = crate::telemetry::directory()?;
    std::fs::create_dir_all(&dir).map_err(|_| crate::telemetry::ERROR)?;
    if open_folder(&dir) {
        Ok(())
    } else {
        Err("Cannot open telemetry folder.")
    }
}

fn site_link(ui: &mut Ui) {
    let link = block(ui, 38.);
    label(
        ui,
        link.left_center(),
        tr("Visit roomkit.live"),
        strong(13.),
        ACCENT,
    );
    icon(
        ui,
        link.left_center() + vec2(133., 0.),
        Icon::Arrow,
        ACCENT,
        16.,
    );
    if hit(
        ui,
        link.with_max_x(link.left() + 146.),
        "site",
        tr("Visit roomkit.live"),
    )
    .clicked()
    {
        ui.ctx()
            .open_url(OpenUrl::new_tab("https://www.roomkit.live/oskv/"));
    }
}

impl App {
    fn set_telemetry(&mut self, enabled: bool) -> crate::config::Result<()> {
        let Some(profile) = &self.profile else {
            return Ok(());
        };
        let recording = crate::telemetry::Recording::open(enabled, self.telemetry_config())?;
        let mut prefs = self.preferences.clone();
        prefs.telemetry = enabled;
        profile.save_preferences(&prefs)?;
        self.recording = recording;
        self.preferences = prefs;
        Ok(())
    }

    pub(super) fn general(&mut self, ui: &mut Ui) {
        if !platform::DESKTOP_CONTROL {
            self.conversation_settings(ui);
            return;
        }
        heading(
            ui,
            tr("General"),
            tr("Choose how OSKV interacts with your computer."),
        );
        self.control_rows(ui);
        self.access_rows(ui);
        if !self.demo() {
            self.diagnostics(ui);
        }
    }

    fn control_rows(&mut self, ui: &mut Ui) {
        section(ui, tr("Desktop control"));
        let [toggle, shortcut] = rows(
            ui,
            [
                (
                    tr("Review every gesture"),
                    if self.review {
                        tr("Tab to approve within 30 seconds. Esc to cancel.")
                    } else {
                        tr("Press Tab to approve sending or deleting.")
                    },
                ),
                (tr("Voice shortcut"), tr("Start or end a conversation.")),
            ],
        );
        if switch(ui, toggle, tr("Review every gesture"), self.review) {
            match self
                .profile
                .as_ref()
                .map_or(Ok(()), |p| p.set_review(!self.review))
            {
                Ok(()) => {
                    self.review = !self.review;
                    self.notice = None;
                }
                Err(e) => self.notice = Some(e),
            }
        }
        if link_row(
            ui,
            shortcut,
            tr("Change shortcut"),
            &self.shortcut_status(),
            ACCENT,
            Icon::Chevron,
        ) {
            self.navigate(Page::Personalize);
        }
    }
    fn access_rows(&mut self, ui: &mut Ui) {
        section(
            ui,
            if cfg!(target_os = "linux") {
                tr("Linux permissions")
            } else if cfg!(target_os = "windows") {
                tr("Windows permissions")
            } else {
                tr("macOS permissions")
            },
        );
        let [screen, access] = rows(ui, self.permission_details());
        for (r, screen, granted, name) in [
            (screen, true, self.access.0, tr("Screen access")),
            (access, false, self.access.1, tr("Input access")),
        ] {
            if granted {
                value(ui, r.with_max_x(r.right() - 24.), tr("Allowed"), SUCCESS);
                icon(
                    ui,
                    r.right_center() - vec2(25., 0.),
                    Icon::Check,
                    SUCCESS,
                    16.,
                );
            } else if link_row(ui, r, name, tr("Allow"), ACCENT, Icon::Arrow) && !self.demo() {
                platform::request(screen);
                self.refresh_access();
            }
        }
    }

    fn diagnostics(&mut self, ui: &mut Ui) {
        section(ui, tr("Diagnostics"));
        let [row] = rows(
            ui,
            [(
                tr("Local telemetry"),
                if self.preferences.telemetry && !self.recording.active() {
                    tr(crate::telemetry::ERROR)
                } else {
                    tr("Save timings, gestures, model usage and costs locally.")
                },
            )],
        );
        if switch(ui, row, tr("Local telemetry"), self.preferences.telemetry) {
            self.notice = self.set_telemetry(!self.preferences.telemetry).err();
        }
        let r = block(ui, 36.);
        if button(
            ui,
            r.with_max_x(r.left() + 220.),
            tr("Open telemetry folder"),
            Kind::Normal,
        ) {
            self.notice = open_telemetry_folder().err();
        }
    }

    fn permission_details(&self) -> [(&'static str, &'static str); 2] {
        let screen = permissions::permission_name(true);
        let input = permissions::permission_name(false);
        #[cfg(target_os = "linux")]
        if !self.demo() && self.access != (true, true) {
            return [
                (
                    screen,
                    tr("Select a screen and check Remember This Selection to reuse access."),
                ),
                (input, tr(platform::access_hint())),
            ];
        }
        [
            (screen, tr("See the screen during a request.")),
            (input, tr("Move the pointer, click and type.")),
        ]
    }

    fn conversation_settings(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("General"),
            tr("Ask OSKV a question by voice or keyboard."),
        );
        section(ui, tr("Conversation"));
        let [shortcut, desktop] = rows(
            ui,
            [
                (
                    tr("Voice shortcut"),
                    tr("Start or end a conversation from the bar."),
                ),
                (
                    tr("Desktop control"),
                    tr("OSKV cannot see your screen or control your desktop."),
                ),
            ],
        );
        if link_row(
            ui,
            shortcut,
            tr("Change shortcut"),
            &self.shortcut_status(),
            ACCENT,
            Icon::Chevron,
        ) {
            self.navigate(Page::Personalize);
        }
        value(ui, desktop, tr("Unavailable"), SECONDARY);
    }

    pub(super) fn key_editor(&mut self, ui: &mut Ui, p: Provider) {
        let saved = self.credentials.openai_key == Ok(true);
        let verb = if self.remove {
            tr("Delete")
        } else if saved {
            tr("Replace")
        } else {
            tr("Add")
        };
        heading(
            ui,
            &format!("{verb} {} {}", tr("the key"), p.name()),
            if self.remove {
                tr("The key will be removed from the system keychain.")
            } else if self.demo() {
                tr("Local demo. Use a placeholder.")
            } else {
                tr("An account with access to the selected model is required.")
            },
        );
        if self.remove {
            return;
        }
        section(ui, tr("API key"));
        let r = block(ui, 46.);
        if !self.demo() {
            key_link(
                ui,
                r.right_top() - vec2(0., 21.),
                "https://platform.openai.com/api-keys",
            );
        }
        card(ui, r, 7, SOFT, OUTLINE);
        let id = Id::unique("secret");
        let response = ui.place(
            r.shrink2(vec2(13., 4.)),
            TextEdit::singleline(&mut *self.secret)
                .id(id)
                .password(true)
                .hint_text(RichText::new(tr("Paste your API key")).font(body(14.)))
                .desired_width(f32::INFINITY)
                .align(Align2::LEFT_CENTER)
                .font(body(14.))
                .char_limit(1024)
                .frame(FIELD),
        );
        if let Some(mut state) = text_edit::TextEditState::load(ui.ctx(), id) {
            state.clear_undoer();
            state.store(ui.ctx(), id);
        }
        if response.has_focus() {
            focus_ring(ui, r);
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.save_key(p);
            return;
        }
        if saved {
            ui.add_space(26.);
            let b = block(ui, 36.);
            if button(
                ui,
                b.with_max_x(b.left() + 150.),
                tr("Remove key"),
                Kind::Danger,
            ) {
                self.secret = Secret::default();
                self.remove = true;
                self.notice = None;
            }
        }
    }
    pub(super) fn save_key(&mut self, p: Provider) {
        let result = match (self.remove, self.demo()) {
            (true, true) => Ok(()),
            (true, false) => p.remove(),
            (false, true) => crate::config::validate(self.secret.trim()),
            (false, false) => p.save(self.secret.trim()),
        };
        match result {
            Ok(()) => {
                self.credentials.openai_key = Ok(!self.remove);
                self.navigate(Page::Keys);
            }
            Err(e) => self.notice = Some(e),
        }
    }
    pub(super) fn personalization(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Personalization"),
            tr("Customize your voice shortcut and OSKV responses."),
        );
        section(ui, tr("Conversation"));
        let key = personalize::shortcut_name(self.draft.shortcut);
        let [r] = rows(
            ui,
            [(
                tr("Voice shortcut"),
                if self.recording_shortcut {
                    tr("Press a key combination.")
                } else {
                    &key
                },
            )],
        );
        let end = r.right_center() - vec2(16., 0.);
        if button(
            ui,
            Rect::from_center_size(end - vec2(145., 0.), vec2(99., 34.)),
            tr("Default"),
            Kind::Normal,
        ) {
            self.draft.shortcut = Preferences::default().shortcut;
            self.recording_shortcut = false;
            self.notice = None;
        }
        if button(
            ui,
            Rect::from_center_size(end - vec2(43., 0.), vec2(86., 34.)),
            if self.recording_shortcut {
                tr("Stop")
            } else {
                tr("Edit")
            },
            Kind::Normal,
        ) {
            self.recording_shortcut = !self.recording_shortcut;
            self.notice = None;
        }
        section(ui, tr("Custom instructions"));
        let note = block(ui, 28.);
        label(
            ui,
            note.left_top() + vec2(0., 7.),
            tr("Included in requests to the selected provider. Avoid sensitive information."),
            body(12.5),
            SECONDARY,
        );
        multiline(
            ui,
            &mut self.draft.instructions,
            tr("For example, use short sentences and answer in English."),
            INSTRUCTION_LIMIT,
            "instructions",
            148.,
        );
    }
    pub(super) fn report(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("Feedback"),
            tr("Prepare feedback to share with the RoomKit team."),
        );
        section(ui, tr("Your experience"));
        if multiline(
            ui,
            &mut self.feedback,
            tr("What did you try? What did you expect?"),
            2000,
            "feedback",
            188.,
        ) {
            self.copied = false;
        }
        let r = block(ui, 36.);
        if button(
            ui,
            r.with_max_x(r.left() + 166.),
            if self.copied {
                tr("Feedback copied")
            } else {
                tr("Copy feedback")
            },
            Kind::Normal,
        ) {
            ui.ctx()
                .copy_text(format!("{}\n\n{}", meta(), self.feedback.trim()));
            self.copied = true;
        }
        let note = block(ui, 46.);
        label(
            ui,
            note.left_center(),
            tr("Only your text and version details are copied."),
            body(12.5),
            SECONDARY,
        );
    }
    pub(super) fn about(&mut self, ui: &mut Ui) {
        heading(
            ui,
            tr("About"),
            if platform::DESKTOP_CONTROL {
                tr("Use OSKV to control your computer by voice or keyboard.")
            } else {
                tr("Ask OSKV a question by voice or keyboard.")
            },
        );
        section(ui, tr("OSKV by RoomKit"));
        let [v, sys] = rows(
            ui,
            [
                ("Version", tr("Installed app version")),
                (tr("Environment"), tr("System and architecture")),
            ],
        );
        value(ui, v, &version(), TEXT);
        value(ui, sys, &system(), SECONDARY);
        ui.add_space(16.);
        self.version_actions(ui);
        ui.add_space(14.);
        site_link(ui);
        ui.add_space(18.);
        self.license(ui);
    }

    fn version_actions(&mut self, ui: &mut Ui) {
        let copy = block(ui, 36.);
        if button(
            ui,
            copy.with_max_x(copy.left() + 234.),
            if self.copied {
                tr("Details copied")
            } else {
                tr("Copy version details")
            },
            Kind::Normal,
        ) {
            ui.ctx().copy_text(meta());
            self.copied = true;
        }
        if button(
            ui,
            copy.with_min_x(copy.left() + 246.)
                .with_max_x(copy.left() + 438.),
            tr("View releases"),
            Kind::Normal,
        ) {
            ui.ctx().open_url(OpenUrl::new_tab(
                "https://github.com/roomkit-live/roomkit-oskv/releases",
            ));
        }
    }

    fn license(&mut self, ui: &mut Ui) {
        let r = block(ui, 46.);
        card(ui, r, 8, SOFT, BORDER);
        let title = tr("MIT License  ·  © 2026 Sylvain Boily");
        if hit(ui, r, "license", title).clicked() {
            self.settings.license_open = !self.settings.license_open;
            ui.scroll_to_rect(r, Some(Align::Min));
        }
        icon(
            ui,
            r.left_center() + vec2(21., 0.),
            if self.settings.license_open {
                Icon::Down
            } else {
                Icon::Chevron
            },
            TEXT,
            14.,
        );
        label(
            ui,
            r.left_center() + vec2(37., 0.),
            title,
            strong(13.),
            TEXT,
        );
        if self.settings.license_open {
            Frame::NONE.inner_margin(16).show(ui, |ui| {
                ui.add(
                    Label::new(
                        RichText::new(LICENSE.trim())
                            .color(SECONDARY)
                            .font(body(13.)),
                    )
                    .wrap()
                    .selectable(true),
                );
            });
        }
    }
}
