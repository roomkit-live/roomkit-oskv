//! Direct2D shapes in the logical points of a scene.
//! The software renderer never loses its device, unlike a graphics card.
use super::super::scene::*;
use super::text::Fonts;
use eframe::egui::{Color32, Pos2, Rect, Stroke, vec2};
use std::cell::RefCell;
use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct2D::{Common::*, *},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
                DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC, HGDIOBJ, SelectObject,
            },
        },
    },
    core::Result,
};

/// The pixels of one window: BGRA rows from the top, premultiplied by alpha.
pub(super) struct Image {
    pub dc: HDC,
    pub size: (i32, i32),
    bitmap: HBITMAP,
    previous: HGDIOBJ,
}

impl Image {
    pub fn new(size: (i32, i32)) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0,
                // Negative height: rows run top to bottom.
                biHeight: -size.1,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: Drop releases both objects. The bitmap stays selected into
        // the device context until then.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &raw mut bits, None, 0)
                .inspect_err(|_| {
                    let _ = DeleteDC(dc);
                })?;
            let previous = SelectObject(dc, bitmap.into());
            Ok(Self {
                dc,
                size,
                bitmap,
                previous,
            })
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: `new` created these objects, released here once.
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub(super) struct Renderer {
    shapes: ID2D1Factory,
    fonts: Fonts,
    target: ID2D1DCRenderTarget,
    round: ID2D1StrokeStyle,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        // SAFETY: the structures outlive the calls that read them.
        unsafe {
            let shapes: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = shapes.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            })?;
            // Subpixel antialiasing needs an opaque background.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let round = shapes.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;
            Ok(Self {
                shapes,
                fonts: Fonts::new()?,
                target,
                round,
            })
        }
    }

    pub fn draw(&self, scene: &Scene, scale: f32, image: &Image) -> Result<()> {
        let bounds = RECT {
            right: image.size.0,
            bottom: image.size.1,
            ..Default::default()
        };
        let canvas = Drawing {
            on: self,
            result: RefCell::new(Ok(())),
        };
        // SAFETY: `image` keeps its device context alive while it is bound.
        unsafe {
            self.target.BindDC(image.dc, &bounds)?;
            self.target.SetDpi(96. * scale, 96. * scale);
            self.target.BeginDraw();
            self.target.Clear(None);
            scene.paint(&canvas);
            self.target.EndDraw(None, None)?;
        }
        canvas.result.into_inner()
    }

    fn brush(&self, color: Color32) -> Result<ID2D1SolidColorBrush> {
        let [r, g, b, a] = color
            .to_srgba_unmultiplied()
            .map(|value| f32::from(value) / 255.);
        // SAFETY: the color is a local during the call.
        unsafe {
            self.target
                .CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None)
        }
    }

    // The fade of egui's shadow, as a stack of faint shapes.
    fn shadow(&self, bounds: Rect, radius: f32) -> Result<()> {
        const STEPS: u8 = 8;
        let blur = f32::from(SHADOW.blur);
        let alpha = f32::from(SHADOW.color.a()) / 255.;
        let layer = 1. - (1. - alpha).powf(1. / f32::from(STEPS));
        let brush = self.brush(Color32::BLACK)?;
        let bounds = bounds.translate(vec2(SHADOW.offset[0].into(), SHADOW.offset[1].into()));
        // SAFETY: drawing calls between BeginDraw and EndDraw.
        unsafe {
            brush.SetOpacity(layer);
            for step in 0..STEPS {
                let grow = blur * (0.5 - (f32::from(step) + 0.5) / f32::from(STEPS));
                let shape = rounded(bounds.expand(grow), radius + grow);
                self.target.FillRoundedRectangle(&shape, &brush);
            }
        }
        Ok(())
    }
}

fn rectangle(rect: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: rect.left(),
        top: rect.top(),
        right: rect.right(),
        bottom: rect.bottom(),
    }
}

fn rounded(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rectangle(rect),
        radiusX: radius,
        radiusY: radius,
    }
}

// Its `point` also serves as the vector that other calls take. That type
// belongs to a crate OSKV does not depend on directly.
fn ellipse(center: Pos2, radius: f32) -> D2D1_ELLIPSE {
    let mut ellipse = D2D1_ELLIPSE {
        radiusX: radius,
        radiusY: radius,
        ..Default::default()
    };
    ellipse.point.X = center.x;
    ellipse.point.Y = center.y;
    ellipse
}

