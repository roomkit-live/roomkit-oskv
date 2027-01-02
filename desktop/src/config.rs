//! Secrets never enter the preferences file, CLI arguments or diagnostics.
mod agents;
mod connections;
mod store;
mod whatsapp;
use crate::cause::logged;
pub use connections::{Connection, ConnectionId, Preset, REPLY_CHOICES, validate_compatible_model};
use directories::ProjectDirs;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use keyring::{Entry, Error};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    path::PathBuf,
};
pub use store::Damaged;
pub use whatsapp::{WhatsApp, dialable, masked};
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, &'static str>;
/// Another process holds the profile.
pub const ALREADY_OPEN: &str = "OSKV is already open.";
pub type Secret = Zeroizing<String>;
const SERVICE: &str = "live.roomkit.oskv";
pub const VAULT_ERROR: &str =
    "Cannot access the system keychain. Unlock it or check its permissions, then try again.";
const FILE_ERROR: &str = "Cannot save preferences.";

/// A settings file of its own, for `secrets.rs`.
pub fn read_file<T: serde::de::DeserializeOwned>(
    dir: &std::path::Path,
    name: &str,
) -> Result<Option<T>> {
    store::read(dir, name).map_err(|()| store::UNREADABLE)
}
pub use store::write as write_file;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    OpenAI,
}
impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAI => "OpenAI",
        }
    }
    // The name of the keychain entry. Renaming it would lose saved keys.
    fn account(self) -> &'static str {
        match self {
            Self::OpenAI => "OPENAI_API_KEY",
        }
    }
    fn entry(self) -> Result<Entry> {
        Entry::new(SERVICE, self.account()).map_err(logged("keychain · open", VAULT_ERROR))
    }
    pub fn saved(self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        return present(SERVICE, self.account());
        #[cfg(not(target_os = "macos"))]
        Ok(read(&self.entry()?)?.is_some())
    }
    pub fn load(self) -> Result<Secret> {
        let key = read(&self.entry()?)?.ok_or("Add your OpenAI key in Settings.")?;
        validate(&key)?;
        Ok(key)
    }
    pub fn save(self, value: &str) -> Result<()> {
        validate(value)?;
        self.entry()?
            .set_password(value)
            .map_err(logged("keychain · save", VAULT_ERROR))
    }
    pub fn remove(self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(logged("keychain · remove", VAULT_ERROR)(error)),
        }
    }
}

// Match keyring's user keychain. Request only the status of the query, never
// password data or a prompt for permission to decrypt it during startup.
#[cfg(target_os = "macos")]
fn present(service: &str, account: &str) -> Result<bool> {
    use security_framework::{
        item::{ItemClass, ItemSearchOptions},
        os::macos::keychain::{SecKeychain, SecPreferencesDomain},
    };
    let login = SecKeychain::default_for_domain(SecPreferencesDomain::User)
        .map_err(logged("keychain · open", VAULT_ERROR))?;
    match ItemSearchOptions::new()
        .keychains(&[login])
        .class(ItemClass::generic_password())
        .service(service)
        .account(account)
        .skip_authenticated_items(true)
        .search()
    {
        Ok(_) => Ok(true),
        Err(e) if e.code() == -25300 => Ok(false), // errSecItemNotFound
        Err(e) => Err(logged("keychain · search", VAULT_ERROR)(e)),
    }
}
pub fn validate(value: &str) -> Result<()> {
    if !(8..=1024).contains(&value.len()) || !value.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Check the key. Paste the value alone, without spaces.");
    }
    Ok(())
}
fn read(entry: &Entry) -> Result<Option<Secret>> {
    match entry.get_password() {
        Ok(value) => Ok(Some(Zeroizing::new(value))),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(logged("keychain · read", VAULT_ERROR)(error)),
    }
}

// Model IDs can appear in settings and diagnostics. Reject credentials and URLs.
fn looks_like_key(text: &str) -> bool {
    text.to_ascii_lowercase().starts_with("sk-") || text.starts_with("AIza")
}

pub fn validate_model(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || looks_like_key(id)
        || id.contains("://")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return Err("Enter a model ID. Keep the API key in the key field.");
    }
    Ok(())
}

/// A request to RoomKit. The adapter decides what the selected model accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    #[default]
    Low,
    Medium,
    High,
    Auto,
}

impl Effort {
    pub fn request(self) -> Option<String> {
        Some(
            match self {
                Self::Low => "low",
                Self::Medium => "medium",
                Self::High => "high",
                Self::Auto => return None,
            }
            .to_owned(),
        )
    }
    fn is_low(&self) -> bool {
        *self == Self::Low
    }
}

