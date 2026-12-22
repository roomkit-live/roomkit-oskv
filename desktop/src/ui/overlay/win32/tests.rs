use super::*;
use crate::{action::Surfaces, platform::capture_source, ui::overlay::scene::CYAN};
use std::time::{Duration, Instant};
use windows::Win32::{
    Graphics::{
        Dwm::DwmFlush,
        Gdi::{GetDC, GetPixel, ReleaseDC},
    },
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, WindowFromPoint},
    },
};

fn on_screen(point: POINT) -> Color32 {
    // SAFETY: the device context of the screen is released after one read.
    unsafe {
        let _ = DwmFlush();
        let screen = GetDC(None);
        let [r, g, b, _] = GetPixel(screen, point.x, point.y).0.to_le_bytes();
        ReleaseDC(None, screen);
        Color32::from_rgb(r, g, b)
    }
}

#[test]
#[ignore = "requires an interactive desktop"]
fn the_user_sees_the_pointer_and_the_model_does_not() {
    // As winit does for OSKV. Otherwise Windows scales coordinates.
    // SAFETY: a predefined context, for this thread only.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let tip = pos2(400., 300.);
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1000., 700.));
    let scene = Scene::pointer(tip, area, "Click", false, 1.);
    let renderer = Renderer::new().unwrap();
    let mut surface = Surface::new().unwrap();
    assert!(surface.show(&renderer, scene, 1.).unwrap());
    // A point inside the arrow.
    let inside = POINT { x: 408, y: 312 };
    let start = Instant::now();
    while on_screen(inside) != CYAN {
        let seen = on_screen(inside);
        assert!(start.elapsed() < Duration::from_secs(2), "shows {seen:?}");
    }
    // SAFETY: WindowFromPoint takes a point by value.
    assert_ne!(unsafe { WindowFromPoint(inside) }, surface.window);

    let mut capture = capture_source();
    let screen = capture(0).unwrap();
    assert!(matches!(screen.surfaces, Surfaces::Listed));
    // Screenshots use logical pixels.
    // SAFETY: no pointer arguments.
    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let logical = |value: i32| value as u32 * screen.pixels.width() / width as u32;
    let seen = screen
        .pixels
        .get_pixel(logical(inside.x), logical(inside.y));
    assert_ne!(seen.0, CYAN.to_array()[..3]);
    drop(capture);
    surface.hide();
}
