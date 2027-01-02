//! The whole path on a real GNOME session, from a gesture to the application.
use super::*;
use crate::{
    action::{ActionExt, Change, Control, Surfaces},
    confirmation::Observed,
    delivery::{Delivery, InputReceipt, Origin, Request, Step, Surroundings},
    frames::LiveScreen,
    session::FOCUS,
};
use roomkit_tools_foreground::raw_window_handle::{RawWindowHandle, XcbWindowHandle};
use std::{num::NonZeroU32, thread::sleep, time::Instant};
use x11rb::{
    connection::Connection,
    properties::{WmHints, WmSizeHints, WmSizeHintsSpecification},
    protocol::{
        Event,
        xproto::{
            AtomEnum, ColormapAlloc, ConfigureWindowAux, ConnectionExt, CreateWindowAux, EventMask,
            PropMode, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

#[track_caller]
fn wait_for(condition: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(
            Instant::now() < until,
            "desktop did not reach the expected state"
        );
        sleep(Duration::from_millis(30));
    }
}

fn press(key: &str) -> Action {
    Action::Press { key: key.into() }
}

fn text(text: &str) -> Action {
    Action::Type { text: text.into() }
}

fn start(
    action: &Action,
    pid: i32,
    control: Option<Control>,
    observed: Option<Observed>,
) -> Delivery {
    Delivery::new(Request {
        action: action.clone(),
        control,
        observed,
        secret: None,
        name: None,
        pid,
        display: None,
        first_in_call: true,
        created: Instant::now(),
        trace: Default::default(),
        origin: Origin::Task(std::sync::mpsc::channel().0),
    })
}

// Like the UI thread, with nothing in the way.
fn deliver(
    action: &Action,
    pid: i32,
    control: Option<Control>,
    observed: Option<Observed>,
) -> Result<InputReceipt> {
    let mut delivery = start(action, pid, control, observed);
    loop {
        match delivery.advance(&Surroundings::default())? {
            Step::Wait(pause) => sleep(pause),
            Step::Sent(receipt) => return Ok(receipt),
        }
    }
}

// Like the real bar, a window with an alpha channel and no title bar. Mutter
// adds its own shadow or frame to any other kind, and reparents a framed
// window that becomes a dock.
fn test_bar() -> (RustConnection, u32) {
    bar_window(200, 50)
}

fn attach(desktop: &LocalForeground, window: u32) -> bool {
    let window = XcbWindowHandle::new(NonZeroU32::new(window).unwrap());
    desktop.attach_window(RawWindowHandle::Xcb(window), false)
}

/// An unmapped bar window like OSKV's own, registered as the bar.
pub(crate) fn bar_window(left: i16, top: i16) -> (RustConnection, u32) {
    let (x, screen) = x11rb::connect(None).unwrap();
    let screen = &x.setup().roots[screen];
    let argb = screen
        .allowed_depths
        .iter()
        .find(|depth| depth.depth == 32)
        .unwrap()
        .visuals[0]
        .visual_id;
    let colormap = x.generate_id().unwrap();
    x.create_colormap(ColormapAlloc::NONE, colormap, screen.root, argb)
        .unwrap()
        .check()
        .unwrap();
    let window = x.generate_id().unwrap();
    x.create_window(
        32,
        window,
        screen.root,
        left,
        top,
        300,
        60,
        0,
        WindowClass::INPUT_OUTPUT,
        argb,
        // XWayland shows nothing before the first pixels.
        &CreateWindowAux::new()
            .background_pixel(0xff20_4080)
            .border_pixel(0)
            .colormap(colormap)
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::BUTTON_PRESS),
    )
    .unwrap()
    .check()
    .unwrap();
    let hints = x
        .intern_atom(false, b"_MOTIF_WM_HINTS")
        .unwrap()
        .reply()
        .unwrap()
        .atom;
    const DECORATIONS: u32 = 2;
    x.change_property32(
        PropMode::REPLACE,
        window,
        hints,
        hints,
        &[DECORATIONS, 0, 0, 0, 0],
    )
    .unwrap()
    .check()
    .unwrap();
    assert!(attach(&DESKTOP, window));
    (x, window)
}

fn check_handoff(x: &RustConnection, window: u32) {
    let atom = |name: &[u8]| x.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let state = atom(b"_NET_WM_STATE");
    let attention = atom(b"_NET_WM_STATE_DEMANDS_ATTENTION");
    let above = atom(b"_NET_WM_STATE_ABOVE");
    assert_eq!(front(), None);
    restore(None);
    wait_for(|| front().is_some());
    let properties = x
        .get_property(false, window, state, AtomEnum::ATOM, 0, 64)
        .unwrap()
        .reply()
        .unwrap();
    assert!(
        !properties.value32().unwrap().any(|a| a == attention),
        "returning focus requested a GNOME attention banner"
    );
    assert!(
        properties.value32().unwrap().any(|a| a == above),
        "the bar lost its always-on-top state"
    );
    let hints = WmHints::get(x, window)
        .unwrap()
        .reply()
        .unwrap()
        .unwrap_or_default();
    assert_ne!(
        hints.input,
        Some(false),
        "the bar must still accept keyboard input"
    );
}

fn exercise_bar(x: &RustConnection, window: u32) {
    sleep(Duration::from_millis(500));
    // Move off the GNOME hot corner before leaving the overview.
    send(&Action::Move { x: 719, y: 411 }, 0, || Ok(())).unwrap();
    sleep(Duration::from_millis(300));
    send(&press("escape"), 0, || Ok(())).unwrap(); // exit GNOME overview
    sleep(Duration::from_millis(700));
    x.map_window(window).unwrap().check().unwrap();
    wait_for(|| x.get_input_focus().unwrap().reply().unwrap().focus == window);
    check_handoff(x, window);

    // A real click must restore keyboard focus for the next request.
    let root = x.get_geometry(window).unwrap().reply().unwrap().root;
    let display = x.get_geometry(root).unwrap().reply().unwrap();
    let (left, top) = origin(x, window);
    let (px, py) = (
        (left as u32 + 150) * 1440 / u32::from(display.width),
        (top as u32 + 30) * 900 / u32::from(display.height),
    );
    let click = Action::Click { x: px, y: py };
    // The bar was mapped again. Mutter must show it and place the pointer on it.
    send(&Action::Move { x: px, y: py }, 0, || Ok(())).unwrap();
    wait_for(|| {
        let pointer = x.query_pointer(window).unwrap().reply().unwrap();
        (0..300).contains(&pointer.win_x) && (0..60).contains(&pointer.win_y)
    });
    wait_for(|| Observed::detect(&click).is_none());
    exercise_voice_controls(x, window, &click);
    deliver(&click, front().unwrap(), None, None).unwrap();
    wait_for(|| x.get_input_focus().unwrap().reply().unwrap().focus == window);
    check_handoff(x, window);
}

fn origin(x: &RustConnection, window: u32) -> (i16, i16) {
    let root = x.get_geometry(window).unwrap().reply().unwrap().root;
    let point = x.translate_coordinates(window, root, 0, 0);
    let point = point.unwrap().reply().unwrap();
    (point.dst_x, point.dst_y)
}

fn exercise_voice_controls(x: &RustConnection, window: u32, click: &Action) {
    let initial = origin(x, window);
    let target = front().unwrap();
    while x.poll_for_event().unwrap().is_some() {}
    voice_panel(true);
    for _ in 0..3 {
        deliver(click, target, None, None).unwrap();
        sleep(Duration::from_millis(100));
        restore(Some(target));
        sleep(Duration::from_millis(180));
        assert_eq!(
            origin(x, window),
            initial,
            "the voice bar moved under the pointer"
        );
        let mut received = false;
        while let Some(event) = x.poll_for_event().unwrap() {
            match event {
                Event::ButtonPress(_) => received = true,
                Event::UnmapNotify(_) => panic!("microphone click hid the bar"),
                _ => {}
            }
        }
        assert!(received, "the voice control must receive the click");
        assert_eq!(front(), Some(target), "microphone click changed focus");
    }
    voice_panel(false);
}

// Stopping in the middle of a long text keeps what was typed and leaves no key
// down. Until then, the UI thread gets its turn between two steps.
fn exercise_interrupted_typing(home: &std::path::Path) {
    let pid = front().unwrap();
    let long = "0123456789abcdef".repeat(64);
    deliver(&press("cmd+a"), pid, None, None).unwrap();
    let mut typing = start(&text(&long), pid, None, None);
    for _ in 0..3 {
        let begin = Instant::now();
        let step = typing.advance(&Surroundings::default()).unwrap();
        assert!(matches!(step, Step::Wait(_)), "typed at once");
        assert!(begin.elapsed() < Duration::from_millis(200));
    }
    drop(typing);
    deliver(&press("return"), pid, None, None).unwrap();
    let typed = || {
        let events = std::fs::read_to_string(home.join("events")).unwrap();
        events.lines().nth(3).map(str::to_owned)
    };
    wait_for(|| typed().is_some());
    let typed = typed().unwrap();
    assert!(!typed.is_empty() && typed.len() < long.len());
    assert!(long.starts_with(&typed), "unexpected text: {typed}");
    // The next check compares images. Let the field finish drawing.
    sleep(Duration::from_millis(200));
}

// The application stops answering for a second in the middle of a text. The
// next space waits for it, and the text is complete at the end.
fn exercise_busy_typing(home: &std::path::Path) {
    let pid = front().unwrap();
    let words = "some words ".repeat(20);
    deliver(&press("cmd+a"), pid, None, None).unwrap();
    let mut typing = start(&text(&words), pid, None, None);
    let mut step = typing.advance(&Surroundings::default()).unwrap();
    std::fs::write(home.join("freeze"), []).unwrap();
    while let Step::Wait(pause) = step {
        sleep(pause);
        let begin = Instant::now();
        step = typing.advance(&Surroundings::default()).unwrap();
        assert!(begin.elapsed() < Duration::from_millis(200));
    }
    deliver(&press("return"), pid, None, None).unwrap();
    wait_for(|| {
        let events = std::fs::read_to_string(home.join("events")).unwrap();
        events.lines().last() == Some(words.as_str())
    });
    // Leave a short text, whose changes stay at the left of the field.
    for action in [press("cmd+a"), text("Notes")] {
        deliver(&action, pid, None, None).unwrap();
    }
}

fn clicks(home: &std::path::Path) -> usize {
    let events = std::fs::read_to_string(home.join("events")).unwrap();
    events.lines().filter(|line| *line == "clicked").count()
}

// The field gives the keyboard to a “Delete” button before the end of a text.
// The space that follows would activate it.
fn exercise_moving_focus(home: &std::path::Path) {
    let pid = front().unwrap();
    let before = clicks(home);
    std::fs::write(home.join("advance"), []).unwrap();
    let words = text(&format!("{} notes", "0123456789".repeat(30)));
    assert_eq!(deliver(&words, pid, None, None), Err(STALE));
    sleep(Duration::from_millis(100));
    assert_eq!(clicks(home), before, "a space activated the button");
    std::fs::remove_file(home.join("advance")).unwrap();
    let field = Action::Click { x: 550, y: 675 };
    for action in [field, press("backspace")] {
        deliver(&action, pid, None, None).unwrap();
    }
    let button = Action::Click { x: 550, y: 225 };
    wait_for(|| Observed::detect(&button).is_none());
}

// A click proposed before the end of the sentence goes through the same path as
// a planned one, from the conversation to the application.
fn exercise_spoken_click(reader: &crate::frames::Reader, home: &std::path::Path) {
    let before = clicks(home);
    let frame = reader
        .latest(front().unwrap(), Some(Instant::now()))
        .unwrap();
    let click = Action::Click { x: 550, y: 225 };
    let (call, _words) = crate::dictation::Conversation::test_click(frame, click);
    let mut app = crate::ui::App::test_call(call);
    let ctx = eframe::egui::Context::default();
    let bar = eframe::egui::Rect::from_min_size([200., 50.].into(), [300., 60.].into());
    let until = Instant::now() + Duration::from_secs(5);
    while app.test_state().0.is_empty() {
        app.test_tick(&ctx, bar);
        let error = app.test_state().1;
        assert!(Instant::now() < until && error.is_empty(), "{error}");
        sleep(Duration::from_millis(8));
    }
    wait_for(|| clicks(home) == before + 1);
    // Give the keyboard back to the field.
    let field = Action::Click { x: 550, y: 675 };
    deliver(&field, front().unwrap(), None, None).unwrap();
    sleep(Duration::from_millis(200));
}

// The entry has the focus and stands for a recipient. Nothing but its pixels
// can tell that it changed.
fn exercise_review(x: &RustConnection, bar: u32, reader: &crate::frames::Reader) {
    let current = || {
        reader
            .latest(front().unwrap(), Some(Instant::now()))
            .unwrap()
    };
    let submit = Action::Click { x: 1100, y: 225 };
    let planned = current();
    let Surfaces::Composited { own } = &planned.screen.surfaces else {
        panic!("the portal does not list windows");
    };
    assert_eq!(own.len(), 1, "expected the bar alone: {own:?}");

    // OSKV's own window moves out of the way during a review.
    WmSizeHints {
        position: Some((WmSizeHintsSpecification::UserSpecified, 700, 500)),
        ..Default::default()
    }
    .set_normal_hints(x, bar)
    .unwrap()
    .check()
    .unwrap();
    let aux = ConfigureWindowAux::new().x(700).y(500);
    x.configure_window(bar, &aux).unwrap().check().unwrap();
    wait_for(|| current().screen.surfaces != planned.screen.surfaces);
    wait_for(|| {
        submit
            .review_change(&planned.screen, &current().screen, None)
            .is_none()
    });

    deliver(&text("!!!!"), front().unwrap(), None, None).unwrap();
    wait_for(|| {
        submit.review_change(&planned.screen, &current().screen, None) == Some(Change::Shared)
    });
    // The ordinary check allows as much, so it cannot protect a recipient.
    assert_eq!(
        submit.change(&planned.screen, &current().screen, None),
        None
    );
}

fn exercise_busy_application(home: &std::path::Path) {
    let click = Action::Click { x: 550, y: 225 };
    assert_eq!(Observed::settle(&click), None);
    std::fs::write(home.join("freeze"), []).unwrap();
    wait_for(|| !home.join("freeze").exists());
    assert_eq!(Observed::settle(&click), Some(Observed::Unread));
    wait_for(|| Observed::detect(&click).is_none());
}

// A Wayland application does not know the place of its window. The dialog is
// in the middle of the screen, partly under the bar moved by the review.
fn exercise_floating_window(home: &std::path::Path) {
    let observed = |x, y| Observed::settle(&Action::Click { x, y });
    let (beside_the_bar, under_the_bar) = ((640, 450), (750, 530));
    for (x, y) in [beside_the_bar, under_the_bar] {
        assert_eq!(observed(x, y), None);
    }
    std::fs::write(home.join("dialog"), []).unwrap();
    for (x, y) in [beside_the_bar, under_the_bar] {
        wait_for(|| observed(x, y) == Some(Observed::Delete));
    }
    assert_eq!(observed(550, 750), None);
    exercise_focused_button();

    // The menu opens over the button, in a window of its own.
    let (menu, rename, delete) = ((600, 258), (600, 294), (600, 320));
    assert_eq!(observed(menu.0, menu.1), None);
    assert_eq!(observed(rename.0, rename.1), Some(Observed::Delete));
    let (x, y) = menu;
    deliver(&Action::Click { x, y }, front().unwrap(), None, None).unwrap();
    wait_for(|| observed(rename.0, rename.1).is_none());
    assert_eq!(observed(delete.0, delete.1), Some(Observed::Delete));
    for y in (246..270).step_by(2) {
        assert_eq!(observed(menu.0, y), None, "menu bar at {y}");
    }
    send(&press("escape"), 0, || Ok(())).unwrap();
    std::fs::remove_file(home.join("dialog")).unwrap();
    wait_for(|| observed(beside_the_bar.0, beside_the_bar.1).is_none());
}

// The dialog gives the keyboard to its “Delete” button. A space activates a
// button like Enter, also inside a text.
fn exercise_focused_button() {
    for action in [press("return"), press("space"), text("Old notes")] {
        wait_for(|| Observed::settle(&action) == Some(Observed::Delete));
        DESKTOP.lose_focus_event();
        assert_eq!(Observed::settle(&action), Some(Observed::Delete));
    }
    for action in [press("tab"), press("escape"), text("Notes")] {
        assert_eq!(Observed::settle(&action), None);
    }
}

fn exercise_prompt_focus(x: &RustConnection, window: u32) {
    assert!(front().is_some());
    assert_eq!(has_keyboard(), Some(false));
    assert!(take_focus());
    wait_for(|| has_keyboard() == Some(true));
    check_handoff(x, window);
}

fn exercise_launcher(reader: &crate::frames::Reader, home: &std::path::Path) {
    let pid = front().unwrap();
    let before = reader.latest(pid, Some(Instant::now())).unwrap();
    let click = Action::Click { x: 32, y: 65 };
    // Change the window next to the dock while the planner is working.
    std::fs::write(home.join("refresh"), []).unwrap();
    wait_for(|| {
        let now = reader.latest(pid, Some(Instant::now())).unwrap();
        click.change(&before.screen, &now.screen, None) == Some(Change::Desktop)
    });
    let observed = Observed::detect(&click);
    let control = click.review_control(&before.screen, observed);
    let now = reader.latest(pid, Some(Instant::now())).unwrap();
    assert_eq!(
        click.change(&before.screen, &now.screen, None),
        Some(Change::Desktop)
    );
    assert_eq!(click.change(&before.screen, &now.screen, control), None);
    let Some(Control::SystemItem { point, item }) = control else {
        panic!("The launcher was not identified");
    };
    assert!(system_item((550, 225)).is_none());
    travel_to(point);
    let replaced = Some(Control::SystemItem {
        point,
        item: item ^ 1,
    });
    assert_eq!(deliver(&click, pid, replaced, observed), Err(STALE));
    deliver(&click, pid, control, observed).unwrap();
    if home.join("fixture.html").exists() {
        exercise_chrome(reader);
    } else {
        wait_for(|| home.join("opened").exists());
    }
}

fn travel_to(point: (u32, u32)) {
    let mut travel = Travel::to(point);
    while !travel.advance().unwrap() {
        sleep(Duration::from_millis(10));
    }
}

// The fixture encodes the scroll position of a pane in the lower right in
// its background color. A scroll delivered to the document cannot change it.
fn chrome_position(reader: &crate::frames::Reader) -> Option<u8> {
    let frame = reader.after_input(Instant::now()).unwrap();
    // Browser popups can obscure individual pixels at either scale.
    let mut counts = [0u16; 256];
    for pixel in frame.screen.pixels.pixels().step_by(19) {
        if let [red, 207, 164] = pixel.0 {
            let count = &mut counts[usize::from(red)];
            *count += 1;
            if *count == 5000 {
                return Some(red);
            }
        }
    }
    None
}

fn exercise_chrome(reader: &crate::frames::Reader) {
    wait_for(|| chrome_position(reader) == Some(16));
    for lines in [6, 6, -6] {
        let previous = chrome_position(reader).unwrap();
        let pid = front().unwrap();
        let scroll = Action::Scroll {
            x: 1050,
            y: 700,
            lines,
        };
        deliver(&scroll, pid, None, None).unwrap();
        wait_for(|| {
            chrome_position(reader).is_some_and(|current| {
                if lines > 0 {
                    current > previous
                } else {
                    current < previous
                }
            })
        });
        sleep(Duration::from_millis(350));
    }
}

// An earlier run of OSKV, which asked for access and has ended.
fn exercise_first_grant(window: u32) {
    let earlier = LocalForeground::new(host()).unwrap();
    assert!(attach(&earlier, window));
    earlier.request_access(Capability::Screen);
    assert!(earlier.access().pending);
    let until = Instant::now() + Duration::from_secs(20);
    while earlier.access().pending {
        assert!(Instant::now() < until, "no answer from the portal");
        sleep(Duration::from_millis(30));
    }
    assert_eq!(earlier.access().failure, None);
    let area = earlier.display().unwrap();
    assert_eq!((area.width / area.scale).round(), 1440.);
    assert_eq!((area.height / area.scale).round(), 900.);
    drop(earlier);
    assert!(saved_grant().unwrap().is_file());
    sleep(Duration::from_millis(350));
}

#[test]
#[ignore = "requires the private desktop created by scripts/test-linux-desktop.sh"]
fn isolated_portal() {
    assert_eq!(
        std::env::var("WAYLAND_DISPLAY").as_deref(),
        Ok("oskv-fixture")
    );
    assert_eq!(
        std::env::var("XDG_SESSION_ID").as_deref(),
        Ok("oskv-fixture")
    );
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    assert!(home.join("fixture").is_file());
    let (x, window) = test_bar();
    exercise_first_grant(window);

    // The fixture handles just one consent dialog. The next session has
    // to restore the grant without prompting again.
    resume();
    wait_for(|| access() == (true, true));
    let video = LiveScreen::start(Default::default());
    let reader = video.reader();
    wait_for(|| reader.after_input(Instant::now()).is_ok());
    exercise_bar(&x, window);
    let click = Action::Click { x: 550, y: 225 };
    let own = std::process::id().cast_signed();
    assert_eq!(deliver(&click, own, None, None), Err(FOCUS));
    for action in [
        click,
        Action::Click { x: 550, y: 675 },
        text("Bonjour été"),
        press("return"),
        press("cmd+a"),
        text("Test"),
        press("return"),
    ] {
        let target = front().unwrap();
        let frame = reader.latest(target, Some(Instant::now())).unwrap();
        assert_eq!(frame.screen.pixels.dimensions(), (1440, 900));
        assert_ne!(frame.screen.pixels.get_pixel(400, 225).0, [0; 3]);
        let observed = Observed::detect(&action);
        let control = action.control(&frame.screen);
        deliver(&action, target, control, observed).unwrap();
        sleep(Duration::from_millis(200));
    }
    let events = std::fs::read_to_string(home.join("events")).unwrap();
    assert_eq!(events, "clicked\nBonjour été\nTest\n");
    exercise_interrupted_typing(&home);
    exercise_moving_focus(&home);
    exercise_busy_typing(&home);
    exercise_spoken_click(&reader, &home);
    exercise_review(&x, window, &reader);
    exercise_busy_application(&home);
    exercise_floating_window(&home);
    exercise_prompt_focus(&x, window);
    if home
        .join(".local/share/applications/fixture-browser.desktop")
        .exists()
    {
        exercise_launcher(&reader, &home);
    }
    drop(video);
    assert!(DESKTOP.close_session());
    assert!(send(&Action::Move { x: 1, y: 1 }, 0, || Ok(())).is_err());
}
