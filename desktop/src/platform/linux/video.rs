//! One PipeWire reader per active request. The portal owns the consent,
//! including when there is no reader (idle bar or settings).
use super::{current, display, portal::Portal};
use crate::{
    action::{Screen, Surfaces},
    config::Result,
};
use image::RgbImage;
use pipewire as pw;
use pw::{
    loop_::Timeout,
    properties::properties,
    spa::{
        param::{
            ParamType,
            format::{FormatProperties as Field, MediaSubtype, MediaType},
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{self, Pod},
        utils::{Direction, SpaTypes},
    },
    stream::{StreamFlags, StreamListener, StreamRc, StreamState},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const FAILED: &str = "No recent image. Check screen access.";

#[derive(Default)]
pub struct Capture(Option<Reader>);

impl Capture {
    pub fn capture(&mut self, pid: i32) -> Result<Screen> {
        let portal = current()?;
        if self.0.is_none() {
            self.0 = Some(Reader::open(portal.clone()).ok_or(FAILED)?);
        }
        let reader = self.0.as_ref().ok_or(FAILED)?;
        if !Arc::ptr_eq(&reader.portal, &portal) {
            return Err(FAILED);
        }
        let pixels = reader.next().ok_or(FAILED)?;
        Ok(Screen {
            keyboard_owner: Some(pid),
            pixels,
            // The portal exposes composited pixels, never window identities.
            // Keep the whole-display and local pixel checks.
            surfaces: Surfaces::Composited {
                own: display::own_surfaces(&portal.monitor),
            },
            windows: Vec::new(),
            background: Vec::new(),
            panels: Vec::new(),
        })
    }
}

// Drop the listener before its stream and loop. All of them stay on
// LiveScreen's worker, including the callbacks fired by iterate().
struct Reader {
    _listener: StreamListener<VideoInfoRaw>,
    stream: StreamRc,
    main: pw::main_loop::MainLoopRc,
    latest: Rc<RefCell<Option<RgbImage>>>,
    portal: Arc<Portal>,
}

impl Reader {
    fn open(portal: Arc<Portal>) -> Option<Self> {
        pw::init();
        let fd = portal.open_video().ok()?;
        let main = pw::main_loop::MainLoopRc::new(None).ok()?;
        let context = pw::context::ContextRc::new(&main, None).ok()?;
        let core = context.connect_fd_rc(fd, None).ok()?;
        let stream = StreamRc::new(
            core,
            "OSKV",
            properties! {
                *pw::keys::MEDIA_TYPE => "Video",
                *pw::keys::MEDIA_CATEGORY => "Capture"
            },
        )
        .ok()?;
        let latest = Rc::new(RefCell::new(None));
        let destination = latest.clone();
        let size = portal.monitor.size;
        let source = portal.clone();
        let listener = stream
            .add_local_listener::<VideoInfoRaw>()
            .param_changed(|_, info, id, param| {
                if id == ParamType::Format.as_raw() {
                    *info = VideoInfoRaw::default();
                    if let Some(format) = param {
                        let _ = info.parse(format);
                    }
                }
            })
            .process(move |stream, info| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let Some(data) = buffer.datas_mut().first_mut() else {
                    return;
                };
                let chunk = data.chunk();
                if chunk.size() == 0 {
                    return;
                }
                let start = chunk.offset() as usize;
                let end = start + chunk.size() as usize;
                let stride = chunk.stride();
                let raw = info.size();
                if !source.pointer.bind((raw.width, raw.height)) {
                    *destination.borrow_mut() = None;
                    return;
                }
                *destination.borrow_mut() = data
                    .data()
                    .and_then(|bytes| bytes.get(start..end))
                    .and_then(|bytes| rgb(bytes, stride, info, size));
            })
            .register()
            .ok()?;
        let format = formats()?;
        stream
            .connect(
                Direction::Input,
                Some(portal.monitor.node),
                StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
                &mut [Pod::from_bytes(&format)?],
            )
            .ok()?;
        Some(Self {
            _listener: listener,
            stream,
            main,
            latest,
            portal,
        })
    }

    fn next(&self) -> Option<RgbImage> {
        let start = Instant::now();
        let mut ready = self.latest.borrow().is_some();
        loop {
            let timeout = if ready {
                Timeout::None
            } else {
                Timeout::Finite(Duration::from_millis(20))
            };
            let events = self.main.loop_().iterate(timeout);
            let state = self.stream.state();
            if events < 0 || matches!(state, StreamState::Error(_) | StreamState::Unconnected) {
                return None;
            }
            // Compositors only publish changes. Drain pending buffers before
            // reusing pixels from a quiet, still-streaming monitor.
            if state == StreamState::Streaming && self.latest.borrow().is_some() {
                if ready && (events == 0 || start.elapsed() > Duration::from_millis(30)) {
                    return self.latest.borrow().clone();
                }
                ready = true;
            } else {
                ready = false;
            }
            if start.elapsed() > Duration::from_secs(3) {
                return None;
            }
        }
    }
}

fn formats() -> Option<Vec<u8>> {
    let raw = pod::object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        pod::property!(Field::MediaType, Id, MediaType::Video),
        pod::property!(Field::MediaSubtype, Id, MediaSubtype::Raw),
        pod::property!(
            Field::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
    );
    Some(
        pod::serialize::PodSerializer::serialize(
            std::io::Cursor::new(Vec::new()),
            &pod::Value::Object(raw),
        )
        .ok()?
        .0
        .into_inner(),
    )
}

// The planner and accessibility hit tests share logical monitor coordinates.
// Only the portal writer converts them back to stream coordinates.
fn rgb(
    data: &[u8],
    stride: i32,
    info: &VideoInfoRaw,
    (width, height): (u32, u32),
) -> Option<RgbImage> {
    let size = info.size();
    let stride = usize::try_from(stride).ok()?;
    if size.width == 0
        || size.height == 0
        || size.width > 16384
        || size.height > 16384
        || stride < size.width as usize * 4
        || data.len() < stride.checked_mul(size.height as usize)?
    {
        return None;
    }
    let red = match info.format() {
        VideoFormat::BGRx | VideoFormat::BGRA => 2,
        VideoFormat::RGBx | VideoFormat::RGBA => 0,
        _ => return None,
    };
    let mut image = RgbImage::new(width, height);
    for (y, row) in image
        .as_mut()
        .chunks_exact_mut(width as usize * 3)
        .enumerate()
    {
        let offset = y * size.height as usize / height as usize * stride;
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let i = offset + (x * size.width as usize / width as usize) * 4;
            px.copy_from_slice(&[data[i + red], data[i + 1], data[i + 2 - red]]);
        }
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pw::spa::utils::Rectangle;

    #[test]
    fn hidpi_sampling_respects_padding_and_rejects_short_rows() {
        let mut info = VideoInfoRaw::default();
        info.set_format(VideoFormat::BGRx);
        info.set_size(Rectangle {
            width: 4,
            height: 4,
        });
        let mut bytes = vec![0; 80];
        bytes[48..52].copy_from_slice(&[12, 23, 34, 0]);
        let image = rgb(&bytes, 20, &info, (2, 2)).unwrap();
        assert_eq!(image.get_pixel(1, 1).0, [34, 23, 12]);
        assert!(rgb(&bytes, 15, &info, (2, 2)).is_none());
        assert!(rgb(&bytes[..79], 20, &info, (2, 2)).is_none());
        assert!(rgb(&bytes, -20, &info, (2, 2)).is_none());
    }
}
