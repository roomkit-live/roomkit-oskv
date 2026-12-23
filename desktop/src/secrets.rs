//! Passwords that a model can name but never read. `secrets.json` says what each
//! one is called, where it can be used and which store has it. The value stays
//! in the system keychain or in 1Password, and only the command line changes
//! this list: no model or agent can.
use crate::{
    config::{Profile, Result, read_file, write_file},
    i18n::tr,
};
use roomkit_tools_secrets::{
    KeychainBackend, OnePasswordBackend, OnePasswordConfig, SecretBackend, SecretEntry,
    SecretValue, SecretVault,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{IsTerminal, stdin},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

const FILE: &str = "secrets.json";
const LOCK: &str = "secrets.lock";
const KEYCHAIN: &str = "keychain";
// Followed by a colon and the account, if it is not the default one.
const ONE_PASSWORD: &str = "1password";
/// The longest text that one gesture types.
const TYPED: usize = 1024;

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Catalogue {
    secrets: Vec<SecretEntry>,
}

/// The secrets for one task, or none if the person has not saved any. A damaged
/// list offers nothing.
#[cfg_attr(test, expect(dead_code, reason = "a test never reads the real list"))]
pub fn load() -> Option<Arc<SecretVault>> {
    let saved = Profile::directory().and_then(|dir| read(&dir));
    let vault = vault(saved.ok()?.secrets)
        .inspect_err(|error| crate::cause::note("secrets", error))
        .ok()?;
    (!usable(&vault).is_empty()).then(|| Arc::new(vault))
}

/// Those that the person allowed in at least one application.
pub fn usable(secrets: &SecretVault) -> Vec<&SecretEntry> {
    let entries = secrets.entries().iter();
    entries.filter(|e| !e.applications.is_empty()).collect()
}

/// Whether one gesture can type this value.
pub fn typed_on_one_line(value: &SecretValue) -> bool {
    let value = value.expose();
    !value.trim().is_empty() && value.len() <= TYPED && !value.contains(char::is_control)
}

fn read(dir: &Path) -> Result<Catalogue> {
    Ok(read_file(dir, FILE)?.unwrap_or_default())
}

fn keychain() -> KeychainBackend {
    KeychainBackend::new("live.roomkit.oskv.secrets")
}

fn vault(entries: Vec<SecretEntry>) -> std::result::Result<SecretVault, Failure> {
    let mut stores: Vec<Arc<dyn SecretBackend>> = vec![Arc::new(keychain())];
    let mut names: Vec<_> = entries.iter().map(|entry| entry.backend.clone()).collect();
    names.sort();
    names.dedup();
    for name in names {
        let Some(account) = name.strip_prefix(ONE_PASSWORD) else {
            continue;
        };
        stores.push(Arc::new(OnePasswordBackend::new(OnePasswordConfig {
            account: account.strip_prefix(':').map(str::to_owned),
            program: one_password(),
            name,
            ..OnePasswordConfig::default()
        })?));
    }
    Ok(SecretVault::new(entries, stores)?)
}

// An application started from the desktop does not have the PATH of a terminal.
fn one_password() -> PathBuf {
    ["/opt/homebrew/bin/op", "/usr/local/bin/op", "/usr/bin/op"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.exists())
        .unwrap_or_else(|| "op".into())
}

const USAGE: &str = "OSKV · Saved secrets\n\n  oskv secrets                List them. Values are never shown\n  oskv secrets add NAME --app APPLICATION\n                              Save a password in the system keychain. OSKV asks\n                              for its value\n  oskv secrets remove NAME    Forget it\n\nOptions of add:\n  --app APPLICATION           Where it can be filled in, by the exact name of the\n                              application. Repeat it for several applications\n  --label TEXT                What you read before you approve. NAME by default\n  --field FIELD               password by default\n  --1password op://VAULT/ITEM Read it from 1Password instead of the keychain\n  --account ACCOUNT           The 1Password account, if you use several\n\nThe model provider receives the names, never the values. You approve each use.";

type Failure = Box<dyn std::error::Error>;

/// `oskv secrets …`
pub fn command(args: &[String]) -> ExitCode {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["--help" | "-h"] => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        [] => list(),
        ["add", name, options @ ..] => locked(|dir| add(dir, name, options, ask)),
        ["remove", name] => locked(|dir| remove(dir, name)),
        _ => Err(USAGE.into()),
    };
    match done {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

// Two commands at once would lose one of the changes. An open OSKV reads the
// list again at its next task.
fn locked(
    change: impl FnOnce(&Path) -> std::result::Result<String, Failure>,
) -> std::result::Result<String, Failure> {
    let dir = Profile::directory()?;
    fs::create_dir_all(&dir)?;
    let lock = fs::File::create(dir.join(LOCK))?;
    fs2::FileExt::lock_exclusive(&lock)?;
    change(&dir)
}

fn list() -> std::result::Result<String, Failure> {
    let entries = read(&Profile::directory()?)?.secrets;
    if entries.is_empty() {
        return Ok(tr("No saved secret. See oskv secrets --help.").into());
    }
    let line = |entry: &SecretEntry| {
        let (title, store) = (entry.title(), &entry.backend);
        let apps = entry.applications.join(", ");
        format!("{} · {title} · {store} · {apps}", entry.alias)
    };
    Ok(entries.iter().map(line).collect::<Vec<_>>().join("\n"))
}

fn add(
    dir: &Path,
    name: &str,
    options: &[&str],
    ask: impl Fn(&str) -> std::result::Result<SecretValue, Failure>,
) -> std::result::Result<String, Failure> {
    let mut entry = SecretEntry {
        alias: name.into(),
        backend: KEYCHAIN.into(),
        locator: String::new(),
        fields: Vec::new(),
        applications: Vec::new(),
        label: None,
    };
    let mut account = None;
    for option in options.chunks(2) {
        let [option, value] = *option else {
            return Err(USAGE.into());
        };
        let value = value.to_owned();
        match option {
            "--app" => entry.applications.push(value),
            "--field" => entry.fields.push(value),
            "--label" => entry.label = Some(value),
            "--1password" => {
                entry.backend = ONE_PASSWORD.into();
                entry.locator = value;
            }
            "--account" => account = Some(value),
            _ => return Err(USAGE.into()),
        }
    }
    if entry.applications.is_empty() {
        return Err(tr("Name an application with --app.").into());
    }
    if entry.fields.is_empty() {
        entry.fields.push("password".into());
    }
    let in_keychain = entry.backend == KEYCHAIN;
    match account {
        Some(_) if in_keychain => return Err(USAGE.into()),
        Some(account) => entry.backend = format!("{ONE_PASSWORD}:{account}"),
        None => {}
    }
    if in_keychain {
        // A new place each time: replacing a value never leaves half of each.
        entry.locator = format!("secret.{}", uuid::Uuid::new_v4().simple());
    }
    let mut saved = read(dir)?;
    saved.secrets.push(entry.clone());
    // Every check comes before the value.
    vault(saved.secrets.clone())?;
    if in_keychain {
        let mut values = BTreeMap::new();
        for field in &entry.fields {
            let value = ask(&format!("{} · {field}: ", entry.title()))?;
            if !typed_on_one_line(&value) {
                return Err(tr("Enter one line of at most 1024 bytes.").into());
            }
            values.insert(field.clone(), value);
        }
        crate::runtime().block_on(keychain().store(&entry.locator, values))?;
    }
    if let Err(error) = write_file(dir, FILE, &saved) {
        if in_keychain {
            crate::runtime().block_on(keychain().remove(&entry.locator))?;
        }
        return Err(error.into());
    }
    let saved = tr("Saved. OSKV asks you before each use, from its next command.");
    Ok(format!("{saved}\n{}", entry.references().join("\n")))
}

fn remove(dir: &Path, name: &str) -> std::result::Result<String, Failure> {
    let mut saved = read(dir)?;
    let at = saved.secrets.iter().position(|entry| entry.alias == name);
    let entry = saved
        .secrets
        .remove(at.ok_or(tr("There is no such secret."))?);
    // Nothing can use it once it has left the list.
    write_file(dir, FILE, &saved)?;
    if entry.backend == KEYCHAIN {
        crate::runtime()
            .block_on(keychain().remove(&entry.locator))
            .map_err(|error| {
                format!(
                    "{} {error}",
                    tr("Removed from OSKV, but its value may still be in the keychain.")
                )
            })?;
    }
    Ok(tr("Removed.").into())
}

fn ask(prompt: &str) -> std::result::Result<SecretValue, Failure> {
    if stdin().is_terminal() {
        return Ok(SecretValue::new(rpassword::prompt_password(prompt)?));
    }
    // Another program can give it, one line for each field.
    let mut line = zeroize::Zeroizing::new(String::new());
    stdin().read_line(&mut line)?;
    Ok(SecretValue::new(line.trim_end_matches(['\r', '\n'])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unasked(_: &str) -> std::result::Result<SecretValue, Failure> {
        panic!("asked for a value")
    }

    #[test]
    fn a_reference_to_1password_is_saved_without_any_value() {
        let dir = tempfile::tempdir().unwrap();
        let options = [
            "--app",
            "Google Chrome",
            "--label",
            "Portail client",
            "--1password",
            "op://Private/Portal",
            "--account",
            "work",
        ];
        let text = add(dir.path(), "portal", &options, unasked).unwrap();
        assert!(text.ends_with("secret://portal/password"), "{text}");
        let secrets = vault(read(dir.path()).unwrap().secrets).unwrap();
        let [entry] = usable(&secrets)[..] else {
            panic!()
        };
        assert_eq!(entry.backend, "1password:work");
        assert_eq!(entry.title(), "Portail client");
        assert!(add(dir.path(), "portal", &options, unasked).is_err());
        assert_eq!(read(dir.path()).unwrap().secrets.len(), 1);

        remove(dir.path(), "portal").unwrap();
        assert!(read(dir.path()).unwrap().secrets.is_empty());
        assert!(remove(dir.path(), "portal").is_err());
    }

    #[test]
    fn a_wrong_command_asks_for_no_value_and_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        for (name, options) in [
            ("portal", &[][..]),
            ("portal", &["--app"]),
            ("portal", &["--app", ""]),
            ("por/tal", &["--app", "Notes"]),
            ("portal", &["--app", "Notes", "--value", "x"]),
            ("portal", &["--app", "Notes", "--account", "work"]),
            ("portal", &["--app", "Notes", "--1password", "Portal"]),
            ("portal", &["--app", "Notes", "--field", "../x"]),
        ] {
            assert!(add(dir.path(), name, options, unasked).is_err());
        }
        // A value that could not be typed is refused before the keychain.
        let lines = |_: &str| Ok(SecretValue::new("one\ntwo"));
        assert!(add(dir.path(), "portal", &["--app", "Notes"], lines).is_err());
        assert!(!dir.path().join(FILE).exists());
    }

    #[test]
    fn a_damaged_list_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let newer = r#"{"secrets":[],"version":2}"#;
        fs::write(dir.path().join(FILE), newer).unwrap();
        let options = ["--app", "Notes", "--1password", "op://Private/Portal"];
        assert!(add(dir.path(), "portal", &options, unasked).is_err());
        assert!(remove(dir.path(), "portal").is_err());
        assert_eq!(fs::read_to_string(dir.path().join(FILE)).unwrap(), newer);
    }
}
