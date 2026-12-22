//! What must be ready before a command is sent: readable settings, a provider
//! with its key or account, and the access to the desktop.
use super::*;

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) enum Readiness {
    DamagedSettings,
    MissingCredentials,
    MissingAccess,
    Ready,
}

impl Readiness {
    pub(super) fn check(has_provider: bool, access: Option<(bool, bool)>) -> Self {
        match (has_provider, access) {
            (false, _) => Self::MissingCredentials,
            (true, None | Some((true, true))) => Self::Ready,
            _ => Self::MissingAccess,
        }
    }

    pub(super) fn on_launch(self, requested: Page) -> Page {
        match self {
            Self::DamagedSettings if requested == Page::Bar => Page::Repair,
            Self::DamagedSettings => requested.unless_damaged(true),
            Self::MissingCredentials if requested == Page::Bar => Page::Keys,
            _ => requested,
        }
    }
}

pub(super) struct Credentials {
    pub(super) openai_key: Result<bool>,
    pub(super) connection_key: Result<bool>,
    pub(super) account: Result<Option<roomkit_auth::Account>>,
    pub(super) account_task: Option<settings::AccountTask>,
}

impl Default for Credentials {
    fn default() -> Self {
        Self {
            openai_key: Ok(false),
            connection_key: Ok(false),
            account: Ok(None),
            account_task: None,
        }
    }
}

impl App {
    pub(super) fn configured(&self) -> bool {
        self.credentials.account_task.is_none()
            && match &self.credentials.account {
                Ok(Some(account)) => crate::chatgpt::active(account).is_ok(),
                Ok(None) => self.credentials.openai_key == Ok(true),
                Err(_) => false,
            }
    }

    pub(super) fn provider_ready(&self) -> bool {
        match self.preferences.connections.active {
            Some(_) => self.credentials.connection_key == Ok(true),
            None => self.configured(),
        }
    }

    pub(super) fn refresh_access(&mut self) {
        if self.controls_desktop() {
            self.access = platform::access();
            self.checked_access = Instant::now();
        }
    }

    pub(super) fn poll_access(&mut self, ctx: &Context) {
        if self.controls_desktop()
            && matches!(self.page, Page::Bar | Page::Permissions | Page::Settings)
            && (self.checked_access.elapsed() >= Duration::from_secs(1)
                || ctx.input(|i| i.events.contains(&eframe::egui::Event::WindowFocused(true))))
        {
            self.refresh_access();
        }
        if self.page == Page::Permissions && self.readiness() == Readiness::Ready {
            // The user may have switched applications while granting access.
            // Keep the draft and require a fresh send before acting.
            self.navigate(Page::Bar);
        }
    }

    pub(super) fn readiness(&self) -> Readiness {
        if self.damaged.is_some() {
            Readiness::DamagedSettings
        } else if self.demo() {
            Readiness::Ready
        } else {
            Readiness::check(
                self.provider_ready(),
                self.controls_desktop().then_some(self.access),
            )
        }
    }

    pub(super) fn refresh_openai(&mut self) {
        self.credentials.account = crate::chatgpt::account();
        self.credentials.openai_key = Provider::OpenAI.saved();
    }

    pub(super) fn reload(&mut self) {
        if self.notice == self.key_error() {
            self.notice = None;
        }
        match self.preferences.selected() {
            Ok(Some(provider)) => self.credentials.connection_key = provider.saved(),
            Ok(None) => self.refresh_openai(),
            Err(error) => self.credentials.connection_key = Err(error),
        }
        if let Some(error) = self.key_error() {
            self.notice = Some(error);
        }
    }

