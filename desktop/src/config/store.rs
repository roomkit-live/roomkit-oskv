//! Settings files. Defaults cannot replace a file that exists but is unusable:
//! they could select another provider, and saving them would destroy what the
//! user wrote. Report the damage and wait for a decision.
use super::{Connections, FILE_ERROR, Preferences, Result};
use crate::cause::{Cause, logged, note};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
};

const GENERAL: &str = "preferences.json";
const CONNECTIONS: &str = "providers.json";
pub const UNREADABLE: &str = "Preferences unreadable. Restart OSKV to repair them.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Damaged {
    pub files: Vec<&'static str>,
    /// Setting these files aside also forgets the saved connections.
    pub connections: bool,
}

impl Damaged {
    /// Keep every file under a new name. The next read finds none and uses
    /// the original settings.
    pub(super) fn set_aside(&self, dir: &Path) -> Result<()> {
        for name in &self.files {
            match fs::rename(dir.join(name), unused_copy(dir, name)?) {
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    return Err(report_file(name)(error));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn unused_copy(dir: &Path, name: &str) -> Result<PathBuf> {
    (1..1000)
        .map(|n| dir.join(name).with_extension(format!("damaged-{n}.json")))
        .find(|path| {
            path.symlink_metadata()
                .is_err_and(|error| error.kind() == ErrorKind::NotFound)
        })
        .ok_or(FILE_ERROR)
}

impl Preferences {
    /// Each file is judged alone, so one can be reset without the other.
    pub(super) fn read(dir: &Path) -> std::result::Result<Self, Damaged> {
        let mut files = Vec::new();
        let (mut prefs, general) = match read::<Self>(dir, GENERAL) {
            Ok(saved) => {
                let prefs = saved.unwrap_or_default();
                let valid = usable(GENERAL, prefs.validate_general());
                (prefs, valid)
            }
            Err(()) => (Self::default(), false),
        };
        if !general {
            files.push(GENERAL);
        }
        let separate = read::<Connections>(dir, CONNECTIONS);
        // Older builds kept the connections inside the general file.
        let inline = matches!(separate, Ok(None));
        let source = if inline { GENERAL } else { CONNECTIONS };
        let connections = match separate {
            Ok(saved) => {
                if let Some(saved) = saved {
                    prefs.connections = saved;
                }
                usable(source, prefs.validate_connections())
            }
            Err(()) => false,
        };
        if !connections && !files.contains(&source) {
            files.push(source);
        }
        if files.is_empty() {
            Ok(prefs)
        } else {
            Err(Damaged {
                connections: files.contains(&source),
                files,
            })
        }
    }

    pub(super) fn write(&self, dir: &Path) -> Result<()> {
        self.validate()?;
        writable(dir)?;
        if !self.connections.profiles.is_empty() && !dir.join(CONNECTIONS).exists() {
            write(dir, CONNECTIONS, &self.connections)?;
        }
        write(dir, GENERAL, self)
    }

    pub(super) fn write_connections(&self, dir: &Path) -> Result<()> {
        self.validate()?;
        writable(dir)?;
        write(dir, CONNECTIONS, &self.connections)
    }
}

// The files can also be edited while OSKV is running.
fn writable(dir: &Path) -> Result<()> {
    Preferences::read(dir).map(|_| ()).map_err(|_| UNREADABLE)
}

fn usable(name: &str, checked: Result<()>) -> bool {
    checked
        .inspect_err(|reason| note(format_args!("settings · {name}"), reason))
        .is_ok()
}

fn report_file(name: &str) -> impl FnOnce(std::io::Error) -> &'static str {
    logged(format!("settings · {name}"), FILE_ERROR)
}

pub(super) fn read<T: DeserializeOwned>(
    dir: &Path,
    name: &str,
) -> std::result::Result<Option<T>, ()> {
    match fs::read(dir.join(name)) {
        Ok(bytes) => serde_json::from_slice::<T>(&bytes)
            .map(Some)
            .map_err(|error| note(format_args!("settings · {name}"), error.cause())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => {
            note(format_args!("settings · {name}"), error.cause());
            Err(())
        }
    }
}

pub(super) fn write(dir: &Path, name: &str, settings: &impl Serialize) -> Result<()> {
    let tmp = dir.join(name).with_extension("tmp");
    let bytes = serde_json::to_vec(settings)
        .map_err(logged(format_args!("settings · {name}"), FILE_ERROR))?;
    let mut options = File::options();
    options.write(true).truncate(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp).map_err(report_file(name))?;
    std::io::Write::write_all(&mut file, &bytes).map_err(report_file(name))?;
    file.sync_all().map_err(report_file(name))?;
    fs::rename(tmp, dir.join(name)).map_err(report_file(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Connection;

    fn saved(dir: &Path) -> Preferences {
        let prefs = Preferences {
            instructions: "Answer in French.".into(),
            ..Default::default()
        }
        .with_connection(
            Connection {
                name: "Local".into(),
                url: "http://localhost:8080/v1".into(),
                model: "local/model".into(),
                ..Default::default()
            },
            "private-token",
        )
        .unwrap();
        prefs.write(dir).unwrap();
        prefs
    }

    fn content(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn a_damaged_general_file_is_kept_and_never_disables_the_local_connection() {
        for damage in [
            "",
            r#"{"instructions":"Answer in French.","telemetry":"yes"}"#,
            r#"{"instructions":"Answer in French.","shortcut":"control+Banana"}"#,
            r#"{"instructions":"Answer in French.","shortcut":"KeyA"}"#,
            r#"{"instructions":"Answer in French.","model":"https://host"}"#,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let before = saved(dir.path());
            fs::write(dir.path().join(GENERAL), damage).unwrap();
            let damaged = Preferences::read(dir.path()).unwrap_err();
            assert_eq!(damaged.files, [GENERAL], "{damage}");
            assert!(!damaged.connections);

            // No later save can replace what the user wrote.
            assert_eq!(Preferences::default().write(dir.path()), Err(UNREADABLE));
            assert_eq!(before.write_connections(dir.path()), Err(UNREADABLE));
            assert_eq!(content(dir.path(), GENERAL), damage);

            damaged.set_aside(dir.path()).unwrap();
            assert_eq!(content(dir.path(), "preferences.damaged-1.json"), damage);
            let reset = Preferences::read(dir.path()).unwrap();
            assert!(reset.instructions.is_empty());
            assert_eq!(reset.connections, before.connections);
            reset.write(dir.path()).unwrap();
        }
    }

    #[test]
    fn damaged_connections_are_reported_instead_of_selecting_openai() {
        let unknown = r#"{"compatible":[],"active":"6f0f6f5c-7a52-4a5e-9d0c-0a4f5d1c2b3a"}"#;
        for damage in ["{", unknown] {
            let dir = tempfile::tempdir().unwrap();
            let before = saved(dir.path());
            fs::write(dir.path().join(CONNECTIONS), damage).unwrap();
            let damaged = Preferences::read(dir.path()).unwrap_err();
            assert_eq!(damaged.files, [CONNECTIONS]);
            assert!(damaged.connections);
            damaged.set_aside(dir.path()).unwrap();
            assert_eq!(content(dir.path(), "providers.damaged-1.json"), damage);
            let reset = Preferences::read(dir.path()).unwrap();
            assert_eq!(reset.instructions, before.instructions);
            assert!(reset.connections.active.is_none());
        }
    }

    #[test]
    fn a_corrected_file_is_read_again_and_each_copy_gets_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let before = saved(dir.path());
        let good = content(dir.path(), GENERAL);
        fs::write(dir.path().join(GENERAL), "first").unwrap();
        assert!(Preferences::read(dir.path()).is_err());
        fs::write(dir.path().join(GENERAL), good).unwrap();
        assert_eq!(Preferences::read(dir.path()).unwrap(), before);

        for damage in ["first", "second"] {
            fs::write(dir.path().join(GENERAL), damage).unwrap();
            fs::write(dir.path().join(CONNECTIONS), damage).unwrap();
            let damaged = Preferences::read(dir.path()).unwrap_err();
            assert_eq!(damaged.files, [GENERAL, CONNECTIONS]);
            damaged.set_aside(dir.path()).unwrap();
            // Repeating it cannot fail or touch an earlier copy.
            damaged.set_aside(dir.path()).unwrap();
        }
        for (copy, expected) in [(1, "first"), (2, "second")] {
            for name in ["preferences", "providers"] {
                let copy = format!("{name}.damaged-{copy}.json");
                assert_eq!(content(dir.path(), &copy), expected);
            }
        }
    }

    #[test]
    fn a_damaged_inline_connection_belongs_to_the_general_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(GENERAL),
            r#"{"active":"6f0f6f5c-7a52-4a5e-9d0c-0a4f5d1c2b3a"}"#,
        )
        .unwrap();
        let damaged = Preferences::read(dir.path()).unwrap_err();
        assert_eq!(damaged.files, [GENERAL]);
        assert!(damaged.connections);
    }
}
