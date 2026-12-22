//! A portal session belongs to the app. Its frame reader belongs to one
//! active request. Revocation invalidates pending input as well as capture.
mod display;
mod focus;
mod input;
mod inspect;
mod pointer;
mod portal;
mod video;

use crate::{cause::report, config::Result};
pub use display::shared_display;
pub use focus::{
    focused_pid, front, has_keyboard, key_held, register, restore, take_focus, voice_panel,
};
use futures_util::StreamExt;
pub use input::{Ongoing, Travel, send};
pub(crate) use inspect::system_item;
pub(super) use inspect::{button_labels, focused_labels};
use portal::Portal;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
pub use video::Capture;

pub(super) fn gnome() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .is_ok_and(|s| s.split(':').any(|d| d.eq_ignore_ascii_case("GNOME")))
}

enum Access {
    Missing,
    Pending,
    Granted(Arc<Portal>),
    Failed(&'static str),
}
static ACCESS: Mutex<Access> = Mutex::new(Access::Missing);

fn current() -> Result<Arc<Portal>> {
    match &*ACCESS.lock().unwrap() {
        Access::Granted(desktop) => Ok(desktop.clone()),
        _ => Err("No recent image. Check screen access."),
    }
}

pub fn access() -> (bool, bool) {
    let granted = current().is_ok();
    (granted, granted)
}

pub fn access_hint() -> &'static str {
    match *ACCESS.lock().unwrap() {
        Access::Pending => "Confirm sharing in the system dialog.",
        Access::Failed(error) => error,
        _ => "Turn on Allow Remote Interaction before sharing the screen.",
    }
}

pub fn resume() {
    if !focus::available() {
        *ACCESS.lock().unwrap() =
            Access::Failed("Desktop control requires a local X11 or XWayland bar.");
        return;
    }
    if portal::saved_token().is_some() {
        request(true);
    }
}

pub fn request(_: bool) {
    if !focus::available() {
        return;
    }
    let mut state = ACCESS.lock().unwrap();
    if matches!(*state, Access::Granted(_) | Access::Pending) {
        return;
    }
    *state = Access::Pending;
    crate::runtime().spawn(async {
        let pending = Portal::connect(portal::saved_token());
        let result = tokio::time::timeout(Duration::from_secs(120), pending)
            .await
            .unwrap_or_else(|_| Err(report("portal", "timeout", "Desktop sharing timed out.")));
        let (desktop, mut closed) = match result {
            Ok(session) => session,
            Err(reason) => {
                timing!("OSKV portal · access failed · {reason}");
                *ACCESS.lock().unwrap() = Access::Failed(reason);
                return;
            }
        };
        timing!("OSKV portal · granted");
        *ACCESS.lock().unwrap() = Access::Granted(Arc::new(desktop));
        tokio::select! {
            _=closed.next()=>{},
            _=inspect::observe()=> {closed.next().await;}
        }
        timing!("OSKV portal · session closed");
        inspect::reset();
        *ACCESS.lock().unwrap() = Access::Missing;
    });
}

pub fn restore_desktop() -> bool {
    false
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::bar_window;
