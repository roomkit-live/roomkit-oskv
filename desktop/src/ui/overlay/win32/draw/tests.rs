use super::*;
use crate::caption::Caption;
use eframe::egui::pos2;
use std::time::Instant;
use windows::Win32::Graphics::Gdi::{BITMAP, GdiFlush, GetObjectW};

const AREA: Rect = Rect {
    min: Pos2::ZERO,
    max: pos2(1920., 1040.),
};

/// The drawn pixels as [blue, green, red, alpha].
struct Pixels {
    data: Vec<[u8; 4]>,
    size: (i32, i32),
    scale: f32,
}

impl Pixels {
    fn draw(scene: &Scene, scale: f32) -> Self {
        let size = scene.frame.size() * scale;
        let size = (size.x.ceil() as i32, size.y.ceil() as i32);
        let image = Image::new(size).unwrap();
        // Draw twice: a frame leaves nothing in the next one.
        let renderer = Renderer::new().unwrap();
        renderer.draw(scene, scale, &image).unwrap();
        renderer.draw(scene, scale, &image).unwrap();
        // SAFETY: the bitmap holds width × height pixels of four bytes, and
        // GDI has finished with them.
        let data = unsafe {
            let _ = GdiFlush();
            let mut info = BITMAP::default();
            let read = GetObjectW(
                image.bitmap.into(),
                size_of::<BITMAP>() as i32,
                Some((&raw mut info).cast()),
            );
            assert_ne!(read, 0);
            let count = (size.0 * size.1) as usize;
            std::slice::from_raw_parts(info.bmBits.cast::<[u8; 4]>(), count).to_vec()
        };
        Self { data, size, scale }
    }

    fn at(&self, point: Pos2) -> [u8; 4] {
        let (x, y) = (point.x * self.scale, point.y * self.scale);
        self.data[y as usize * self.size.0 as usize + x as usize]
    }

    fn within(&self, rect: Rect) -> impl Iterator<Item = [u8; 4]> + '_ {
        let rect = rect * self.scale;
        self.data.iter().enumerate().filter_map(move |(i, pixel)| {
            let (x, y) = (i as i32 % self.size.0, i as i32 / self.size.0);
            rect.contains(pos2(x as f32 + 0.5, y as f32 + 0.5))
                .then_some(*pixel)
        })
    }
}

fn reply(source: &str) -> Scene {
    let mut caption = Caption::default();
    caption.finish(source.into(), false);
    caption.advance(Instant::now(), true);
    let bar = Rect::from_min_size(pos2(700., 40.), vec2(500., 60.));
    Scene::reply(pos2(600., 600.), AREA, caption.styled(), "Replying", bar)
}

#[test]
fn soft_edges_keep_their_transparency() {
    let tip = pos2(600., 600.);
    for scale in [1., 1.5, 2.] {
        for shared in [true, false] {
            let scene = Scene::pointer(tip, AREA, "Working", shared, 1.);
            let pixels = Pixels::draw(&scene, scale);
            assert_eq!(pixels.at(Pos2::ZERO), [0; 4], "the margin is not clear");
            assert!(pixels.data.iter().any(|p| p[3] == 255 || p[3] == 247));
            assert!(pixels.data.iter().any(|p| (1..200).contains(&p[3])));
            // Windows adds the background to premultiplied colors.
            assert!(
                pixels
                    .data
                    .iter()
                    .all(|p| p[..3].iter().all(|c| *c <= p[3]))
            );
        }
    }
}

#[test]
fn a_reply_is_an_opaque_bubble_with_a_light_shadow() {
    let scene = reply("Hello");
    let pixels = Pixels::draw(&scene, 1.);
    let size = Renderer::new()
        .unwrap()
        .fonts
        .caption(&scene.caption, scene.wrap_width())
        .unwrap()
        .size()
        .unwrap();
    let bubble = scene.bubble(size).bounds;
    assert_eq!(pixels.at(bubble.center_top() + vec2(0., 4.)), [255; 4]);
    assert!(
        pixels.within(bubble).any(|p| p[3] == 255 && p[2] < 60),
        "no text in the bubble"
    );
    let below = Rect::from_min_size(bubble.center_bottom() + vec2(-10., 1.), vec2(20., 3.));
    assert!(
        pixels
            .within(below)
            .all(|p| p[..3] == [0; 3] && (1..=SHADOW.color.a()).contains(&p[3]))
    );
}

#[test]
fn code_is_tinted_after_characters_of_several_units() {
    // Each emoji takes two UTF-16 units and four UTF-8 bytes.
    let scene = reply("🎉🎉 é `code` and **bold** ~~old~~ *new*");
    let fonts = Fonts::new().unwrap();
    let text = fonts.caption(&scene.caption, scene.wrap_width()).unwrap();
    let origin = scene.bubble(text.size().unwrap()).text.min;
    let code = text.code(origin).unwrap();
    assert_eq!(code.len(), 1);
    let start = fonts
        .caption(&reply("🎉🎉 é").caption, scene.wrap_width())
        .unwrap()
        .size()
        .unwrap();
    assert!((code[0].left() - origin.x - start.x).abs() < 8.);
    let pixels = Pixels::draw(&scene, 1.);
    let [r, g, b, a] = TINT.to_array();
    assert!(pixels.within(code[0]).any(|p| p == [b, g, r, a]));
}
