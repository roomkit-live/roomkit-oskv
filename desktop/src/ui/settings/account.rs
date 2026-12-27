//! One browser attempt at a time. Keep the callback and tokens in RoomKit Auth.
use super::*;
use crate::chatgpt;
use futures_util::FutureExt;
use tokio::{sync::oneshot, task::JoinHandle};

pub(crate) struct AccountTask {
    browser: Option<oneshot::Receiver<String>>,
    task: JoinHandle<Result<()>>,
}

impl AccountTask {
    fn sign_in(id: Option<String>) -> Self {
        let (send, receive) = oneshot::channel();
        let task = crate::runtime().spawn(async move {
            chatgpt::sign_in(id.as_deref(), |url| {
                send.send(url).map_err(|_| "Sign-in cancelled.")
            })
            .await
        });
        Self {
            browser: Some(receive),
            task,
        }
    }

    fn sign_out(id: String) -> Self {
        Self {
            browser: None,
            task: crate::runtime().spawn(async move { chatgpt::sign_out(&id).await }),
        }
    }

    pub(crate) fn cancel_login(&mut self) {
        if self.browser.take().is_some() {
            self.task.abort();
        }
    }
}

impl Drop for AccountTask {
    fn drop(&mut self) {
        self.cancel_login();
    }
}

impl App {
    pub(crate) fn poll_account(&mut self, ctx: &Context) {
        let Some(pending) = &mut self.credentials.account_task else {
            return;
        };
        if let Some(browser) = &mut pending.browser
            && let Ok(url) = browser.try_recv()
            && self.page == Page::OpenAI
        {
            ctx.open_url(OpenUrl::new_tab(url));
        }
        let Some(result) = (&mut pending.task).now_or_never() else {
            return;
        };
        self.credentials.account_task = None;
        self.credentials.account = chatgpt::account();
        self.typed = Default::default();
        self.settings.listing = None;
        self.settings.models.clear();
        self.notice = self
            .credentials
            .account
            .as_ref()
            .err()
            .copied()
            .or_else(|| match result {
                Ok(result) => result.err(),
                Err(error) if error.is_cancelled() => None,
                Err(_) => Some("Could not connect to ChatGPT. Please try again."),
            });
    }

    pub(super) fn account_row(&mut self, ui: &mut Ui, row: Rect) {
        if self.demo() {
            value(ui, row, tr("Demo"), SECONDARY);
            return;
        }
        let slot = |width| {
            Rect::from_center_size(
                row.right_center() - vec2(16. + width / 2., 0.),
                vec2(width, 34.),
            )
        };
        if let Some(pending) = &mut self.credentials.account_task {
            if pending.browser.is_some() {
                if button(ui, slot(110.), tr("Cancel"), Kind::Normal) {
                    pending.cancel_login();
                }
            } else {
                value(ui, row, tr("Working"), ACCENT);
            }
            return;
        }
        match &self.credentials.account {
            Ok(Some(account)) => {
                let end = slot(135.);
                if button(ui, end, tr("Sign out"), Kind::Normal) {
                    self.credentials.account_task = Some(AccountTask::sign_out(account.id.clone()));
                } else if button(
                    ui,
                    end.translate(vec2(-195., 0.)).with_max_x(end.left() - 10.),
                    tr("Sign in again"),
                    Kind::Normal,
                ) {
                    self.credentials.account_task =
                        Some(AccountTask::sign_in(Some(account.id.clone())));
                }
            }
            Ok(None) => {
                if button(ui, slot(234.), tr("Sign in with ChatGPT"), Kind::Primary) {
                    self.credentials.account_task = Some(AccountTask::sign_in(None));
                }
            }
            Err(_) => {
                if button(ui, slot(124.), tr("Retry"), Kind::Normal) {
                    self.credentials.account = chatgpt::account();
                    self.notice = self.credentials.account.as_ref().err().copied();
                }
            }
        }
        if self.credentials.account_task.is_some() {
            self.notice = None;
        }
    }

    pub(super) fn account_label(&self) -> &'static str {
        if self
            .credentials
            .account_task
            .as_ref()
            .is_some_and(|task| task.browser.is_some())
        {
            return tr("Continue in your browser.");
        }
        match &self.credentials.account {
            Ok(Some(account)) if !account.connected => tr("Sign in again"),
            Ok(Some(account)) if !account.plan_usage => tr("Plan access required"),
            Ok(Some(_)) => tr("Using your ChatGPT plan"),
            Ok(None) => tr("Use your ChatGPT plan"),
            Err(error) => tr(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registration_takes_priority_even_if_it_needs_reauthorization() {
        let mut app = App::initialize(None, Page::OpenAI, None, None);
        let mut account = roomkit_auth::Account {
            id: "test".into(),
            email: None,
            connected: true,
            plan_usage: true,
        };
        app.credentials.account = Ok(Some(account.clone()));
        assert!(app.configured());
        app.credentials.openai_key = Ok(true);
        account.plan_usage = false;
        app.credentials.account = Ok(Some(account.clone()));
        assert!(!app.configured());
        account.connected = false;
        app.credentials.account = Ok(Some(account));
        assert!(!app.configured());
        app.credentials.account = Err("Unavailable");
        assert!(!app.configured());
        app.credentials.account = Ok(None);
        assert!(app.configured());
    }

    #[test]
    fn a_login_opens_its_browser_url_once_across_repaints() {
        let mut app = App::initialize(None, Page::OpenAI, None, None);
        let (send, receive) = oneshot::channel();
        app.credentials.account_task = Some(AccountTask {
            browser: Some(receive),
            task: crate::runtime().spawn(std::future::pending()),
        });
        let ctx = Context::default();
        let mut frame = || {
            run_frame(&ctx, RawInput::default(), |ui| app.poll_account(ui))
                .platform_output
                .commands
                .into_iter()
                .filter_map(|command| match command {
                    OutputCommand::OpenUrl(open) => Some(open.url),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(frame().is_empty());
        let url = "http://127.0.0.1:1/start";
        send.send(url.into()).unwrap();
        assert_eq!(frame(), [url]);
        assert!(frame().is_empty());
    }

    #[test]
    fn leaving_settings_cancels_a_pending_browser_attempt() {
        let mut app = App::initialize(None, Page::OpenAI, None, None);
        let (send, receive) = oneshot::channel();
        let task = crate::runtime().spawn(std::future::pending());
        app.credentials.account_task = Some(AccountTask {
            browser: Some(receive),
            task,
        });
        app.navigate(Page::Bar);
        assert!(send.send("unused".into()).is_err());
        let mut pending = app.credentials.account_task.take().unwrap();
        assert!(
            crate::runtime()
                .block_on(&mut pending.task)
                .unwrap_err()
                .is_cancelled()
        );
    }
}
