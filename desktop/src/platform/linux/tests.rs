use super::*;
use crate::{
    action::{Action, ActionExt, Change, Control, STALE, Surfaces},
    confirmation::Observed,
    frames::LiveScreen,
};
use std::{thread::sleep, time::Instant};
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

// Like the real bar, a window with an alpha channel and no title bar. Mutter
// adds its own shadow or frame to any other kind, and reparents a framed
// window that becomes a dock.
fn test_bar() -> (RustConnection, u32) {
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
        200,
        50,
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
    focus::attach(window).unwrap();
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
    send(&Action::Move { x: 719, y: 411 }, || Ok(())).unwrap();
    sleep(Duration::from_millis(300));
    send(
        &Action::Press {
            key: "escape".into(),
        },
        || Ok(()),
    )
    .unwrap(); // exit GNOME overview
    sleep(Duration::from_millis(700));
    x.map_window(window).unwrap().check().unwrap();
    wait_for(|| x.get_input_focus().unwrap().reply().unwrap().focus == window);
    check_handoff(x, window);

    // A real click must restore keyboard focus for the next request.
    let root = x.get_geometry(window).unwrap().reply().unwrap().root;
    let display = x.get_geometry(root).unwrap().reply().unwrap();
    let center = x
        .translate_coordinates(window, root, 150, 30)
        .unwrap()
        .reply()
        .unwrap();
    let click = Action::Click {
        x: center.dst_x as u32 * 1440 / u32::from(display.width),
        y: center.dst_y as u32 * 900 / u32::from(display.height),
    };
    exercise_voice_controls(x, window, &click);
    travel_to(click.point().unwrap());
    send(&click, || Ok(())).unwrap();
    wait_for(|| x.get_input_focus().unwrap().reply().unwrap().focus == window);
    check_handoff(x, window);
}

fn exercise_voice_controls(x: &RustConnection, window: u32, click: &Action) {
    let origin = || {
        let g = x.get_geometry(window).unwrap().reply().unwrap();
        let p = x
            .translate_coordinates(window, g.root, 0, 0)
            .unwrap()
            .reply()
            .unwrap();
        (p.dst_x, p.dst_y)
    };
    let initial = origin();
    let target = front().unwrap();
    while x.poll_for_event().unwrap().is_some() {}
    voice_panel(true);
    for _ in 0..3 {
        travel_to(click.point().unwrap());
        send(click, || Ok(())).unwrap();
        sleep(Duration::from_millis(100));
        restore(Some(target));
        sleep(Duration::from_millis(180));
        assert_eq!(origin(), initial, "the voice bar moved under the pointer");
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

    let edit = Action::Type {
        text: "!!!!".into(),
    };
    send(&edit, || Ok(())).unwrap();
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

    // The menu opens over the button, in a window of its own.
    let (menu, rename, delete) = ((600, 258), (600, 294), (600, 320));
    assert_eq!(observed(menu.0, menu.1), None);
    assert_eq!(observed(rename.0, rename.1), Some(Observed::Delete));
    travel_to(menu);
    let open = Action::Click {
        x: menu.0,
        y: menu.1,
    };
    send(&open, || Ok(())).unwrap();
    wait_for(|| observed(rename.0, rename.1).is_none());
    assert_eq!(observed(delete.0, delete.1), Some(Observed::Delete));
    for y in (246..270).step_by(2) {
        assert_eq!(observed(menu.0, y), None, "menu bar at {y}");
    }
    let close = Action::Press {
        key: "escape".into(),
    };
    send(&close, || Ok(())).unwrap();
    std::fs::remove_file(home.join("dialog")).unwrap();
    wait_for(|| observed(beside_the_bar.0, beside_the_bar.1).is_none());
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
    assert!(matches!(click.begin(pid, replaced, observed), Err(STALE)));
    click.begin(pid, control, observed).unwrap();
    if home.join("fixture.html").exists() {
        exercise_chrome(reader);
    } else {
        wait_for(|| home.join("opened").exists());
    }
}

fn travel_to(point: (u32, u32)) {
    let mut travel = None;
    while !Travel::advance(&mut travel, point).unwrap() {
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
        travel_to(scroll.point().unwrap());
        scroll.begin(pid, None, None).unwrap();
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
    let (portal, closed) = crate::runtime().block_on(Portal::connect(None)).unwrap();
    assert_eq!(portal.monitor.size, (1440, 900));
    assert!(portal::saved_token().is_some());
    drop((portal, closed));
    sleep(Duration::from_millis(350));

    // The fixture handles just one consent dialog. The next session has
    // to restore the grant without prompting again.
    let (x, window) = test_bar();
    resume();
    wait_for(|| access() == (true, true));
    let video = LiveScreen::start(Default::default());
    let reader = video.reader();
    reader.after_input(Instant::now()).unwrap();
    exercise_bar(&x, window);
    let click = Action::Click { x: 550, y: 225 };
    assert!(
        click
            .send_checked(std::process::id().cast_signed(), None, || true)
            .is_err()
    );
    for action in [
        click,
        Action::Click { x: 550, y: 675 },
        Action::Type {
            text: "Bonjour été".into(),
        },
        Action::Press {
            key: "return".into(),
        },
        Action::Press {
            key: "cmd+a".into(),
        },
        Action::Type {
            text: "Test".into(),
        },
        Action::Press {
            key: "return".into(),
        },
    ] {
        let target = front().unwrap();
        let frame = reader.latest(target, Some(Instant::now())).unwrap();
        assert_eq!(frame.screen.pixels.dimensions(), (1440, 900));
        assert_ne!(frame.screen.pixels.get_pixel(400, 225).0, [0; 3]);
        let observed = Observed::detect(&action);
        if let Some(point) = action.point() {
            travel_to(point);
        }
        action
            .begin(target, action.control(&frame.screen), observed)
            .unwrap();
        sleep(Duration::from_millis(200));
    }
    let events = std::fs::read_to_string(home.join("events")).unwrap();
    assert_eq!(events, "clicked\nBonjour été\nTest\n");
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
    let active = current().unwrap();
    crate::runtime().block_on(async {
        let session = zbus::Proxy::new(
            active.remote.connection(),
            "org.freedesktop.portal.Desktop",
            active.path.as_str(),
            "org.freedesktop.portal.Session",
        )
        .await
        .unwrap();
        session.call::<_, _, ()>("Close", &()).await.unwrap();
    });
    assert!(active.motion((1, 1)).is_err());
}