pub const INSTRUCTION_LIMIT: usize = 1500;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connections {
    // Keep the on-disk key used by existing manual connections.
    #[serde(rename = "compatible")]
    pub profiles: Vec<Connection>,
    pub active: Option<ConnectionId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    #[serde(serialize_with = "write_shortcut")]
    pub shortcut: HotKey,
    pub instructions: String,
    pub model: String,
    pub effort: Effort,
    pub telemetry: bool,
    /// The `finish` variant of docs/benchmark.md: the model can mark a gesture
    /// as its last. No setting shows it. Like `plan`, it is only written to the
    /// file when it differs from the default.
    #[serde(skip_serializing_if = "is_on")]
    pub finish: bool,
    /// The most steps of a plan, 0 for none. No setting shows it either.
    #[serde(skip_serializing_if = "is_default_plan")]
    pub plan: u8,
    /// `finish` and `plan` apply to spoken commands too. Turned on in the
    /// experimental settings.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub quick_voice: bool,
    /// The model can keep what it reads on a screen for the next steps of the
    /// same command. Turned on in the experimental settings.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub memo: bool,
    /// Work on the screen of the active window instead of the main one only.
    /// Its images then go to the provider. Turned on in the experimental
    /// settings, on Windows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub follow_window: bool,
    #[serde(skip_serializing_if = "WhatsApp::is_unused")]
    pub whatsapp: WhatsApp,
    /// Turned on in the experimental settings. Off, `oskv mcp` refuses every
    /// request of an agent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mcp: bool,
    // Older OSKV builds rewrite preferences.json and drop fields they
    // don't know. Read the original inline format but save profiles separately.
    #[serde(flatten, skip_serializing)]
    pub connections: Connections,
    #[serde(flatten)]
    pub(crate) extra: serde_json::Map<String, serde_json::Value>,
}
// OSKV 0.4.0 and older read `super` for Cmd. They report the whole file as
// damaged when they find the `meta` that global-hotkey now writes.
fn write_shortcut<S: serde::Serializer>(
    key: &HotKey,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    serializer.serialize_str(&key.to_string().replace("meta+", "super+"))
}
const PLAN: u8 = 3;
fn is_on(option: &bool) -> bool {
    *option
}
fn is_default_plan(steps: &u8) -> bool {
    *steps == PLAN
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            shortcut: HotKey::new(Some(Modifiers::CONTROL), Code::Space),
            instructions: String::new(),
            model: crate::providers::DEFAULT_MODEL.into(),
            effort: Effort::default(),
            telemetry: false,
            finish: true,
            plan: PLAN,
            quick_voice: false,
            memo: false,
            follow_window: false,
            whatsapp: WhatsApp::default(),
            mcp: false,
            connections: Connections::default(),
            extra: Default::default(),
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<()> {
        self.validate_general()?;
        self.validate_connections()
    }
    fn validate_general(&self) -> Result<()> {
        validate_model(&self.model)?;
        let mods = self.shortcut.mods;
        if !mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META)
            || mods == Modifiers::META
        {
            return Err(if cfg!(any(target_os = "linux", target_os = "windows")) {
                "Add Ctrl or Alt."
            } else {
                "Add Ctrl or Option, or combine Cmd and Shift."
            });
        }
        let key = self.shortcut.key.to_string();
        if !(key == "Space"
            || key.starts_with("Key")
            || key.starts_with("Digit")
            || key
                .strip_prefix('F')
                .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=12).contains(&n))))
        {
            return Err("Use Space, a letter, a digit or F1 to F12.");
        }
        if self.instructions.chars().count() > INSTRUCTION_LIMIT {
            return Err("Instructions are too long.");
        }
        self.whatsapp.validate()
    }
}

