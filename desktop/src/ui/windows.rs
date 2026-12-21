//! Local, on-demand window picker. No contents are read until submission.
use super::*;
use crate::observation::{self, Selection, Window};
use std::sync::mpsc::{self, Receiver};
use tokio_util::sync::CancellationToken;

pub(super) struct Picker {
    cancel: CancellationToken,
    pending: Receiver<Result<Vec<Window>>>,
    result: Option<Result<Vec<Window>>>,
    screenshot: bool,
    allow_click: bool,
}

impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Picker {
    fn open(ctx: Context) -> Self {
        let (tx, pending) = mpsc::channel();
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        crate::runtime().spawn(async move {
            if tx.send(observation::list(&token).await).is_ok() {
                ctx.request_repaint();
            }
        });
        Self {
            cancel,
            pending,
            result: None,
            screenshot: false,
            allow_click: false,
        }
    }

    fn show(&mut self, ui: &mut Ui) -> Option<Selection> {
        if self.result.is_none() {
            self.result = match self.pending.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(observation::NO_LIST)),
            };
        }
        ui.checkbox(
            &mut self.screenshot,
            tr("Also send a screenshot of this window"),
        );
        if self.screenshot {
            ui.label(
                RichText::new(tr("Some Wayland apps only support text."))
                    .font(body(12.))
                    .color(AMBER),
            );
        }
        ui.checkbox(
            &mut self.allow_click,
            tr("Let OSKV propose one click for my approval"),
        );
        ui.add_space(12.);
        let windows = match &self.result {
            Some(Ok(windows)) if !windows.is_empty() => windows,
            result => {
                let (message, color) = match result {
                    None => (tr("Loading…"), MUTED),
                    Some(Err(reason)) => (tr(reason), AMBER),
                    Some(Ok(_)) => (tr("No accessible windows found."), MUTED),
                };
                ui.colored_label(color, message);
                return None;
            }
        };
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for window in windows {
                    let name = window_label(window);
                    let row = Button::new(RichText::new(&name).font(body(14.)))
                        .min_size(vec2(ui.available_width(), 36.))
                        .fill(SLATE)
                        .corner_radius(9)
                        .truncate();
                    if ui.add(row).on_hover_text(name).clicked() {
                        return Some(Selection {
                            window: window.clone(),
                            screenshot: self.screenshot,
                            allow_click: self.allow_click,
                        });
                    }
                    ui.add_space(3.);
                }
                None
            })
            .inner
    }
}

fn window_label(window: &Window) -> String {
    let title = window
        .title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match window.application.as_deref() {
        Some(app) if !app.is_empty() && app != title => format!("{app} · {title}"),
        _ => title,
    }
}

impl App {
    pub(super) fn window_button(&mut self, ui: &mut Ui, area: Rect) {
        if let Some(selected) = &self.selection {
            let tip = format!(
                "{} · {}",
                tr("Remove window"),
                window_label(&selected.window)
            );
            let (icon, color) = if selected.allow_click {
                (Icon::Pointer, AMBER)
            } else {
                (Icon::Screen, CYAN)
            };
            if icon_btn(ui, area, &tip, icon, color, NAVY) {
                self.selection = None;
            }
        } else if icon_btn(
            ui,
            area,
            tr("Ask about a window"),
            Icon::Screen,
            CLEAR,
            LIGHT,
        ) {
            self.navigate(Page::Windows);
            self.picker = Some(Picker::open(ui.ctx().clone()));
        }
    }

    pub(super) fn choose_window(&mut self, ui: &mut Ui, bounds: Rect) {
        let content = bounds.shrink(22.);
        let close = Rect::from_center_size(bounds.right_top() + vec2(-31., 30.), Vec2::splat(30.));
        if icon_btn(ui, close, tr("Close"), Icon::Close, CLEAR, MUTED) {
            self.navigate(Page::Bar);
            return;
        }
        let mut inner = ui.new_child(UiBuilder::new().max_rect(content));
        inner.label(RichText::new(tr("Ask about a window")).font(title(20.)));
        inner.add_space(6.);
        let disclosure = tr(
            "OpenAI will receive the selected window’s accessible text with your next typed or spoken question only.",
        );
        inner.label(RichText::new(disclosure).font(body(14.)).color(MUTED));
        inner.add_space(12.);
        if let Some(picker) = &mut self.picker
            && let Some(selection) = picker.show(&mut inner)
        {
            self.navigate(Page::Bar);
            self.selection = Some(selection);
            ui.memory_mut(|memory| memory.request_focus(Id::new("command")));
        }
    }
}
