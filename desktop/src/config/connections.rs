//! Named connections. Only manual connections can choose an arbitrary server.
use super::{Entry, Error, Preferences, Result, SERVICE, Secret, VAULT_ERROR, read, validate};
use crate::cause::logged;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::{Host, Url};
pub use uuid::Uuid as ConnectionId;

const BAD_URL: &str =
    "Enter an HTTPS base URL without credentials, query or fragment. HTTP is local only.";
const MISSING: &str = "Add a token for the selected provider.";
const UNKNOWN: &str = "Unknown provider. Check Settings.";

/// The most tokens of a reply, with the reasoning before it. It is a ceiling: a
/// request costs what the model writes, and the planner stops it after a time.
const REPLY_TOKENS: u32 = 16_000;
/// Another server can have a small context, and refuse a request that reserves
/// too much of it.
const SERVER_REPLY_TOKENS: u32 = 1024;
/// What the settings offer.
pub const REPLY_CHOICES: [u32; 4] = [1024, 4096, 8192, REPLY_TOKENS];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Anthropic,
    Google,
    OpenRouter,
}

impl Preset {
    pub const ALL: [Self; 3] = [Self::Anthropic, Self::Google, Self::OpenRouter];

    pub fn connection(self) -> Connection {
        let (name, url) = match self {
            Self::Anthropic => ("Anthropic", "https://api.anthropic.com"),
            Self::Google => ("Google", "https://generativelanguage.googleapis.com/v1beta"),
            Self::OpenRouter => ("OpenRouter", "https://openrouter.ai/api/v1"),
        };
        Connection {
            preset: Some(self),
            name: name.into(),
            url: url.into(),
            ..Default::default()
        }
    }
}

// Chat Completions accepts routed IDs. Native APIs use a single model ID.
pub fn validate_compatible_model(id: &str) -> Result<()> {
    if id.len() > 256
        || id.contains("://")
        || id.split('/').any(|s| {
            matches!(s, "" | "." | "..")
                || super::looks_like_key(s)
                || !s
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-~+@".contains(&b))
        })
    {
        return Err("Enter a model ID. Keep the API key in the key field.");
    }
    Ok(())
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Connection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<Preset>,
    pub id: ConnectionId,
    pub name: String,
    pub url: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "super::Effort::is_low")]
    pub effort: super::Effort,
    /// The choice of the user, if any. Read it with [`Self::reply_tokens`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longest_reply: Option<u32>,
}

impl Connection {
    /// Whether the user can choose the longest reply. Every model of Anthropic
    /// and Google has room for the usual one. A model of OpenRouter or of another
    /// server may not.
    pub fn chooses_reply(&self) -> bool {
        matches!(self.preset, None | Some(Preset::OpenRouter))
    }
    fn usual_reply(&self) -> u32 {
        match self.preset {
            Some(_) => REPLY_TOKENS,
            None => SERVER_REPLY_TOKENS,
        }
    }
    pub fn reply_tokens(&self) -> u32 {
        // The file can hold any number.
        self.longest_reply
            .filter(|_| self.chooses_reply())
            .map_or(self.usual_reply(), |tokens| tokens.clamp(256, 128_000))
    }
    pub fn set_reply_tokens(&mut self, tokens: u32) {
        self.longest_reply = (tokens != self.usual_reply()).then_some(tokens);
    }

