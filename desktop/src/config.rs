//! Secrets never enter the preferences file, CLI arguments or diagnostics.
mod compatible;
pub use compatible::{Compatible, ConnectionId, validate_compatible_model};
use directories::ProjectDirs;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use keyring::{Entry, Error};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, File},
    path::PathBuf,
};
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, &'static str>;
pub type Secret = Zeroizing<String>;
const SERVICE: &str = "live.roomkit.oskv";
const VAULT_ERROR: &str = "Cannot access Keychain. Check permissions.";
const FILE_ERROR: &str = "Cannot save preferences.";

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
    fn var(self) -> &'static str {
        match self {
            Self::OpenAI => "OPENAI_API_KEY",
        }
    }
    fn entry(self) -> Result<Entry> {
        Entry::new(SERVICE, self.var()).map_err(|_| VAULT_ERROR)
    }
    pub fn saved(self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        return present(SERVICE, self.var());
        #[cfg(not(target_os = "macos"))]
        Ok(read(&self.entry()?)?.is_some())
    }
    pub fn environment(self) -> bool {
        env::var(self.var()).is_ok_and(|v| !v.trim().is_empty())
    }
    pub fn load(self) -> Result<Secret> {
        let key = read(&self.entry()?)?
            .or_else(|| env::var(self.var()).ok().map(Zeroizing::new))
            .ok_or("Add your OpenAI key in Settings.")?;
        validate(&key)?;
        Ok(key)
    }
    pub fn save(self, value: &str) -> Result<()> {
        validate(value)?;
        self.entry()?.set_password(value).map_err(|_| VAULT_ERROR)
    }
    pub fn remove(self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(_) => Err(VAULT_ERROR),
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
    let login =
        SecKeychain::default_for_domain(SecPreferencesDomain::User).map_err(|_| VAULT_ERROR)?;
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
        Err(_) => Err(VAULT_ERROR),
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
        Err(_) => Err(VAULT_ERROR),
    }
}

// Model IDs can appear in settings and diagnostics. Reject credentials and URLs.
pub fn validate_model(id: &str) -> Result<()> {
    if id.is_empty()
        || id.len() > 128
        || id.to_ascii_lowercase().starts_with("sk-")
        || id.contains("://")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return Err("Enter a model ID. Keep the API key in the key field.");
    }
    Ok(())
}

pub const INSTRUCTION_LIMIT: usize = 1500;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Connections {
    pub compatible: Vec<Compatible>,
    pub active: Option<ConnectionId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub shortcut: HotKey,
    pub instructions: String,
    pub model: String,
    pub telemetry: bool,
    // Older OSKV builds rewrite preferences.json and drop fields they
    // don't know. Read the original inline format but save profiles separately.
    #[serde(flatten, skip_serializing)]
    pub connections: Connections,
    #[serde(flatten)]
    pub(crate) extra: serde_json::Map<String, serde_json::Value>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            shortcut: HotKey::new(Some(Modifiers::CONTROL), Code::Space),
            instructions: String::new(),
            model: crate::providers::DEFAULT_MODEL.into(),
            telemetry: false,
            connections: Connections::default(),
            extra: Default::default(),
        }
    }
}
impl Preferences {
    pub fn validate(&self) -> Result<()> {
        validate_model(&self.model)?;
        self.validate_connections()?;
        let mods = self.shortcut.mods;
        if !mods.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER)
            || mods == Modifiers::SUPER
        {
            return Err(if cfg!(target_os = "linux") {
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
        Ok(())
    }

    fn read(dir: &std::path::Path) -> Result<Self> {
        let mut prefs: Self = read_settings(dir, "preferences.json")?.unwrap_or_default();
        if let Some(connections) = read_settings(dir, "providers.json")? {
            prefs.connections = connections;
        }
        prefs.validate()?;
        Ok(prefs)
    }

    fn write(&self, dir: &std::path::Path) -> Result<()> {
        self.validate()?;
        if !self.connections.compatible.is_empty() && !dir.join("providers.json").exists() {
            write_settings(dir, "providers.json", &self.connections)?;
        }
        write_settings(dir, "preferences.json", self)
    }
}

fn read_settings<T: serde::de::DeserializeOwned>(
    dir: &std::path::Path,
    name: &str,
) -> Result<Option<T>> {
    match fs::read(dir.join(name)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| "Invalid preferences."),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("Cannot read preferences."),
    }
}

fn write_settings(dir: &std::path::Path, name: &str, settings: &impl Serialize) -> Result<()> {
    let tmp = dir.join(name).with_extension("tmp");
    let bytes = serde_json::to_vec(settings).map_err(|_| FILE_ERROR)?;
    let mut options = File::options();
    options.write(true).truncate(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp).map_err(|_| FILE_ERROR)?;
    std::io::Write::write_all(&mut file, &bytes).map_err(|_| FILE_ERROR)?;
    file.sync_all().map_err(|_| FILE_ERROR)?;
    fs::rename(tmp, dir.join(name)).map_err(|_| FILE_ERROR)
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
        Preferences::read(&Self::directory()?)
    }
    pub fn open() -> Result<Self> {
        let dir = Self::directory()?;
        fs::create_dir_all(&dir).map_err(|_| FILE_ERROR)?;
        let file = File::create(dir.join("session.lock")).map_err(|_| FILE_ERROR)?;
        fs2::FileExt::try_lock_exclusive(&file).map_err(|_| "OSKV is already open.")?;
        Ok(Self {
            dir,
            _instance: file,
        })
    }
    pub fn preferences(&self) -> Result<Preferences> {
        Preferences::read(&self.dir)
    }
    pub fn save_preferences(&self, preferences: &Preferences) -> Result<()> {
        preferences.write(&self.dir)
    }
    pub fn save_connections(&self, preferences: &Preferences) -> Result<()> {
        preferences.validate()?;
        write_settings(&self.dir, "providers.json", &preferences.connections)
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
        .map_err(|_| FILE_ERROR)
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
            telemetry: true,
            instructions: "Be brief.\nUse an informal tone.".into(),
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
