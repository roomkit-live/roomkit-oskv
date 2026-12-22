//! OSKV keeps one registration in a private RoomKit Auth store. A disconnected
//! registration still selects ChatGPT until the user explicitly signs out.
use crate::{
    cause::{Cause, note},
    config::{Profile, Result, VAULT_ERROR},
};
use roomkit_auth::{Account, ChatGpt, Error, SignOut, Storage};
use roomkit_providers_openai::{TokenError, TokenFuture, TokenSource};
use std::sync::{Arc, Mutex};

const STORAGE: &str = "Cannot open ChatGPT account storage. Check permissions.";
pub const SIGN_IN: &str = "Sign in to ChatGPT again in Settings.";
pub const PLAN: &str = "Sign in again and allow OSKV to use your ChatGPT plan.";

fn message(error: Error) -> &'static str {
    note("ChatGPT account", error.cause());
    match error {
        Error::KeychainUnavailable => VAULT_ERROR,
        Error::Storage | Error::Busy => STORAGE,
        Error::Identity | Error::SignInRequired | Error::Http(401) => SIGN_IN,
        Error::PlanUsageRequired => PLAN,
        Error::Denied | Error::Cancelled => "Sign-in cancelled.",
        Error::Timeout => "Sign-in timed out. Try again.",
        _ => "Could not connect to ChatGPT. Please try again.",
    }
}

// Opening a Keychain-backed manager probes the vault. Do it once, at startup
// for returning users or on a blocking worker on the first explicit sign-in.
fn manager() -> Result<ChatGpt> {
    static MANAGER: Mutex<Option<ChatGpt>> = Mutex::new(None);
    let mut slot = MANAGER.lock().map_err(|_| STORAGE)?;
    if let Some(auth) = &*slot {
        return Ok(auth.clone());
    }
    let auth = ChatGpt::with_storage(
        Profile::directory()?.join("chatgpt"),
        "OSKV",
        Storage::keychain("live.roomkit.oskv.chatgpt"),
    )
    .map_err(message)?;
    *slot = Some(auth.clone());
    Ok(auth)
}

pub fn account() -> Result<Option<Account>> {
    // RoomKit Auth creates the directory before probing Keychain. A failed
    // first probe can leave it empty while the API key is still usable.
    if !Profile::directory()?
        .join("chatgpt")
        .join("accounts.json")
        .try_exists()
        .map_err(|_| STORAGE)?
    {
        return Ok(None);
    }
    let mut accounts = manager()?.accounts().map_err(message)?;
    if accounts.len() > 1 {
        return Err(STORAGE);
    }
    Ok(accounts.pop())
}

pub fn active(account: &Account) -> Result<&str> {
    if !account.connected {
        Err(SIGN_IN)
    } else if !account.plan_usage {
        Err(PLAN)
    } else {
        Ok(&account.id)
    }
}

pub async fn sign_in(id: Option<&str>, open: impl FnOnce(String) -> Result<()>) -> Result<()> {
    let auth = tokio::task::spawn_blocking(manager)
        .await
        .map_err(|_| STORAGE)??;
    let login = auth.sign_in(id).await.map_err(message)?;
    open(login.url().to_string())?;
    let account = login.wait().await.map_err(message)?;
    active(&account).map(|_| ())
}

pub async fn sign_out(id: &str) -> Result<()> {
    match manager()?.remove_account(id).await.map_err(message)? {
        SignOut::Revoked => Ok(()),
        SignOut::LocalOnly => Err("Signed out locally. Check connected apps in ChatGPT."),
    }
}

pub async fn models(id: &str) -> Result<Vec<roomkit_auth::Model>> {
    manager()?.models(id).await.map_err(message)
}

struct Credential(ChatGpt, String);

pub fn token_source(id: &str) -> Result<Arc<dyn TokenSource>> {
    Ok(Arc::new(Credential(manager()?, id.to_owned())))
}

impl TokenSource for Credential {
    fn token(&self) -> TokenFuture<'_> {
        Box::pin(async {
            self.0
                .access_token(&self.1)
                .await
                .map(|token| token.expose_secret().to_owned())
                .inspect_err(|error| note("ChatGPT token", error.cause()))
                .map_err(|error| match error {
                    Error::SignInRequired | Error::Identity => TokenError::SignInRequired,
                    Error::PlanUsageRequired => TokenError::PermissionRequired,
                    _ => TokenError::Unavailable,
                })
        })
    }
}
