//! Fill in a saved secret. The model only names it: the person approves each
//! use, then OSKV reads the value and types it into a field that hides it.
use super::{FOCUS, foreground, task::Task};
use crate::{
    action::Action,
    cause::{note, report},
    config::Result,
    confirmation::{Observed, SHOWN},
    i18n::tr,
    platform,
};
use roomkit_tools_secrets::{SecretEntry, SecretValue};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub(super) const NOT_ALLOWED: &str = "This secret is not allowed in this application.";
const NOT_READ: &str =
    "The secret could not be read. Unlock your keychain or 1Password, then try again.";
const NOT_TYPED: &str =
    "This secret has several lines or is too long. OSKV cannot type it. No input sent.";

impl Task<'_> {
    // False if the secret has no place to go yet. The model hears why. Nothing
    // was read.
    pub(super) fn check_secret(&mut self, pid: i32, actions: &[Action]) -> Result<bool> {
        let [action @ Action::Fill { secret }] = actions else {
            return Ok(true);
        };
        let (why, advice) = if self.allowed(pid, secret).is_err() {
            let front = platform::application_name(pid);
            let front = front.unwrap_or_else(|| "an application without a name".into());
            (
                NOT_ALLOWED,
                format!(
                    "The user did not allow this secret in {front:?}. Go to an application where it is allowed, or tell the user the exact name of this one. Never enter it in another way."
                ),
            )
        } else if Observed::settle(action).is_some() {
            (
                SHOWN,
                "The keyboard is not in a field that hides what is typed. Click the password field, then use fill_secret again. If the field is already active, tell the user that this application does not show it as a password field.".into(),
            )
        } else {
            return Ok(true);
        };
        self.log.trace(format_args!("replan reason=Secret"));
        self.telemetry.mark("secret.refused");
        self.pending.replan_secret(why)?;
        self.model.record_rejected_secret(&advice);
        Ok(false)
    }

    /// What the person approves: the secret by its name, and where it goes.
    pub(super) fn secret_label(
        &self,
        pid: i32,
        secret: &str,
        observed: Option<Observed>,
    ) -> Result<String> {
        if observed.is_some() {
            return Err(SHOWN);
        }
        let (entry, application) = self.allowed(pid, secret)?;
        let field = secret.rsplit('/').next().unwrap_or_default();
        let (fill, into) = (tr("Fill in"), tr("in"));
        Ok(format!(
            "{fill} “{} · {field}” {into} {application}",
            entry.title()
        ))
    }

    fn allowed(&self, pid: i32, secret: &str) -> Result<(&SecretEntry, String)> {
        let application = platform::application_name(pid).ok_or(NOT_ALLOWED)?;
        let secrets = self.model.secrets().ok_or(NOT_ALLOWED)?;
        let entry = secrets.check_fill(secret, &application);
        Ok((entry.map_err(|_| NOT_ALLOWED)?, application))
    }

    // After the approval. The store can show its own window to be unlocked.
    pub(super) fn read_secret(&mut self, pid: i32, secret: &str) -> Result<SecretValue> {
        let _read = self.telemetry.stage("secret.read");
        let (_, application) = self.allowed(pid, secret)?;
        let secrets = self.model.secrets().ok_or(NOT_ALLOWED)?;
        let cancel = CancellationToken::new();
        let value = crate::runtime().block_on(async {
            let read = secrets.read_for_fill(secret, &application, &cancel);
            tokio::pin!(read);
            loop {
                tokio::select! {
                    value = &mut read => return value,
                    () = tokio::time::sleep(Duration::from_millis(50)) => {
                        if self.worker.check().is_err() {
                            cancel.cancel();
                        }
                    }
                }
            }
        });
        self.worker.check()?;
        let value = value.map_err(|error| report("secret · read", error, NOT_READ))?;
        if !crate::secrets::typed_on_one_line(&value) {
            note("secret · read", "it cannot be typed on one line");
            return Err(NOT_TYPED);
        }
        // Then the application comes back in front.
        let until = Instant::now() + Duration::from_secs(3);
        while foreground() != Ok(pid) {
            self.worker.check()?;
            if Instant::now() > until {
                return Err(FOCUS);
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        Ok(value)
    }
}
