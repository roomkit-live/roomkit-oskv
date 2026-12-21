//! A window is explicitly selected for one submitted question. The model
//! receives its contents and can only propose a click when explicitly enabled.
mod click;
use crate::config::Result;
pub use click::Click;
use click::Controls;
pub use roomkit_tools_computer_use::ComputerWindow as Window;
use roomkit_tools_computer_use::{
    ComputerBackend, ComputerInspectWindowInput, ComputerInspectWindowResult,
    ComputerListWindowsInput, CuaDriver,
};
use tokio_util::sync::CancellationToken;

const NO_DRIVER: &str = "Install Cua Driver to ask about a window.";
pub const NO_LIST: &str = "Cannot list windows. Check Cua Driver and accessibility access.";
const CHANGED: &str = "The window changed or closed. Choose it again.";
const UNREADABLE: &str = "No accessible text. Check accessibility access or choose another window.";
const NO_IMAGE: &str = "Window capture unavailable. Try again without the screenshot.";
const INCOMPLETE: &str =
    "Window text was truncated. Try a smaller window or turn off click requests.";
const MAX_BYTES: usize = 16_384;

pub struct Selection {
    pub window: Window,
    pub screenshot: bool,
    pub allow_click: bool,
}

pub struct Observation {
    pub text: String,
    pub image_url: Option<String>,
    pub truncated: bool,
    pub controls: Option<Controls>,
}

pub async fn list(cancel: &CancellationToken) -> Result<Vec<Window>> {
    let driver = CuaDriver::detect_local().ok_or(NO_DRIVER)?;
    windows(&driver, cancel).await
}

async fn windows(driver: &dyn ComputerBackend, cancel: &CancellationToken) -> Result<Vec<Window>> {
    let mut windows = driver
        .list_windows(ComputerListWindowsInput {}, cancel)
        .await
        .map_err(|_| NO_LIST)?
        .data
        .windows;
    // Local Cua handles are pid:window_id. Exclude our own overlay windows.
    let own = format!("{}:", std::process::id());
    windows.retain(|w| !w.window_id.starts_with(&own) && !w.title.trim().is_empty());
    Ok(windows)
}

impl Selection {
    pub async fn read(self, cancel: &CancellationToken) -> Result<Observation> {
        let driver = CuaDriver::detect_local().ok_or(NO_DRIVER)?;
        let current = windows(&driver, cancel).await?;
        let request = self.request(&current)?;
        let state = driver.inspect_window(request, cancel).await.map_err(|_| {
            if self.screenshot {
                NO_IMAGE
            } else {
                UNREADABLE
            }
        })?;
        let mut observation = self.extract(state.data)?;
        if self.allow_click {
            observation.controls = Some(Controls {
                window: self.window,
                driver: Box::new(driver),
            });
        }
        Ok(observation)
    }

    fn request(&self, current: &[Window]) -> Result<ComputerInspectWindowInput> {
        if !current.contains(&self.window) {
            return Err(CHANGED);
        }
        Ok(ComputerInspectWindowInput {
            window_id: self.window.window_id.clone(),
            include_screenshot: self.screenshot,
            coordinate_grid: false,
        })
    }

    fn extract(&self, state: ComputerInspectWindowResult) -> Result<Observation> {
        if self.window.window_id != state.window_id {
            return Err(CHANGED);
        }
        let image_url = if self.screenshot {
            Some(state.screenshot.ok_or(NO_IMAGE)?.data_url())
        } else {
            None
        };
        let mut text = state.accessibility_tree;
        let truncated = state.truncated || text.len() > MAX_BYTES;
        if self.allow_click && truncated {
            return Err(INCOMPLETE);
        }
        text.truncate(text.floor_char_boundary(MAX_BYTES));
        if image_url.is_none() && text.trim().is_empty() {
            return Err(UNREADABLE);
        }
        Ok(Observation {
            text,
            image_url,
            truncated,
            controls: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection() -> Selection {
        Selection {
            window: Window {
                window_id: "12:34".into(),
                application: Some("Calendar".into()),
                title: "Schedule".into(),
            },
            screenshot: false,
            allow_click: false,
        }
    }

    #[test]
    fn reject_closed_renamed_or_reassigned_windows() {
        let s = selection();
        assert!(s.request(&[]).is_err());
        let mut w = s.window.clone();
        let request = s.request(std::slice::from_ref(&w)).unwrap();
        assert!(!request.include_screenshot && !request.coordinate_grid);
        w.title = "Private".into();
        assert!(s.request(&[w.clone()]).is_err());
        w.title = s.window.title.clone();
        w.application = None;
        assert!(s.request(&[w]).is_err());
    }

    #[test]
    fn require_the_expected_window_and_requested_media_and_bound_unicode_text() {
        let mut s = selection();
        let mut state = ComputerInspectWindowResult {
            window_id: s.window.window_id.clone(),
            accessibility_tree: String::new(),
            truncated: false,
            screenshot: None,
        };
        assert!(s.extract(state.clone()).is_err());
        state.accessibility_tree = "été".repeat(MAX_BYTES);
        let obs = s.extract(state.clone()).unwrap();
        assert!(obs.truncated && obs.text.len() <= MAX_BYTES && obs.image_url.is_none());
        s.allow_click = true;
        assert_eq!(s.extract(state.clone()).err(), Some(INCOMPLETE));
        s.allow_click = false;
        state.window_id = "12:35".into();
        assert_eq!(s.extract(state.clone()).err(), Some(CHANGED));
        state.window_id = s.window.window_id.clone();
        s.screenshot = true;
        assert_eq!(s.extract(state).err(), Some(NO_IMAGE));
    }
}
