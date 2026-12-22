//! The access code that an agent has to give. It has its own file, which only
//! the user can read, because the process that an agent starts checks it too.
use super::{Profile, Result, Secret, store};
use std::path::Path;
use zeroize::Zeroizing;

const FILE: &str = "agents.json";
const REFUSED: &str = "This agent has no valid access code for OSKV. Ask the user to copy the configuration \
    again from the experimental settings of OSKV, and to replace the one of this agent with it.";

impl Profile {
    /// The code to give to agents. The first call creates it.
    pub fn agent_code(&self) -> Result<Secret> {
        saved(&self.dir).map_or_else(|| renew(&self.dir), Ok)
    }

    /// Turn away every agent that has the current code.
    pub fn new_agent_code(&self) -> Result<Secret> {
        renew(&self.dir)
    }

    /// Whether an agent can use OSKV with this code. It reads the file each
    /// time, so a new code applies at once.
    pub fn agent_check(&self) -> impl Fn(&str) -> Result<()> + Clone + Send + Sync + use<> {
        let dir = self.dir.clone();
        move |given| check(&dir, given)
    }

    /// The same check in a process that does not hold the profile.
    pub fn check_agent(given: &str) -> Result<()> {
        check(&Self::directory()?, given)
    }
}

fn saved(dir: &Path) -> Option<Secret> {
    let code = Zeroizing::new(store::read::<String>(dir, FILE).ok()??);
    (!code.is_empty()).then_some(code)
}

fn renew(dir: &Path) -> Result<Secret> {
    let code = Zeroizing::new(uuid::Uuid::new_v4().simple().to_string());
    store::write(dir, FILE, &code.as_str())?;
    Ok(code)
}

fn check(dir: &Path, given: &str) -> Result<()> {
    let known = saved(dir).is_some_and(|code| *code == given);
    known.then_some(()).ok_or(REFUSED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_code_opens_oskv_and_only_the_user_can_read_it() {
        let folder = tempfile::tempdir().unwrap();
        let dir = folder.path();
        for given in ["", "code"] {
            assert_eq!(check(dir, given), Err(REFUSED), "no code yet");
        }
        let first = renew(dir).unwrap();
        assert_eq!(first.len(), 32);
        assert_eq!(saved(dir).as_ref(), Some(&first));
        assert_eq!(check(dir, &first), Ok(()));
        for given in ["", &first[1..], &format!("{} ", *first)] {
            assert_eq!(check(dir, given), Err(REFUSED));
        }
        let second = renew(dir).unwrap();
        assert_ne!(first, second);
        assert_eq!(check(dir, &first), Err(REFUSED));
        assert_eq!(check(dir, &second), Ok(()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = dir.join(FILE).metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // An empty or damaged file never lets an agent in.
        for content in ["\"\"", "", "null"] {
            std::fs::write(dir.join(FILE), content).unwrap();
            assert_eq!(check(dir, ""), Err(REFUSED));
        }
    }
}
