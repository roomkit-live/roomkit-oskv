//! The only path from an accepted gesture to the desktop. A planned gesture
//! and a click proposed while the user still speaks are both sent from here, by
//! the UI thread, in steps short enough to stop between two of them.
use crate::{
    action::{Action, ActionExt, Control, DisplayArea, STALE},
    config::Result,
    confirmation::Observed,
    platform::{self, Ongoing, Travel},
    session::FOCUS,
    telemetry::Trace,
};
use roomkit_tools_secrets::SecretValue;
use std::{
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

pub const EXPIRED: &str = "Gesture expired. No input sent.";
pub const OBSCURED: &str = "Area still obscured. Click cancelled.";

// The checks of the caller do not hold for longer.
const LIFETIME: Duration = Duration::from_millis(500);
const PAUSE: Duration = Duration::from_millis(8);

#[derive(Debug, PartialEq, Eq)]
pub enum InputReceipt {
    Sent,
    QuitRequested,
}

/// Who proposed a gesture.
pub enum Origin {
    /// A task that waits for the result.
    Task(Sender<Result<InputReceipt>>),
    /// The conversation, before the end of the sentence.
    Speech,
}

/// A gesture that passed its checks and can be sent once.
pub struct Request {
    pub action: Action,
    pub control: Option<Control>,
    pub observed: Option<Observed>,
    /// The value to type for [`Action::Fill`]. It exists only until it is sent.
    pub secret: Option<SecretValue>,
    /// The control under a click, as the application names it.
    pub name: Option<String>,
    pub pid: i32,
    /// The display of the image that the gesture was planned on.
    pub display: Option<DisplayArea>,
    pub first_in_call: bool,
    pub created: Instant,
    pub trace: Trace,
    pub origin: Origin,
}

/// What can hold a gesture back, as seen by the UI.
#[derive(Default)]
pub struct Surroundings {
    /// Why no input can be sent at all.
    pub refusal: Option<&'static str>,
    /// One of OSKV's windows is above the target.
    pub covered: bool,
    /// The drawn pointer has not reached the target.
    pub aiming: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Continue after this delay.
    Wait(Duration),
    Sent(InputReceipt),
}

/// A gesture on its way. Dropping it sends nothing more, and releases what it
/// holds down.
pub struct Delivery {
    pub request: Request,
    travel: Option<Travel>,
    ongoing: Option<Ongoing>,
    begun: bool,
}

impl Delivery {
    pub fn new(request: Request) -> Self {
        Self {
            request,
            travel: None,
            ongoing: None,
            begun: false,
        }
    }

    /// The input was handed to the system. If the gesture then stops, a part of
    /// it can have reached the application.
    pub fn begun(&self) -> bool {
        self.begun
    }

    /// The pointer is on its way along a stroke.
    pub fn draws(&self) -> bool {
        self.ongoing.is_some() && matches!(self.request.action, Action::Draw { .. })
    }

    #[cfg(test)]
    pub fn test_begun(mut self) -> Self {
        self.begun = true;
        self
    }

    /// Do the next part of the gesture.
    pub fn advance(&mut self, around: &Surroundings) -> Result<Step> {
        if let Some(reason) = around.refusal {
            return Err(reason);
        }
        self.request.check_focus()?;
        if self.ongoing.is_some() {
            return self.proceed();
        }
        self.request.check_display()?;
        if self.request.created.elapsed() > LIFETIME {
            return Err(if around.covered { OBSCURED } else { EXPIRED });
        }
        if around.covered {
            return Ok(Step::Wait(Duration::ZERO));
        }
        if let Some(point) = self.request.action.point() {
            let travel = self.travel.get_or_insert_with(|| Travel::to(point));
            if !travel.advance()? {
                return Ok(Step::Wait(PAUSE));
            }
        }
        if around.aiming {
            return Ok(Step::Wait(Duration::ZERO));
        }
        self.begin()
    }

    fn begin(&mut self) -> Result<Step> {
        // Only the writer can acknowledge a Quit. If the menu disappears
        // during travel, do not click the application underneath it.
        let quit = self.request.action.requests_quit(self.request.pid);
        self.begun = true;
        self.ongoing = self.request.start(quit)?;
        if self.ongoing.is_some() {
            return self.proceed();
        }
        // Only the Mac backend can verify that a process exited.
        Ok(self.sent(if quit && cfg!(target_os = "macos") {
            InputReceipt::QuitRequested
        } else {
            InputReceipt::Sent
        }))
    }

    fn proceed(&mut self) -> Result<Step> {
        let request = &self.request;
        let done = match &mut self.ongoing {
            Some(ongoing) => ongoing.poll(|| request.ready())?,
            None => true,
        };
        Ok(if done {
            self.sent(InputReceipt::Sent)
        } else {
            Step::Wait(PAUSE)
        })
    }

    fn sent(&self, receipt: InputReceipt) -> Step {
        let request = &self.request;
        request.trace.input(
            request.action.kind(),
            request.first_in_call,
            request.is_spoken(),
        );
        Step::Sent(receipt)
    }
}

impl Request {
    pub fn is_spoken(&self) -> bool {
        matches!(self.origin, Origin::Speech)
    }

    // Re-read the control after mouse travel, including for automatic inputs.
    // A newly appeared destructive button has no approval.
    fn start(&self, quit: bool) -> Result<Option<Ongoing>> {
        let Self { action, pid, .. } = self;
        // A task measures its own dispatch.
        let _span = self.is_spoken().then(|| self.trace.stage("dispatch"));
        self.trace.mark("input.begin");
        let check = || {
            self.check_focus()?;
            self.check_display()?;
            if quit && !action.requests_quit(*pid) {
                return Err(STALE);
            }
            Observed::still_cleared(self.observed, action)?;
            self.check_control()
        };
        match &self.secret {
            Some(secret) => platform::fill(secret, *pid, check),
            None => platform::send(action, *pid, check),
        }
    }

    // Whether the next part of a text can be sent. The keyboard can have moved to
    // a button or to a password field. False if the application is too busy to
    // tell.
    fn ready(&self) -> Result<bool> {
        self.check_focus()?;
        let answered = !matches!(self.action, Action::Type { .. })
            || Observed::recheck(self.observed, &self.action)?;
        // The answer takes time, and another application can come forward.
        self.check_focus()?;
        self.check_control()?;
        Ok(answered)
    }

    fn check_focus(&self) -> Result<()> {
        if platform::front() == Some(self.pid) {
            Ok(())
        } else {
            Err(FOCUS)
        }
    }

    // The window can move to another screen once its checks are done. The same
    // point is then somewhere else.
    fn check_display(&self) -> Result<()> {
        if platform::still_controls(self.display) {
            Ok(())
        } else {
            Err(STALE)
        }
    }

    fn check_control(&self) -> Result<()> {
        let current = match self.control {
            Some(Control::SystemItem { point, item }) => {
                self.action.point() == Some(point) && platform::system_item(point) == Some(item)
            }
            Some(Control::Keyboard { owner }) => {
                owner != Some(std::process::id().cast_signed()) && owner == platform::focused_pid()
            }
            Some(Control::Close { point, window }) => {
                platform::close_owner(point) == Some(window.owner)
            }
            Some(Control::Sheet {
                point,
                window,
                button,
            }) => {
                self.action.point() == Some(point)
                    && platform::sheet_button(point, &[window]) == Some((window, button))
            }
            Some(Control::Panel {
                point,
                window,
                item,
            }) => platform::panel_hit(point) == Some((window.owner, item)),
            None => true,
        };
        if current {
            return Ok(());
        }
        // The active application can change between the two checks.
        self.check_focus().and(Err(STALE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gesture_planned_on_another_screen_is_refused() {
        let mut request = Request {
            action: Action::Click { x: 12, y: 34 },
            control: None,
            observed: None,
            secret: None,
            name: None,
            pid: 5,
            display: None,
            first_in_call: true,
            created: Instant::now(),
            trace: Default::default(),
            origin: Origin::Speech,
        };
        // A system with a single controlled screen names none.
        assert_eq!(request.check_display(), Ok(()));
        request.display = Some(DisplayArea {
            left: -98_765.,
            top: 0.,
            width: 1920.,
            height: 1080.,
            scale: 1.,
        });
        assert_eq!(request.check_display(), Err(STALE));
    }
}
