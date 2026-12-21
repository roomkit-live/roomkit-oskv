use super::*;
use crate::{
    action::{Action, ActionExt},
    confirmation::Observed,
    frames::LiveScreen,
};
use std::{thread::sleep, time::Instant};
use x11rb::{
    connection::Connection,
    protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass},
    rust_connection::RustConnection,
};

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

fn test_bar() -> (RustConnection, u32) {
    let (x, screen) = x11rb::connect(None).unwrap();
    let root = x.setup().roots[screen].root;
    let window = x.generate_id().unwrap();
    x.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        root,
        200,
        50,
        300,
        60,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )
    .unwrap()
    .check()
    .unwrap();
    focus::attach(window).unwrap();
    (x, window)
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
    sleep(Duration::from_millis(500));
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

    assert_eq!(front(), None);
    restore(None);
    wait_for(|| front().is_some());
    assert!(front().is_some());
    let video = LiveScreen::start(Default::default());
    let reader = video.reader();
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
        assert_ne!(frame.screen.pixels.get_pixel(5, 5).0, [0; 3]);
        let observed = Observed::detect(&action);
        if let Some(point) = action.point() {
            let mut travel = None;
            while !Travel::advance(&mut travel, point).unwrap() {
                sleep(Duration::from_millis(10));
            }
        }
        action
            .begin(target, action.control(&frame.screen), observed)
            .unwrap();
        sleep(Duration::from_millis(200));
    }
    let events = std::fs::read_to_string(home.join("events")).unwrap();
    assert_eq!(events, "clicked\nBonjour été\nTest\n");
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
