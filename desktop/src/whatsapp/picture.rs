//! The picture sent to the phone: the screen, the target and one text.
use super::View;
use crate::cause::note;
use fast_image_resize::{
    FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer,
    images::{Image, ImageRef},
};
use image::{RgbImage, imageops};
use openh264::{
    OpenH264API,
    encoder::{BitRate, EncoderConfig, FrameRate, UsageType},
    formats::{RgbSliceU8, YUVBuffer},
};
use roomkit::video::{Overlay, OverlayPosition, OverlayRenderer, SUBTITLE_OVERLAY_ID};
use roomkit_providers_overlay::TextOverlayRenderer;
use std::error::Error;

// The largest picture of H.264 level 3.1, which every phone decodes.
const UPRIGHT: (u32, u32) = (1280, 720);
const LONG: (u32, u32) = (1440, 640);
const TEXT: usize = 240;
const RING: f32 = 26.;

/// WhatsApp shows the whole picture on a phone held upright. Held sideways, it
/// fills the display and cuts the rest. Displays go from 16:9 to 20:9, so the
/// picture gets the farther of the two and only its black bars are cut.
fn canvas((width, height): (u32, u32), sideways: bool) -> (u32, u32) {
    if sideways && width * LONG.1 < height * LONG.0 {
        LONG
    } else {
        UPRIGHT
    }
}

/// The size on the phone. Even, because the colors have half the resolution.
fn fit((width, height): (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let scale = (room.0 as f32 / width as f32)
        .min(room.1 as f32 / height as f32)
        .min(1.);
    let even = |side: u32| ((side as f32 * scale) as u32 & !1).max(2);
    (even(width), even(height))
}

pub(super) fn compose(
    renderer: &TextOverlayRenderer,
    screen: Option<&RgbImage>,
    view: &View,
    sideways: bool,
) -> Result<RgbImage, ()> {
    let shape = screen.map_or(UPRIGHT, RgbImage::dimensions);
    let canvas = canvas(shape, sideways);
    let (width, height) = fit(shape, canvas);
    let (mut picture, target) = match screen {
        Some(screen) => {
            let picture =
                shrink(screen, width, height).map_err(|error| note("whatsapp · resize", error))?;
            let scale = picture.width() as f32 / screen.width() as f32;
            let target = view
                .target
                .map(|(x, y)| (x as f32 * scale, y as f32 * scale));
            (picture, target)
        }
        None => (
            RgbImage::from_pixel(width, height, image::Rgb([20, 20, 36])),
            None,
        ),
    };
    if let Some(center) = target {
        ring(&mut picture, center);
    }
    caption(renderer, &mut picture, &view.text, target);
    if !sideways {
        return Ok(picture);
    }
    let mut whole = RgbImage::new(canvas.0, canvas.1);
    let (left, top) = ((canvas.0 - width) / 2, (canvas.1 - height) / 2);
    imageops::replace(&mut whole, &picture, left.into(), top.into());
    Ok(whole)
}

fn shrink(screen: &RgbImage, width: u32, height: u32) -> Result<RgbImage, Box<dyn Error>> {
    let mut picture = RgbImage::new(width, height);
    let source = ImageRef::new(
        screen.width(),
        screen.height(),
        screen.as_raw(),
        PixelType::U8x3,
    )?;
    let mut target = Image::from_slice_u8(width, height, &mut picture, PixelType::U8x3)?;
    let smooth = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear));
    Resizer::new().resize(&source, &mut target, &smooth)?;
    Ok(picture)
}

fn ring(picture: &mut RgbImage, (x, y): (f32, f32)) {
    let side = |center: f32, limit: u32| {
        let first = (center - RING - 2.).max(0.) as u32;
        first..((center + RING + 3.).max(0.) as u32).min(limit)
    };
    for row in side(y, picture.height()) {
        for column in side(x, picture.width()) {
            let distance = (column as f32 - x).hypot(row as f32 - y);
            // A dark edge keeps the ring visible on any window.
            let color = match (distance - RING).abs() {
                d if d <= 2.5 => [34, 211, 238],
                d if d <= 4.5 => [15, 23, 42],
                _ => continue,
            };
            picture.put_pixel(column, row, image::Rgb(color));
        }
    }
}

// The text leaves the target visible. Like the reply beside the mouse, a long
// one shows its latest words.
fn caption(
    renderer: &TextOverlayRenderer,
    picture: &mut RgbImage,
    text: &str,
    target: Option<(f32, f32)>,
) {
    if text.is_empty() {
        return;
    }
    let (width, height) = picture.dimensions();
    let low = target.is_some_and(|(_, y)| y > height as f32 / 2.);
    let mut layer = Overlay::new(SUBTITLE_OVERLAY_ID.into(), tail(text).into());
    layer.position = if low {
        OverlayPosition::TopCenter
    } else {
        OverlayPosition::BottomCenter
    };
    layer.style.insert("font_scale".into(), 1.2.into());
    if let Err(error) = renderer.render(picture, &layer, width, height) {
        note("whatsapp · text", error);
    }
}

fn tail(text: &str) -> &str {
    let count = text.chars().count();
    let Some((start, _)) = text.char_indices().nth(count.saturating_sub(TEXT)) else {
        return text;
    };
    if start == 0 {
        return text;
    }
    let rest = &text[start..];
    rest.split_once(char::is_whitespace)
        .map_or(rest, |(_, words)| words)
}

/// H.264 without FFmpeg, which the app would have to ship.
pub(super) struct Encoder(openh264::encoder::Encoder);

impl Encoder {
    pub(super) fn new() -> Result<Self, ()> {
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .max_frame_rate(FrameRate::from_hz(10.))
            .bitrate(BitRate::from_bps(1_500_000));
        openh264::encoder::Encoder::with_api_config(OpenH264API::from_source(), config)
            .map(Self)
            .map_err(failed)
    }