pub struct Profile {
    dir: PathBuf,
    _instance: File,
}
impl Profile {
    pub fn directory() -> Result<PathBuf> {
        ProjectDirs::from("live", "RoomKit", "OSKV")
            .map(|dirs| dirs.config_dir().to_owned())
            .ok_or(FILE_ERROR)
    }
    pub fn saved_preferences() -> Result<Preferences> {
        Preferences::read(&Self::directory()?).map_err(|_| store::UNREADABLE)
    }
    pub fn open() -> Result<Self> {
        Self::open_in(Self::directory()?)
    }
    pub fn open_in(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir).map_err(logged("settings folder", FILE_ERROR))?;
        let file = File::create(dir.join("session.lock"))
            .map_err(logged("settings · session.lock", FILE_ERROR))?;
        fs2::FileExt::try_lock_exclusive(&file).map_err(|_| ALREADY_OPEN)?;
        Ok(Self {
            dir,
            _instance: file,
        })
    }
    pub fn preferences(&self) -> std::result::Result<Preferences, Damaged> {
        Preferences::read(&self.dir)
    }
    pub fn set_aside(&self, damaged: &Damaged) -> Result<()> {
        damaged.set_aside(&self.dir)
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
    pub fn save_preferences(&self, preferences: &Preferences) -> Result<()> {
        preferences.write(&self.dir)
    }
    pub fn save_connections(&self, preferences: &Preferences) -> Result<()> {
        preferences.write_connections(&self.dir)
    }
    pub fn review(&self) -> bool {
        // A missing or corrupt file always selects explicit approval.
        fs::read(self.dir.join("review")).as_deref().ok() != Some(b"automatic")
    }
    pub fn set_review(&self, review: bool) -> Result<()> {
        fs::write(
            self.dir.join("review"),
            if review { "manual" } else { "automatic" },
        )
        .map_err(logged("settings · review", FILE_ERROR))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_roundtrip_without_touching_review_or_credentials() {
        let dir = std::env::temp_dir().join(format!("oskv-prefs-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(Preferences::read(&dir).unwrap(), Preferences::default());
        let mut prefs = Preferences {
            shortcut: "control+shift+KeyM".parse().unwrap(),
            model: "another-model".into(),
            effort: Effort::High,
            telemetry: true,
            instructions: "Be brief.\nUse an informal tone.".into(),
            whatsapp: WhatsApp {
                opted_in: true,
                enabled: true,
                account: Some("14185550100".into()),
                callers: vec!["+14185550123".into(), "12025550199@lid".into()],
            },
            mcp: true,
            ..Preferences::default()
        };
        prefs.write(&dir).unwrap();
        assert_eq!(Preferences::read(&dir).unwrap(), prefs);
        prefs.instructions.clear();
        prefs.write(&dir).unwrap();
        assert_eq!(Preferences::read(&dir).unwrap(), prefs);
        prefs.shortcut = "space".parse().unwrap();
        assert!(prefs.write(&dir).is_err());
        assert_ne!(Preferences::read(&dir).unwrap(), prefs);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_shortcut_with_cmd_stays_readable_by_older_builds() {
        let file = serde_json::json!({ "shortcut": "shift+super+KeyM" });
        let prefs: Preferences = serde_json::from_value(file.clone()).unwrap();
        assert_eq!(prefs.shortcut.mods, Modifiers::SHIFT | Modifiers::META);
        assert_eq!(prefs.validate(), Ok(()));
        let saved = serde_json::to_value(&prefs).unwrap();
        assert_eq!(saved["shortcut"], file["shortcut"]);
    }
    #[test]
    fn the_planner_variants_are_on_unless_the_file_says_otherwise() {
        let on = serde_json::to_value(Preferences::default()).unwrap();
        for name in ["finish", "plan", "quick_voice", "memo"] {
            assert!(on.get(name).is_none(), "{name}");
        }
        let old: Preferences = serde_json::from_str(r#"{"instructions":"Concise"}"#).unwrap();
        assert!(old.finish && old.plan == 3 && !old.quick_voice && !old.memo);
        // A value that differs from the default survives the next save.
        let file = serde_json::json!({
            "finish": false, "plan": 0, "quick_voice": true, "memo": true
        });
        let off: Preferences = serde_json::from_value(file.clone()).unwrap();
        assert!(!off.finish && off.plan == 0 && off.quick_voice && off.memo);
        let saved = serde_json::to_value(&off).unwrap();
        for name in ["finish", "plan", "quick_voice", "memo"] {
            assert_eq!(saved[name], file[name], "{name}");
        }
    }
    #[test]
    fn older_preferences_default_to_the_same_model_and_reject_keys_in_model_ids() {
        let old: Preferences = serde_json::from_str(r#"{"instructions":"Concise"}"#).unwrap();
        assert_eq!(old.model, crate::providers::DEFAULT_MODEL);
        assert_eq!(old.instructions, "Concise");
        assert!(!old.telemetry);
        for id in ["", "sk-private", "https://host", "wrong model", "a\nb"] {
            assert!(validate_model(id).is_err());
        }
        assert!(validate_model("ft:my.model-1:org:version_2").is_ok());
    }

    #[test]
    fn reject_header_injection_and_empty_keys() {
        for value in ["", "   ", "sk-secret\r\nX:1", "sk-foo bar", "private🔑"] {
            assert!(validate(value).is_err())
        }
        assert!(validate("demo-key-0123").is_ok());
    }
    #[test]
    #[ignore = "uses an ephemeral entry in the local system keychain"]
    fn temporary_credential_round_trip() {
        let service = format!("{SERVICE}.test.{}", std::process::id());
        let entry = Entry::new(&service, "fixture").unwrap();
        assert!(read(&entry).unwrap().is_none());
        #[cfg(target_os = "macos")]
        assert!(!present(&service, "fixture").unwrap());
        entry.set_password("example-01").unwrap();
        entry.set_password("example-02").unwrap();
        #[cfg(target_os = "macos")]
        {
            assert!(present(&service, "fixture").unwrap());
            assert!(!present(&service, "other").unwrap());
        }
        let saved = read(&entry).unwrap().unwrap();
        entry.delete_credential().unwrap();
        #[cfg(target_os = "macos")]
        assert!(!present(&service, "fixture").unwrap());
        assert_eq!(saved.as_str(), "example-02");
        assert!(read(&entry).unwrap().is_none());
    }
}
