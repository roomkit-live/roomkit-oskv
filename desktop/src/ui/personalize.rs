use super::*;
use eframe::egui;
use global_hotkey::hotkey::Modifiers as Mods;

pub(super) const UNAVAILABLE: &str = "Shortcut unavailable. Try another combination.";

pub(super) fn shortcut_name(key: HotKey) -> String {
    let mut parts = Vec::new();
    for (flag, label) in [
        (Mods::CONTROL, "Ctrl"),
        (
            Mods::ALT,
            if cfg!(any(target_os = "linux", target_os = "windows")) {
                "Alt"
            } else {
                "Option"
            },
        ),
        (Mods::SHIFT, tr("Shift")),
        (Mods::SUPER, "Cmd"),
    ] {
        if key.mods.contains(flag) {
            parts.push(label);
        }
    }
    let code = key.key.to_string();
    parts.push(if key.key == Code::Space {
        tr("Space")
    } else {
        code.trim_start_matches("Key").trim_start_matches("Digit")
    });
    parts.join(" + ")
}

fn shortcut(key: Key, modifiers: egui::Modifiers) -> Result<HotKey> {
    let mut mods = Mods::empty();
    mods.set(Mods::CONTROL, modifiers.ctrl);
    mods.set(Mods::SHIFT, modifiers.shift);
    mods.set(Mods::ALT, modifiers.alt);
    mods.set(Mods::SUPER, modifiers.mac_cmd);
    let key = key
        .name()
        .parse::<HotKey>()
        .map_err(|_| tr("Key unavailable."))?
        .key;
    let shortcut = HotKey::new(Some(mods), key);
    Preferences {
        shortcut,
        ..Preferences::default()
    }
    .validate()?;
    Ok(shortcut)
}

impl App {
    pub(super) fn shortcut_status(&self) -> String {
        self.hotkey.as_ref().map_or_else(
            || tr("Shortcut unavailable").into(),
            |b| shortcut_name(b.key),
        )
    }

    pub(super) fn save_personalization(&mut self) -> Result<()> {
        self.draft.instructions = self.draft.instructions.trim().to_owned();
        self.draft.validate()?;
        let key = self.draft.shortcut;
        let save = || {
            self.profile
                .as_ref()
                .map_or(Ok(()), |p| p.save_preferences(&self.draft))
        };
        // Reserve the replacement first. A conflict or disk error leaves
        // the previous global shortcut and saved settings intact.
        if self.demo()
            || self
                .hotkey
                .as_ref()
                .is_some_and(|binding| binding.key == key)
        {
            save()?;
        } else {
            let replacement = Binding::register(key, self.hotkey.as_ref());
            if replacement.is_none() && key != self.preferences.shortcut {
                return Err(UNAVAILABLE);
            }
            save()?;
            self.hotkey = replacement;
        }
        self.voice_key = platform::VoiceKey::default();
        self.preferences = self.draft.clone();
        Ok(())
    }

    pub(super) fn capture_shortcut(&mut self, ui: &Ui) {
        if !self.recording_shortcut {
            return;
        }
        if !ui.input(|i| i.focused) {
            self.recording_shortcut = false;
            return;
        }
        // Consume the chord so it cannot also edit text or activate a focused button.
        let candidate = ui.input_mut(|i| {
            let mut candidate = None;
            i.events.retain(|event| match event {
                egui::Event::Key {
                    key,
                    physical_key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } => {
                    candidate = Some(shortcut(physical_key.unwrap_or(*key), *modifiers));
                    false
                }
                egui::Event::Text(_) | egui::Event::Paste(_) => false,
                _ => true,
            });
            candidate
        });
        if let Some(result) = candidate {
            match result {
                Ok(key) => {
                    self.draft.shortcut = key;
                    self.notice = None;
                    self.recording_shortcut = false;
                }
                Err(e) => self.notice = Some(e),
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_needs_modifiers_and_round_trips() {
        assert!(shortcut(Key::A, egui::Modifiers::NONE).is_err());
        assert!(shortcut(Key::Space, egui::Modifiers::SHIFT).is_err());
        assert!(shortcut(Key::Enter, egui::Modifiers::CTRL).is_err());
        assert_eq!(
            shortcut(Key::Space, egui::Modifiers::CTRL).unwrap(),
            Preferences::default().shortcut
        );
        for key in [Key::M, Key::Num1, Key::F12, Key::Space] {
            let value = shortcut(key, egui::Modifiers::CTRL | egui::Modifiers::SHIFT).unwrap();
            assert_eq!(value.to_string().parse::<HotKey>().unwrap(), value);
        }
        assert_eq!(
            shortcut_name(Preferences::default().shortcut),
            format!("Ctrl + {}", tr("Space"))
        );
    }
}