    pub(super) fn key_error(&self) -> Option<&'static str> {
        if self.preferences.connections.active.is_some() {
            self.credentials.connection_key.err()
        } else {
            self.credentials.openai_key.err()
        }
    }

    // A locked keychain is not a missing key. Name the actual problem.
    pub(super) fn credential_problem(&self) -> &'static str {
        let problem = if self.preferences.connections.active.is_some() {
            self.credentials.connection_key.err()
        } else {
            match &self.credentials.account {
                Err(error) => Some(*error),
                Ok(Some(account)) => crate::chatgpt::active(account).err(),
                Ok(None) => self.credentials.openai_key.err(),
            }
        };
        problem.unwrap_or("Choose a provider and check its credentials.")
    }

    pub(super) fn available(&mut self) -> bool {
        self.refresh_access();
        if self.readiness() == Readiness::MissingCredentials
            && (self.key_error().is_some()
                || (self.preferences.connections.active.is_none()
                    && self.credentials.account.is_err()))
        {
            // The user may have unlocked the keychain since the last attempt.
            self.reload();
        }
        match self.readiness() {
            Readiness::Ready => return true,
            Readiness::DamagedSettings => self.navigate(Page::Repair),
            Readiness::MissingCredentials => {
                self.navigate(Page::Keys);
                self.notice = Some(self.credential_problem());
            }
            Readiness::MissingAccess => self.navigate(Page::Permissions),
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_requires_credentials_but_no_desktop_permissions() {
        assert_eq!(
            Readiness::check(false, None).on_launch(Page::Bar),
            Page::Keys
        );
        assert_eq!(Readiness::check(true, None), Readiness::Ready);
    }

    #[test]
    fn saved_key_opens_the_bar_even_with_missing_system_access() {
        for access in [(false, false), (false, true), (true, false)] {
            let state = Readiness::check(true, Some(access));
            assert_eq!(state.on_launch(Page::Bar), Page::Bar);
            assert_eq!(state, Readiness::MissingAccess);
        }
        assert_eq!(Readiness::check(true, Some((true, true))), Readiness::Ready);
    }

    #[test]
    fn unreadable_settings_block_sending_and_every_page_that_would_save_defaults() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        app.damaged = Some(Damaged {
            files: vec!["preferences.json"],
            connections: false,
        });
        assert!(!app.available());
        assert_eq!(app.page, Page::Repair);
        app.navigate(Page::Bar);
        app.voice();
        assert!(app.page == Page::Repair && !app.in_call() && app.turn.job.is_none());
        for page in [
            Page::Settings,
            Page::Personalize,
            Page::Keys,
            Page::OpenAI,
            Page::Model,
            Page::Connection,
            Page::Edit(Provider::OpenAI),
            Page::Voice,
            Page::Usage,
            Page::Experimental,
        ] {
            app.navigate(page);
            assert_eq!(app.page, Page::Repair);
            assert_eq!(app.readiness().on_launch(page), Page::Repair);
        }
        assert_eq!(app.readiness().on_launch(Page::Bar), Page::Repair);
        assert_eq!(app.readiness().on_launch(Page::About), Page::About);
        app.damaged = None;
        app.navigate(Page::Settings);
        assert_eq!(app.page, Page::Settings);
    }

    #[test]
    fn a_locked_keychain_is_reported_instead_of_a_missing_key() {
        let mut app = App::initialize(None, Page::Bar, None, None);
        let missing = app.credential_problem();
        app.credentials.openai_key = Err(crate::config::VAULT_ERROR);
        assert!(!app.configured());
        assert_eq!(app.credential_problem(), crate::config::VAULT_ERROR);
        app.navigate(Page::Keys);
        assert_eq!(app.notice, app.key_error());
        app.navigate(Page::Settings);
        assert!(app.notice.is_none());
        app.credentials.account = Err("Unavailable");
        assert_eq!(app.credential_problem(), "Unavailable");
        app.credentials.account = Ok(None);
        app.credentials.openai_key = Ok(false);
        assert_eq!(app.credential_problem(), missing);
    }

    #[test]
    fn first_run_and_explicit_views_keep_their_own_routes() {
        for access in [(false, false), (true, true)] {
            assert_eq!(
                Readiness::check(false, Some(access)).on_launch(Page::Bar),
                Page::Keys
            );
            for page in [Page::Settings, Page::About] {
                for key in [false, true] {
                    assert_eq!(Readiness::check(key, Some(access)).on_launch(page), page);
                }
            }
        }
    }
}
