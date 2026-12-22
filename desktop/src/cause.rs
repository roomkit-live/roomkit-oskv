//! The interface says what to do about a failure. Its technical cause goes to
//! stderr, with or without the timing logs.
//! A line never holds typed or spoken text, a window name, a key, a path or an
//! address. `Cause` picks what is safe to print from each type of error.
use std::{
    collections::HashMap,
    fmt::{Debug, Display},
    io::{self, Write},
    sync::Mutex,
    time::{Duration, Instant},
};

// Capture runs ten times a second. A lasting failure repeats its line only
// after this delay.
const REPEAT: Duration = Duration::from_secs(10);

pub trait Cause {
    fn cause(&self) -> String;
}

/// For `map_err`: write the cause of `step`, then keep the message to show.
pub fn logged<E: Cause>(step: impl Display, shown: &'static str) -> impl FnOnce(E) -> &'static str {
    move |error| report(step, error.cause(), shown)
}

/// Write a cause that has no error of its own, then keep the message to show.
pub fn report(step: impl Display, cause: impl Display, shown: &'static str) -> &'static str {
    note(step, cause);
    shown
}

pub fn note(step: impl Display, cause: impl Display) {
    static WRITTEN: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    let line = format!("OSKV failure · {step} · {cause}");
    let due = WRITTEN
        .lock()
        .is_ok_and(|mut written| due(written.get_or_insert_default(), &line, Instant::now()));
    if due {
        let at = crate::timings::START.elapsed().as_millis();
        let line = format!("{line} · t_ms={at}\n");
        // A closed terminal must not stop the app, as `eprintln!` would.
        let _ = io::stderr().write_all(line.as_bytes());
    }
}

fn due(written: &mut HashMap<String, Instant>, line: &str, now: Instant) -> bool {
    written.retain(|_, at| now.duration_since(*at) < REPEAT);
    if written.contains_key(line) {
        return false;
    }
    written.insert(line.to_owned(), now);
    true
}

// The name of a variant. Its fields can hold a path, an address or a label.
fn variant(error: &(impl Debug + ?Sized)) -> String {
    format!("{error:?}")
        .chars()
        .take_while(|c| c.is_alphanumeric())
        .collect()
}

impl Cause for tokio::time::error::Elapsed {
    fn cause(&self) -> String {
        "timeout".into()
    }
}

// The text of a wrapped error can include the path.
impl Cause for io::Error {
    fn cause(&self) -> String {
        match self.raw_os_error() {
            Some(code) => format!("{:?}, os error {code}", self.kind()),
            None => format!("{:?}", self.kind()),
        }
    }
}

// The text can quote the content of the file.
impl Cause for serde_json::Error {
    fn cause(&self) -> String {
        let (line, column) = (self.line(), self.column());
        format!("{:?} error, line {line}, column {column}", self.classify())
    }
}

impl Cause for keyring::Error {
    fn cause(&self) -> String {
        match self {
            Self::PlatformFailure(error) | Self::NoStorageAccess(error) => platform(&**error),
            // The other variants hold the key itself or the entry's labels.
            Self::NoEntry => "no entry".into(),
            Self::BadEncoding(_) => "the entry is not text".into(),
            Self::TooLong(..) | Self::Invalid(..) => "invalid entry".into(),
            Self::Ambiguous(_) => "several matching entries".into(),
            _ => "unknown keychain error".into(),
        }
    }
}

fn platform(error: &(dyn std::error::Error + Send + Sync + 'static)) -> String {
    #[cfg(target_os = "macos")]
    if let Some(error) = error.downcast_ref::<security_framework::base::Error>() {
        return error.cause();
    }
    variant(error)
}

#[cfg(target_os = "macos")]
impl Cause for security_framework::base::Error {
    fn cause(&self) -> String {
        format!("OSStatus {}", self.code())
    }
}

// The message quotes the server.
impl Cause for roomkit_ai::ProviderError {
    fn cause(&self) -> String {
        match self.status_code {
            Some(status) => format!("{} · HTTP {status}", self.provider),
            None => format!("{} · no HTTP status", self.provider),
        }
    }
}

// These messages are fixed texts, at most with an HTTP status.
impl Cause for roomkit_auth::Error {
    fn cause(&self) -> String {
        self.to_string()
    }
}

#[cfg(target_os = "linux")]
impl Cause for zbus::Error {
    fn cause(&self) -> String {
        match self {
            // The description that follows the name comes from the other side.
            Self::MethodError(name, ..) => name.to_string(),
            Self::FDO(error) => zbus::DBusError::name(&**error).to_string(),
            Self::InputOutput(error) | Self::Connection(error, _) => error.cause(),
            other => variant(other),
        }
    }
}

#[cfg(target_os = "linux")]
impl Cause for pipewire::stream::StreamState {
    fn cause(&self) -> String {
        format!("stream {}", variant(self))
    }
}

#[cfg(target_os = "linux")]
impl Cause for pipewire::Error {
    fn cause(&self) -> String {
        self.to_string()
    }
}

// The text includes the address.
#[cfg(not(target_os = "macos"))]
impl Cause for reqwest::Error {
    fn cause(&self) -> String {
        if let Some(status) = self.status() {
            return format!("HTTP {}", status.as_u16());
        }
        let cause = if self.is_timeout() {
            "timeout"
        } else if self.is_connect() {
            "no connection"
        } else if self.is_body() || self.is_decode() {
            "transfer interrupted"
        } else {
            "request failed"
        };
        cause.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lasting_failure_is_written_once_per_interval() {
        let mut written = HashMap::new();
        let start = Instant::now();
        assert!(due(&mut written, "video", start));
        assert!(due(&mut written, "input", start));
        assert!(!due(&mut written, "video", start + REPEAT / 2));
        assert!(due(&mut written, "video", start + REPEAT));
        assert_eq!(written.len(), 1);
    }

    #[test]
    fn files_and_settings_name_neither_path_nor_content() {
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("private-name");
        let missing = std::fs::read(&private).unwrap_err();
        assert!(missing.cause().starts_with("NotFound, os error "));
        // tempfile wraps the system error with the path it used.
        let wrapped = tempfile::NamedTempFile::new_in(&private).unwrap_err();
        assert!(wrapped.to_string().contains("private-name"));
        assert_eq!(wrapped.cause(), "NotFound");

        let json = "{\n\"name\": \"private-name\"}";
        let error =
            serde_json::from_str::<std::collections::BTreeMap<String, u8>>(json).unwrap_err();
        assert!(error.to_string().contains("private-name"));
        assert_eq!(error.cause(), "Data error, line 2, column 22");
    }

    #[test]
    fn keychain_failures_never_print_the_entry() {
        let secret = keyring::Error::BadEncoding(b"private-key".to_vec());
        assert_eq!(secret.cause(), "the entry is not text");
        let label = keyring::Error::TooLong("private-label".into(), 8);
        assert_eq!(label.cause(), "invalid entry");
        #[derive(Debug)]
        struct Locked(#[allow(dead_code)] &'static str);
        impl Display for Locked {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.0)
            }
        }
        impl std::error::Error for Locked {}
        let system = keyring::Error::PlatformFailure(Box::new(Locked("private-label")));
        assert_eq!(system.cause(), "Locked");
    }

    #[test]
    fn a_provider_failure_keeps_the_status_and_drops_the_message() {
        let failure = |status_code| {
            let options = roomkit_ai::ProviderErrorOptions {
                provider: "openai".into(),
                status_code,
                ..Default::default()
            };
            roomkit_ai::ProviderError::new("private-text", options).cause()
        };
        assert_eq!(failure(Some(503)), "openai · HTTP 503");
        assert_eq!(failure(None), "openai · no HTTP status");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_desktop_refusal_keeps_its_name_only() {
        let refused = zbus::Error::from(zbus::fdo::Error::AccessDenied("private-text".into()));
        assert_eq!(refused.cause(), "org.freedesktop.DBus.Error.AccessDenied");
        assert_eq!(
            zbus::Error::Handshake("private-text".into()).cause(),
            "Handshake"
        );
        let address = "unix:path=/private-name".try_into().unwrap();
        let refused = io::Error::from(io::ErrorKind::ConnectionRefused);
        let unreachable = zbus::Error::Connection(refused.into(), address);
        assert!(unreachable.to_string().contains("private-name"));
        assert_eq!(unreachable.cause(), "ConnectionRefused");
        let lost = pipewire::stream::StreamState::Error("private-text".into());
        assert_eq!(lost.cause(), "stream Error");
    }
}