/// A scene being drawn. It keeps the first failure for the end of the frame.
struct Drawing<'a> {
    on: &'a Renderer,
    result: RefCell<Result<()>>,
}

impl Drawing<'_> {
    fn keep(&self, drawn: Result<()>) {
        let mut result = self.result.borrow_mut();
        if result.is_ok() {
            *result = drawn;
        }
    }

    fn reply(&self, scene: &Scene) -> Result<()> {
        let Renderer { target, .. } = self.on;
        let text = self.on.fonts.caption(&scene.caption, scene.wrap_width())?;
        let bubble = scene.bubble(text.size()?);
        let origin = bubble.text.min;
        text.color_code(&self.on.brush(CODE)?)?;
        let code = text.code(origin)?;
        let (white, tint, ink) = (
            self.on.brush(Color32::WHITE)?,
            self.on.brush(TINT)?,
            self.on.brush(INK)?,
        );
        self.on.shadow(bubble.bounds, bubble.radius())?;
        // SAFETY: drawing calls between BeginDraw and EndDraw.
        unsafe {
            target.FillRoundedRectangle(&rounded(bubble.bounds, bubble.radius()), &white);
            target.PushAxisAlignedClip(&rectangle(bubble.clip), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            for line in code {
                target.FillRectangle(&rectangle(line), &tint);
            }
            target.DrawTextLayout(
                ellipse(origin, 0.).point,
                &text.layout,
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
            target.PopAxisAlignedClip();
        }
        Ok(())
    }

    fn pill(&self, scene: &Scene, label: &str) -> Result<()> {
        let Renderer { target, .. } = self.on;
        let text = self.on.fonts.label(label)?;
        let badge = scene.badge(text.size()?);
        let shape = rounded(badge.bounds, f32::from(Badge::RADIUS));
        let line = Badge::stroke();
        // SAFETY: drawing calls between BeginDraw and EndDraw.
        unsafe {
            target.FillRoundedRectangle(&shape, &self.on.brush(Badge::fill())?);
            target.DrawRoundedRectangle(&shape, &self.on.brush(line.color)?, line.width, None);
            target.FillEllipse(
                &ellipse(badge.dot, Badge::DOT_RADIUS),
                &self.on.brush(CYAN)?,
            );
            target.DrawTextLayout(
                ellipse(badge.text.min, 0.).point,
                &text.layout,
                &self.on.brush(Color32::WHITE)?,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    fn polygon(&self, points: &[Pos2]) -> Result<ID2D1PathGeometry> {
        let points: Vec<_> = points.iter().map(|&p| ellipse(p, 0.).point).collect();
        // SAFETY: the sink is closed before the geometry is used.
        unsafe {
            let shape = self.on.shapes.CreatePathGeometry()?;
            let sink = shape.Open()?;
            sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&points[1..]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            Ok(shape)
        }
    }
}

impl Canvas for Drawing<'_> {
    fn caption(&self, scene: &Scene) {
        self.keep(self.reply(scene));
    }

    fn circle(&self, center: Pos2, radius: f32, fill: Color32, stroke: Stroke) {
        let shape = ellipse(center, radius);
        let Renderer { target, .. } = self.on;
        // SAFETY: drawing calls between BeginDraw and EndDraw.
        let draw = || unsafe {
            target.FillEllipse(&shape, &self.on.brush(fill)?);
            target.DrawEllipse(&shape, &self.on.brush(stroke.color)?, stroke.width, None);
            Ok(())
        };
        self.keep(draw());
    }

    fn arrow(&self, points: [Pos2; 4], fill: Color32, outline: Stroke, edge: Stroke) {
        let Renderer { target, round, .. } = self.on;
        let draw = || {
            let shape = self.polygon(&points)?;
            // SAFETY: drawing calls between BeginDraw and EndDraw.
            unsafe {
                for line in [outline, edge] {
                    target.DrawGeometry(&shape, &self.on.brush(line.color)?, line.width, round);
                }
                target.FillGeometry(&shape, &self.on.brush(fill)?, None);
            }
            Ok(())
        };
        self.keep(draw());
    }

    fn badge(&self, scene: &Scene, label: &str) {
        self.keep(self.pill(scene, label));
    }
}

#[cfg(test)]
mod tests;
