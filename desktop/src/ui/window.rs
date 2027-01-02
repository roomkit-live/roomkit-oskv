//! The one native window: its size, its level and its place for each page.
use super::*;

pub(super) const PAD: f32 = 12.;

impl Page {
    pub(super) fn level(self) -> WindowLevel {
        match self {
            Self::Bar | Self::Confirm => WindowLevel::AlwaysOnTop,
            _ => WindowLevel::Normal,
        }
    }

    pub(super) fn is_settings(self) -> bool {
        !matches!(
            self,
            Self::Bar | Self::Permissions | Self::Repair | Self::Confirm
        )
    }
}

pub fn size(page: Page) -> Vec2 {
    match page {
        Page::Bar => vec2(337., 70.),
        Page::Permissions => vec2(568., 258.),
        Page::Repair => vec2(568., 306.),
        Page::Confirm => vec2(224., 60.),
        _ => vec2(972., 666.),
    }
}

pub(super) fn drag_header(ctx: &Context, header: Rect, mouse: Pos2, area: Rect) {
    if let Some(grab) = ctx.input(|i| i.pointer.press_origin()) {
        let zoom = ctx.zoom_factor();
        let mut pos = mouse / zoom - grab.to_vec2();
        // Keep the header reachable above the Dock and below the menu bar.
        let top = area.top() / zoom - header.top();
        let bottom = area.bottom() / zoom - header.bottom();
        pos.y = pos.y.clamp(top, bottom.max(top));
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
    }
}

impl App {
    pub(super) fn dimensions(&self) -> Vec2 {
        match self.page {
            Page::Confirm => self
                .turn
                .approval
                .as_ref()
                .map_or(size(self.page), |p| p.size(self.in_call())),
            _ => size(self.page),
        }
    }

    pub(super) fn bar_anchor(&self, display: &Display) -> Pos2 {
        let placed = self.bar_pos.map(|p| p + vec2(size(Page::Bar).x * 0.5, 0.));
        placed
            // The place of the bar on one screen says nothing about another.
            .filter(|p| !self.preferences.follow_window || display.area.contains(*p))
            .unwrap_or(display.anchor())
    }

    /// OSKV works on another screen than before. The bar goes there, which also
    /// tells the user what the provider sees.
    fn changes_screen(&mut self, screen: Option<Rect>) -> bool {
        let working = self.turn.job.is_some() || self.in_call();
        self.preferences.follow_window
            && self.page == Page::Bar
            && working
            && std::mem::replace(&mut self.followed, screen) != screen
    }

    pub(super) fn drag_window(&self, handle: &Response) {
        // By the time a drag is recognized, AppKit may no longer have the
        // mouse-down event. Keep the original grab point under the pointer.
        if cfg!(target_os = "macos")
            && let Some((mouse, area)) = self
                .cursor
                .as_ref()
                .and_then(overlay::Cursor::mouse_and_work_area)
        {
            drag_header(&handle.ctx, handle.rect, mouse, area);
        } else if handle.drag_started_by(PointerButton::Primary) {
            handle.ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }

    // An approval needs the person, who can be on another desktop, such as that
    // of an application in full screen. The other pages stay where they are.
    pub(super) fn follow(&mut self) {
        if let Some(own) = &mut self.own {
            own.follow(self.page == Page::Confirm);
            self.hidden = !own.visible();
        }
    }

    // Replies avoid the bar's resting position, even while it dodges a target.
    pub(super) fn input_bounds(&self, ctx: &Context) -> Rect {
        let display = Display::controlled(ctx);
        let size = size(Page::Bar);
        Rect::from_min_size(display.place(size, self.bar_anchor(&display), None), size)
    }

    pub(super) fn layout(&mut self, ctx: &Context, reply_height: f32) {
        let display = Display::controlled(ctx);
        let current = ctx.input(|i| i.viewport().outer_rect);
        let mut next = self.dimensions() + vec2(0., reply_height);
        if self.page.is_settings() {
            next = next.min((display.area.size() - vec2(16., 56.)).max(vec2(820., 535.)));
        }
        let moves = self.changes_screen(platform::shared_display().map(|(area, _)| area));
        if !moves && self.previous_size == next && self.previous_target == self.turn.avoid {
            if self.page == Page::Bar
                && self.turn.avoid.is_none()
                && !self.in_call()
                && self.turn.job.is_none()
                && let Some(pos) = current
                && (pos.size() - next).length() < 1.
            {
                self.bar_pos = Some(pos.min)
            }
            return;
        }
        let pos = if let Some(prompt) = &self.turn.approval {
            prompt.position(&display, next)
        } else if matches!(self.page, Page::Bar | Page::Permissions | Page::Repair) {
            display.place(next, self.bar_anchor(&display), self.turn.avoid)
        } else {
            display.clamp(display.area.center() - next * 0.5, next)
        };
        // The same native window hosts settings, the bar and approvals.
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(self.page.level()));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(next));
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
        self.previous_size = next;
        self.previous_target = self.turn.avoid;
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_starts_at_the_top_center_and_respects_a_manual_move() {
        let ctx = Context::default();
        let mut app = App::initialize(None, Page::Bar, None, None);
        let screen = vec2(1920., 1080.);
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .monitor_size = Some(screen);

        let mut area = None;
        let initial = run_frame(&ctx, input.clone(), |ui| {
            app.layout(ui, 0.);
            area = Some(Display::controlled(ui).area);
        });
        let commands = &initial.viewport_output[&ViewportId::ROOT].commands;
        // Windows reports the real primary monitor even without a session.
        let area = area.unwrap();
        if !cfg!(target_os = "windows") {
            assert_eq!(area, Rect::from_min_size(Pos2::ZERO, screen));
        }
        let expected = pos2(area.center().x - size(Page::Bar).x / 2., area.top() + 32.);
        assert!(
            commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::OuterPosition(pos) if *pos == expected))
        );
        assert!(
            commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop)))
        );

        let moved = pos2(200., 150.);
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .outer_rect = Some(Rect::from_min_size(moved, size(Page::Bar)));
        let next = run_frame(&ctx, input, |ui| app.layout(ui, 0.));
        assert_eq!(app.bar_pos, Some(moved));
        assert!(
            !next.viewport_output[&ViewportId::ROOT]
                .commands
                .iter()
                .any(|cmd| matches!(cmd, ViewportCommand::OuterPosition(_)))
        );
    }
    #[test]
    fn the_bar_goes_to_the_screen_of_the_active_window_while_oskv_works() {
        let screen = |left| Rect::from_min_size(pos2(left, 0.), vec2(1920., 1080.));
        let mut app = App::initialize(None, Page::Bar, None, None);
        let [main, other] = [0., 1920.].map(|left| Display::test(screen(left), 1.));
        app.bar_pos = Some(pos2(300., 500.));
        let placed = app.bar_anchor(&main);
        // Without the option, only the edge of the screen stops the bar.
        assert_eq!(app.bar_anchor(&other), placed);
        assert!(!app.changes_screen(Some(screen(1920.))));

        app.preferences.follow_window = true;
        assert_eq!(app.bar_anchor(&main), placed);
        assert_eq!(app.bar_anchor(&other), other.anchor());
        // The user can click in both screens without moving it.
        assert!(!app.changes_screen(Some(screen(1920.))));
        app.turn.job = Some(Job::demo("work".into()));
        assert!(app.changes_screen(Some(screen(1920.))));
        assert!(!app.changes_screen(Some(screen(1920.))));
        assert!(app.changes_screen(Some(screen(0.))));
        app.page = Page::Experimental;
        assert!(!app.changes_screen(Some(screen(1920.))));
    }
}