    pub fn endpoint(&self) -> Result<String> {
        if let Some(preset) = self.preset {
            let fixed = preset.connection();
            if self.name != fixed.name || self.url != fixed.url {
                return Err(UNKNOWN);
            }
            return Ok(fixed.url);
        }
        let raw = self.url.trim();
        let (_, address) = raw.split_once("://").ok_or(BAD_URL)?;
        let authority = address.split('/').next().unwrap_or_default();
        if authority.is_empty() || authority.contains('@') {
            return Err(BAD_URL);
        }
        let url = Url::parse(raw).map_err(|_| BAD_URL)?;
        let local = match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            Some(Host::Domain(host)) => host == "localhost",
            None => return Err(BAD_URL),
        };
        if !(url.scheme() == "https" || (url.scheme() == "http" && local))
            || raw.contains('\\')
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
            || url.query().is_some()
            || raw.len() > 2048
            || url.path().split('/').any(super::looks_like_key)
        {
            return Err(BAD_URL);
        }
        let endpoint = url.as_str().trim_end_matches('/');
        if endpoint.ends_with("/chat/completions")
            || endpoint.ends_with("/models")
            || endpoint.ends_with("/responses")
        {
            return Err("Enter the API base URL, without the request path.");
        }
        Ok(endpoint.into())
    }

    fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 40
            || self.name.chars().any(char::is_control)
            || super::looks_like_key(&self.name)
        {
            return Err("Enter a provider name.");
        }
        self.endpoint()?;
        self.validate_model(&self.model)
    }

    pub fn validate_model(&self, model: &str) -> Result<()> {
        validate_compatible_model(model)?;
        match self.preset {
            Some(Preset::Anthropic | Preset::Google) => super::validate_model(model),
            _ => Ok(()),
        }
    }

    // Changing the endpoint cannot reuse credentials, including after a manual
    // preferences edit. Separate profiles can use the same server.
    fn account(&self) -> Result<String> {
        let digest = Sha256::digest(self.endpoint()?.as_bytes());
        let namespace = if self.preset.is_some() {
            self.name.as_str()
        } else {
            "compatible"
        };
        Ok(format!("{namespace}-{}-{}", self.id, hex::encode(digest)))
    }
    fn entry(&self) -> Result<Entry> {
        Entry::new(SERVICE, &self.account()?).map_err(logged("keychain · open", VAULT_ERROR))
    }
    pub fn saved(&self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        return super::present(SERVICE, &self.account()?);
        #[cfg(not(target_os = "macos"))]
        Ok(read(&self.entry()?)?.is_some())
    }
    pub fn load(&self) -> Result<Secret> {
        let token = read(&self.entry()?)?.ok_or(MISSING)?;
        validate(&token)?;
        Ok(token)
    }
    pub fn remove(&self) -> Result<()> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(logged("keychain · remove", VAULT_ERROR)(error)),
        }
    }
    pub fn store(&self, token: &str) -> Result<()> {
        validate(token)?;
        self.entry()?
            .set_password(token)
            .map_err(logged("keychain · save", VAULT_ERROR))
    }

    pub fn can_reuse(&self, saved: &Self) -> bool {
        self.id == saved.id
            && self.preset == saved.preset
            && self.endpoint().is_ok_and(|url| url == saved.url)
    }
}

impl Preferences {
    pub fn connection(&self, id: ConnectionId) -> Result<&Connection> {
        self.connections
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or(UNKNOWN)
    }
    pub fn selected(&self) -> Result<Option<&Connection>> {
        self.connections
            .active
            .map(|id| self.connection(id))
            .transpose()
    }
    pub(super) fn validate_connections(&self) -> Result<()> {
        self.selected()?;
        for (i, p) in self.connections.profiles.iter().enumerate() {
            p.validate()?;
            if p.id.is_nil()
                || self.connections.profiles[..i].iter().any(|other| {
                    other.id == p.id
                        || (other.preset == p.preset
                            && other.name.to_lowercase() == p.name.to_lowercase())
                })
            {
                return Err("Choose a different provider name.");
            }
        }
        Ok(())
    }