    /// Make the next picture complete, for a phone that missed one.
    pub(super) fn restart(&mut self) {
        self.0.force_intra_frame();
    }

    /// One access unit with its start codes. Empty if the encoder skipped it.
    pub(super) fn encode(&mut self, picture: &RgbImage) -> Result<Vec<u8>, ()> {
        let size = (picture.width() as usize, picture.height() as usize);
        let colors = YUVBuffer::from_rgb8_source(RgbSliceU8::new(picture.as_raw(), size));
        self.0
            .encode(&colors)
            .map(|picture| picture.to_vec())
            .map_err(failed)
    }
}

fn failed(error: openh264::Error) {
    note("whatsapp · encoder", error);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(width: u32, height: u32) -> RgbImage {
        RgbImage::from_pixel(width, height, image::Rgb([90, 90, 90]))
    }

    // The types of the NAL units, which follow a start code.
    fn units(data: &[u8]) -> Vec<u8> {
        data.windows(4)
            .filter(|bytes| bytes[..3] == [0, 0, 1])
            .map(|bytes| bytes[3] & 31)
            .collect()
    }

    #[test]
    fn any_display_fits_the_phone_with_even_sides() {
        for (size, expected) in [
            ((1512, 982), (1108, 720)),
            ((3840, 2160), (1280, 720)),
            ((1080, 1920), (404, 720)),
            ((801, 601), (800, 600)),
        ] {
            assert_eq!(fit(size, canvas(size, false)), expected);
        }
    }

    #[test]
    fn the_target_is_drawn_where_the_gesture_goes_and_stays_uncovered() {
        let text = TextOverlayRenderer::new().unwrap();
        let changed = |view: &View| {
            let before =
                compose(&text, Some(&screen(2560, 1440)), &View::default(), false).unwrap();
            let after = compose(&text, Some(&screen(2560, 1440)), view, false).unwrap();
            before
                .enumerate_pixels()
                .zip(after.pixels())
                .filter(|((_, _, a), b)| a != b)
                .map(|((x, y, _), _)| (x, y))
                .collect::<Vec<_>>()
        };
        for y in [200, 1300] {
            let target = Some((800, y));
            let ring = changed(&View {
                target,
                ..Default::default()
            });
            let near = |&(px, py): &(u32, u32)| {
                (px as f32 - 400.).hypot(py as f32 - y as f32 / 2.) < RING + 6.
            };
            assert!(!ring.is_empty() && ring.iter().all(near));
            let words = changed(&View {
                text: "Send a message to Marie".into(),
                target: None,
            });
            assert!(!words.is_empty());
            let both = changed(&View {
                text: "Send a message to Marie".into(),
                target,
            });
            let below = both.iter().filter(|p| !near(p)).all(|&(_, py)| py > 360);
            assert_eq!(below, y == 200, "the text is on the other half");
        }
    }

    #[test]
    fn a_phone_held_sideways_cuts_nothing_but_the_bars() {
        let text = TextOverlayRenderer::new().unwrap();
        // A laptop, a monitor, an ultrawide, a display on its side, no window.
        let screens = [(1512, 982), (1920, 1080), (3440, 1440), (1080, 1920)];
        let screens = screens.map(|(width, height)| Some(screen(width, height)));
        for screen in screens.iter().chain([&None]) {
            let picture = compose(&text, screen.as_ref(), &View::default(), true).unwrap();
            let (width, height) = picture.dimensions();
            // The limit of level 3.1, in macroblocks.
            assert!(width.div_ceil(16) * height.div_ceil(16) <= 3600);
            for display in [16. / 9., 19.5 / 9., 20. / 9.] {
                let shown = width as f32 / height as f32;
                let x = width as f32 * (1. - (display / shown).min(1.)) / 2.;
                let y = height as f32 * (1. - (shown / display).min(1.)) / 2.;
                let seen = |column: u32, row: u32| {
                    let near = |at: u32, cut: f32, side: u32| {
                        at as f32 + 1. >= cut && at as f32 <= side as f32 - cut
                    };
                    near(column, x, width) && near(row, y, height)
                };
                let lost = picture
                    .enumerate_pixels()
                    .filter(|(column, row, pixel)| pixel.0 != [0; 3] && !seen(*column, *row))
                    .count();
                assert_eq!(
                    lost,
                    0,
                    "{:?} on {display}",
                    screen.as_ref().map(|s| s.dimensions())
                );
            }
        }
    }

    #[test]
    fn a_long_reply_keeps_its_last_words() {
        assert_eq!(tail("Bonjour"), "Bonjour");
        let long = "été ".repeat(200) + "fin";
        let shown = tail(&long);
        assert!(shown.ends_with("fin") && shown.starts_with("été"));
        assert!(shown.chars().count() <= TEXT);
    }

    #[test]
    fn a_phone_can_join_at_the_first_picture_and_after_a_loss() {
        let mut encoder = Encoder::new().unwrap();
        let mut picture = screen(1108, 720);
        // Parameter sets then a complete picture.
        let first = units(&encoder.encode(&picture).unwrap());
        assert!(
            [7, 8, 5].iter().all(|unit| first.contains(unit)),
            "{first:?}"
        );
        ring(&mut picture, (300., 300.));
        assert!(!units(&encoder.encode(&picture).unwrap()).contains(&5));
        encoder.restart();
        let next = units(&encoder.encode(&picture).unwrap());
        assert!([7, 8, 5].iter().all(|unit| next.contains(unit)), "{next:?}");
        // Another display in the middle of a call.
        let resized = units(&encoder.encode(&screen(1280, 720)).unwrap());
        assert!(resized.contains(&5), "{resized:?}");
    }
}
