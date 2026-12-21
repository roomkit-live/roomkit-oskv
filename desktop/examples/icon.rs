//! Render the four RoomKit tiles at each native macOS icon size.
use image::{Rgba, RgbaImage};
use std::path::Path;

fn distance(x: f32, y: f32, width: f32, r: f32) -> f32 {
    let a = x.abs() - width + r;
    let b = y.abs() - width + r;
    a.max(0.).hypot(b.max(0.)) + a.max(b).min(0.) - r
}

fn pixel(u: f32, v: f32, scale: f32) -> Rgba<u8> {
    let (x, y) = (u - 0.5, v - 0.5);
    let edge = distance(x, y, 0.409, 0.182);
    let shadow = distance(x, y - 0.021, 0.404, 0.18);
    let cover = |d: f32| (0.5 - d * scale).clamp(0., 1.);
    let light = (1. - (u * 0.45 + v * 0.55)).clamp(0., 1.);
    let mut color = [14. + 23. * light, 22. + 29. * light, 42. + 56. * light];
    let mut blend = |tint: [f32; 3], alpha: f32| {
        for (c, t) in color.iter_mut().zip(tint) {
            *c += alpha * (t - *c)
        }
    };
    blend(
        [141., 163., 227.],
        cover((edge + 0.004).abs() - 0.004) * light * 0.65,
    );
    let ring = distance(x, y, 0.288, 0.122);
    blend([165., 180., 252.], cover((ring + 0.019).abs() - 0.019));
    for (idx, tile) in [
        [34., 211., 238.],
        [165., 180., 252.],
        [99., 102., 241.],
        [73., 76., 165.],
    ]
    .into_iter()
    .enumerate()
    {
        let d = distance(
            x + 0.099 - 0.198 * (idx % 2) as f32,
            y + 0.099 - 0.198 * (idx / 2) as f32,
            0.076,
            0.022,
        );
        blend(tile, cover(d));
    }
    let alpha = cover(edge);
    let bg = (1. - shadow.max(0.) * 25.).max(0.).powi(2) * 0.27;
    let a = alpha + bg * (1. - alpha);
    let rgb = color.map(|c| (c * alpha / a.max(0.001)) as u8);
    Rgba([rgb[0], rgb[1], rgb[2], (255. * a) as u8])
}
fn main() {
    let dest = std::env::args().nth(1).expect("output iconset directory");
    for base in [16, 32, 128, 256, 512] {
        for (scale, suffix) in [(1, ""), (2, "@2x")] {
            let dim = base * scale;
            let f = dim as f32;
            let out = RgbaImage::from_fn(dim, dim, |x, y| {
                pixel((x as f32 + 0.5) / f, (y as f32 + 0.5) / f, f)
            });
            out.save(Path::new(&dest).join(format!("icon_{base}x{base}{suffix}.png")))
                .unwrap();
        }
    }
}
