//! A named accessibility action is bound to the window and text observed
//! for one turn. The model cannot specify a window, driver or delivery mode.
use super::{CHANGED, Observation, Window, windows};
use crate::{
    config::Result,
    confirmation::{Confirmation, Observed, consequence_label},
    i18n::tr,
    telemetry::Trace,
};
use roomkit_tools_computer_use::{
    ComputerActInput, ComputerAction, ComputerBackend, ComputerDeliveryMode,
    ComputerInspectWindowInput, ComputerObservation,
};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const INVALID: &str = "No matching clickable control. Gesture cancelled.";
const UNCERTAIN: &str = "Click not confirmed. Check the window before trying again.";

pub struct Click {
    pub row: u32,
    pub label: String,
    pub confirmation: Option<Confirmation>,
}

pub struct Controls {
    pub(super) window: Window,
    pub(super) driver: Box<dyn ComputerBackend>,
}

impl Click {
    fn review_label(&self, window: &Window, tree: &str) -> Result<String> {
        if !matches_control(tree, self.row, &self.label)
            || !displayable(&window.title)
            || window
                .application
                .as_deref()
                .is_some_and(|app| !displayable(app))
        {
            return Err(INVALID);
        }
        let observed = Observed::from_label(&self.label);
        let consequence = consequence_label(self.confirmation.as_ref(), observed)?;
        let mut label = format!("{} « {} »", tr("Click"), self.label);
        if let Some(detail) = consequence {
            label.push_str(&format!(" · {detail}"));
        }
        if let Some(app) = &window.application {
            label.push_str(&format!(" · {app}"));
        }
        label.push_str(&format!(" · {}", window.title));
        Ok(label)
    }
}

fn displayable(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= 512
        && !text.chars().any(|c| {
            c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

// Cua exposes named rows as e.g. - [0] button "Open" [actions=[click]].
// Require the actual action and a unique match in the original snapshot.
// RoomKit checks the row and name again when obtaining a fresh element token.
fn matches_control(tree: &str, row: u32, label: &str) -> bool {
    if !displayable(label) {
        return false;
    }
    let mut matching = tree.lines().filter_map(|line| named_row(line, label));
    matches!(matching.next(), Some((index, true)) if index == row)
        && matching.next().is_none()
        && tree
            .lines()
            .filter(|line| row_parts(line).is_some_and(|(index, _)| index == row))
            .count()
            == 1
}

fn row_parts(line: &str) -> Option<(u32, &str)> {
    let line = line.trim();
    let (index, content) = line
        .strip_prefix("- ")
        .unwrap_or(line)
        .strip_prefix('[')?
        .split_once("] ")?;
    Some((index.parse().ok()?, content))
}

fn named_row(line: &str, label: &str) -> Option<(u32, bool)> {
    let (index, content) = row_parts(line)?;
    let quoted = &content[content.find('"')?..];
    let mut strings = serde_json::Deserializer::from_str(quoted).into_iter::<String>();
    if strings.next()?.ok()? != label {
        return None;
    }
    let attributes = &quoted[strings.byte_offset()..];
    let clickable = attributes
        .split_once("[actions=[")
        .and_then(|(_, actions)| actions.split_once("]]"))
        .is_some_and(|(actions, _)| actions.split(',').any(|a| a.trim() == "click"));
    Some((index, clickable))
}

impl Observation {
    pub fn click(
        self,
        click: Click,
        cancel: &CancellationToken,
        trace: &Trace,
        approve: impl FnOnce(String) -> Result<()>,
    ) -> Result<String> {
        let controls = self.controls.ok_or(INVALID)?;
        let label = click.review_label(&controls.window, &self.text)?;
        {
            let _review = trace.stage("approval");
            approve(label)?;
        }
        crate::runtime().block_on(controls.apply(click, &self.text, cancel, trace))
    }
}

impl Controls {
    async fn recheck(&self, original: &str, cancel: &CancellationToken) -> Result<()> {
        let current = windows(self.driver.as_ref(), cancel).await?;
        if !current.contains(&self.window) {
            return Err(CHANGED);
        }
        let request = ComputerInspectWindowInput {
            window_id: self.window.window_id.clone(),
            include_screenshot: false,
            coordinate_grid: false,
        };
        let state = self
            .driver
            .inspect_window(request, cancel)
            .await
            .map_err(|_| CHANGED)?
            .data;
        if state.window_id != self.window.window_id
            || state.truncated
            || state.accessibility_tree != original
        {
            return Err(CHANGED);
        }
        Ok(())
    }

    async fn apply(
        self,
        click: Click,
        original: &str,
        cancel: &CancellationToken,
        trace: &Trace,
    ) -> Result<String> {
        let check = trace.stage("validate");
        tokio::time::timeout(Duration::from_secs(3), self.recheck(original, cancel))
            .await
            .map_err(|_| CHANGED)??;
        drop(check);
        if cancel.is_cancelled() {
            return Err("Gesture cancelled.");
        }
        let input = ComputerActInput {
            window_id: self.window.window_id.clone(),
            delivery_mode: Some(ComputerDeliveryMode::Background),
            action: ComputerAction::ClickElement {
                row: click.row,
                name: click.label,
            },
            observe: Some(ComputerObservation::Tree),
        };
        let _dispatch = trace.stage("dispatch");
        trace.mark("input.begin");
        let receipt = self
            .driver
            .act(input, cancel)
            .await
            .map_err(|_| UNCERTAIN)?
            .data;
        if receipt.window_id != self.window.window_id {
            return Err(UNCERTAIN);
        }
        trace.input("click", true, false);
        let changed = receipt.observation.is_some_and(|after| {
            after.window_id == self.window.window_id
                && !after.truncated
                && !after.accessibility_tree.trim().is_empty()
                && after.accessibility_tree != original
        });
        let message = if changed {
            "Click sent. The window content changed."
        } else {
            "Approved click sent once. I couldn't check the result on screen."
        };
        Ok(tr(message).into())
    }
}

#[cfg(test)]
mod tests;