    // Stage the entire change before writing to either store. A replacement
    // token gets a fresh entry so a failed preferences save can be rolled back.
    pub fn with_connection(&self, mut draft: Connection, token: &str) -> Result<Self> {
        draft.name = draft.name.trim().into();
        draft.url = draft.endpoint()?;
        draft.model = draft.model.trim().into();
        draft.validate()?;
        let old = draft.id;
        if token.is_empty() {
            if !self
                .connection(old)
                .is_ok_and(|saved| draft.can_reuse(saved))
            {
                return Err(MISSING);
            }
        } else {
            validate(token)?;
            if [&draft.name, &draft.model, &draft.url]
                .iter()
                .any(|s| s.contains(token))
            {
                return Err("Keep the token in the token field only.");
            }
            draft.id = ConnectionId::new_v4();
        }
        let mut next = self.clone();
        next.connections.active = Some(draft.id);
        if old.is_nil() {
            next.connections.profiles.push(draft);
        } else {
            *next
                .connections
                .profiles
                .iter_mut()
                .find(|p| p.id == old)
                .ok_or(UNKNOWN)? = draft;
        }
        next.validate()?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Connection {
        Connection {
            name: "Example".into(),
            url: "https://example.org/api/v1/".into(),
            model: "vendor/vision-2:free".into(),
            ..Default::default()
        }
    }

    #[test]
    fn endpoint_and_routed_ids_are_validated_separately() {
        for url in [
            "http://example.org/v1",
            "http://localhost.example.org/v1",
            "https://x:y@example.org/v1",
            "https://@example.org/v1",
            "https:///example.org/v1",
            "https:example.org/v1",
            "https://example.org?key=secret",
            "https://example.org/v1#secret",
            "file:///x",
            "https://example.org/v1/chat/completions",
            "https://example.org/v1/models",
            "https://example.org/sk-private",
            "",
            "https://example.org/has space",
        ] {
            assert!(
                Connection {
                    url: url.into(),
                    ..fixture()
                }
                .endpoint()
                .is_err()
            );
        }
        for url in [
            "https://example.org/api/v1",
            "http://127.0.0.1:9876/v1",
            "http://localhost:8080",
            "http://[::1]:8000/v1",
        ] {
            assert_eq!(
                Connection {
                    url: url.into(),
                    ..fixture()
                }
                .endpoint()
                .unwrap(),
                url
            );
        }
        for id in ["org/name-1.5", "~org/model:free", "vendor/a/b", "a@b+c"] {
            assert!(validate_compatible_model(id).is_ok());
        }
        for id in [
            "org/../model",
            "/abc",
            "org/",
            "org/sk-private",
            "http://example.org",
            "org/name\nx",
        ] {
            assert!(validate_compatible_model(id).is_err());
        }
    }

    #[test]
    fn saved_profiles_switch_without_storing_tokens_or_changing_the_openai_model() {
        let dir = tempfile::tempdir().unwrap();
        let default = Preferences::default();
        let first = default.with_connection(fixture(), "private-one").unwrap();
        let one = first.selected().unwrap().unwrap();
        let second = first
            .with_connection(
                Connection {
                    name: "Work".into(),
                    ..fixture()
                },
                "private-two",
            )
            .unwrap();
        let two = second.selected().unwrap().unwrap();
        assert_ne!(one.account().unwrap(), two.account().unwrap());
        assert_eq!(second.model, default.model);
        second.write(dir.path()).unwrap();
        let general = dir.path().join("preferences.json");
        let data = dir.path().join("providers.json");
        let json = std::fs::read_to_string(&general).unwrap();
        assert!(!json.contains("private-") && !json.contains("compatible"));
        assert!(!std::fs::read_to_string(&data).unwrap().contains("private-"));
        // A build without provider support rewrites general preferences.
        std::fs::write(&general, r#"{"future_option":true,"telemetry":true}"#).unwrap();
        let mut prefs = Preferences::read(dir.path()).unwrap();
        assert_eq!(prefs.selected().unwrap(), Some(two));
        prefs.write(dir.path()).unwrap();
        assert!(
            std::fs::read_to_string(&general)
                .unwrap()
                .contains("future_option")
        );
        assert!(Preferences::read(dir.path()).unwrap().telemetry);
        prefs.connections.active = first.connections.active;
        assert_eq!(prefs.selected().unwrap(), Some(one));
        prefs.connections.active = Some(ConnectionId::new_v4());
        assert!(prefs.validate().is_err());
        prefs.connections.active = None;
        assert!(prefs.selected().unwrap().is_none());
    }

    #[test]
    fn old_profiles_default_to_low_and_effort_changes_reuse_the_key() {
        use crate::config::Effort;
        let dir = tempfile::tempdir().unwrap();
        let prefs = Preferences::default()
            .with_connection(fixture(), "private-key")
            .unwrap();
        prefs.write_connections(dir.path()).unwrap();
        let loaded = Preferences::read(dir.path()).unwrap();
        let mut profile = loaded.selected().unwrap().unwrap().clone();
        assert_eq!(profile.effort, Effort::Low);
        let before = profile.account().unwrap();
        profile.effort = Effort::Auto;
        let changed = loaded.with_connection(profile, "").unwrap();
        changed.write_connections(dir.path()).unwrap();
        let updated = Preferences::read(dir.path()).unwrap();
        assert_eq!(updated.effort, Effort::Low);
        let profile = updated.selected().unwrap().unwrap();
        assert_eq!(profile.account().unwrap(), before);
        assert_eq!(profile.effort, Effort::Auto);
        assert_eq!(profile.effort.request(), None);
    }

    #[test]
    fn the_longest_reply_is_a_choice_for_a_server_and_for_openrouter() {
        let mut server = fixture();
        assert_eq!(server.reply_tokens(), 1024);
        let usual = serde_json::to_string(&server).unwrap();
        for tokens in REPLY_CHOICES {
            server.set_reply_tokens(tokens);
            assert_eq!(server.reply_tokens(), tokens);
            let json = serde_json::to_string(&server).unwrap();
            assert_eq!(json == usual, tokens == 1024);
            assert_eq!(serde_json::from_str::<Connection>(&json).unwrap(), server);
        }
        let mut router = Preset::OpenRouter.connection();
        assert_eq!(router.reply_tokens(), 16_000);
        router.set_reply_tokens(4096);
        assert_eq!(router.reply_tokens(), 4096);
        for preset in [Preset::Anthropic, Preset::Google] {
            let mut native = preset.connection();
            native.longest_reply = Some(1024);
            assert!(!native.chooses_reply());
            assert_eq!(native.reply_tokens(), 16_000);
        }
        // A file edited by hand.
        for (written, used) in [(0, 256), (32_000, 32_000), (u32::MAX, 128_000)] {
            server.longest_reply = Some(written);
            assert_eq!(server.reply_tokens(), used);
        }
    }

    #[test]
    fn inline_connections_migrate_and_cannot_reappear_after_removal() {
        let dir = tempfile::tempdir().unwrap();
        let original = Preferences::default()
            .with_connection(fixture(), "private-key")
            .unwrap();
        std::fs::write(
            dir.path().join("preferences.json"),
            serde_json::to_vec(&original.connections).unwrap(),
        )
        .unwrap();
        let loaded = Preferences::read(dir.path()).unwrap();
        assert_eq!(loaded, original);
        loaded.write(dir.path()).unwrap();
        assert_eq!(Preferences::read(dir.path()).unwrap(), original);
        Preferences::default()
            .write_connections(dir.path())
            .unwrap();
        assert_eq!(
            Preferences::read(dir.path()).unwrap(),
            Preferences::default()
        );
    }

    #[test]
    fn manual_connections_keep_their_credentials_even_when_the_name_and_url_match_a_preset() {
        let dir = tempfile::tempdir().unwrap();
        let id = ConnectionId::new_v4();
        let original = serde_json::json!({
            "active": id,
            "compatible": [{"id": id, "name": "OpenRouter", "url": "https://openrouter.ai/api/v1", "model": "org/vision"}]
        });
        std::fs::write(dir.path().join("providers.json"), original.to_string()).unwrap();
        let prefs = Preferences::read(dir.path()).unwrap();
        let manual = prefs.selected().unwrap().unwrap();
        assert_eq!(manual.preset, None);
        let hash = hex::encode(Sha256::digest(manual.url.as_bytes()));
        assert_eq!(manual.account().unwrap(), format!("compatible-{id}-{hash}"));
        assert_eq!(serde_json::to_value(&prefs.connections).unwrap(), original);

        let mut preset = manual.clone();
        preset.preset = Some(Preset::OpenRouter);
        assert!(!preset.can_reuse(manual));
        assert_ne!(manual.account().unwrap(), preset.account().unwrap());
        assert!(prefs.with_connection(preset.clone(), "").is_err());
        preset.id = ConnectionId::nil();
        let next = prefs.with_connection(preset, "fixture-key").unwrap();
        next.write_connections(dir.path()).unwrap();
        let loaded = Preferences::read(dir.path()).unwrap();
        assert_eq!(loaded, next);
        assert_eq!(loaded.connection(id).unwrap(), manual);
        assert_eq!(
            loaded.selected().unwrap().unwrap().preset,
            Some(Preset::OpenRouter)
        );
    }

    #[test]
    fn built_in_services_have_fixed_destinations_and_distinct_model_formats() {
        for preset in Preset::ALL {
            let draft = Connection {
                model: "vision-1".into(),
                ..preset.connection()
            };
            assert!(draft.validate_model("AIzaExample").is_err());
            assert_eq!(
                draft.validate_model("vendor/model").is_ok(),
                preset == Preset::OpenRouter
            );
            let prefs = Preferences::default()
                .with_connection(draft.clone(), "fixture-key")
                .unwrap();
            assert!(prefs.with_connection(draft, "duplicate-key").is_err());
            let mut edited = prefs.selected().unwrap().unwrap().clone();
            edited.url = "https://other.example.org/v1".into();
            assert!(edited.account().is_err());
            assert!(prefs.with_connection(edited, "different-key").is_err());
        }
    }

    #[test]
    fn new_endpoints_require_separate_credentials() {
        let prefs = Preferences::default()
            .with_connection(fixture(), "private-key")
            .unwrap();
        let saved = prefs.selected().unwrap().unwrap();
        let mut edit = saved.clone();
        edit.model = "different/model".into();
        edit.name = "New name".into();
        let renamed = prefs.with_connection(edit.clone(), "").unwrap();
        assert_eq!(renamed.connections.active, prefs.connections.active);
        edit.url = "https://other.example.org/v1".into();
        assert!(!edit.can_reuse(saved));
        assert_ne!(saved.account().unwrap(), edit.account().unwrap());
        assert!(prefs.with_connection(edit.clone(), "").is_err());
        let updated = prefs.with_connection(edit, "replacement").unwrap();
        assert_ne!(updated.connections.active, prefs.connections.active);
        assert_eq!(updated.connections.profiles.len(), 1);
        assert!(prefs.with_connection(fixture(), "private-key").is_err());
        assert!(
            Preferences::default()
                .with_connection(fixture(), "")
                .is_err()
        );
    }
}
