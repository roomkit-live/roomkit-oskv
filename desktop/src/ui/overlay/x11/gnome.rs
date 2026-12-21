//! A single outstanding sample, only while the shared overlay is visible.
//! A missing or suspended shell must never stall the UI or leave a stale halo.
use eframe::egui::{Pos2, pos2};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, net::UnixStream, sync::oneshot};

const FRESH: Duration = Duration::from_millis(90);

pub(super) struct Pointer {
    path: PathBuf,
    pending: Option<oneshot::Receiver<Option<(Instant, Pos2)>>>,
    latest: Option<(Instant, Pos2)>,
    retry: Instant,
}

impl Pointer {
    pub fn new() -> Option<Self> {
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        runtime.is_absolute().then(|| Self {
            path: runtime.join("oskv-pointer.sock"),
            pending: None,
            latest: None,
            retry: Instant::now(),
        })
    }

    pub fn refresh(&mut self) {
        let now = Instant::now();
        if let Some(rx) = &mut self.pending {
            match rx.try_recv() {
                Err(oneshot::error::TryRecvError::Empty) => return,
                Ok(Some(sample)) => self.latest = Some(sample),
                _ => {
                    self.latest = None;
                    self.retry = now + Duration::from_secs(2);
                }
            }
            self.pending = None;
        }
        if now < self.retry {
            return;
        }
        let path = self.path.clone();
        let (tx, rx) = oneshot::channel();
        self.pending = Some(rx);
        crate::runtime().spawn(async move {
            let result = tokio::time::timeout(FRESH, sample(path)).await;
            let _ = tx.send(result.ok().flatten().map(|point| (now, point)));
        });
    }

    pub fn position(&self, scale: f32) -> Option<Pos2> {
        let (when, point) = self.latest?;
        (when.elapsed() < FRESH).then(|| point / scale)
    }
}

async fn sample(path: PathBuf) -> Option<Pos2> {
    let stream = UnixStream::connect(path).await.ok()?;
    let mut data = String::new();
    stream.take(32).read_to_string(&mut data).await.ok()?;
    let (x, y) = data.strip_suffix('\n')?.split_once(' ')?;
    Some(pos2(
        x.parse::<u16>().ok()? as f32,
        y.parse::<u16>().ok()? as f32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{io::AsyncWriteExt, net::UnixListener};

    #[test]
    fn shell_coordinates_are_scaled_and_stale_samples_expire() {
        let mut pointer = Pointer {
            path: PathBuf::new(),
            pending: None,
            retry: Instant::now(),
            latest: Some((Instant::now(), pos2(1200., 800.))),
        };
        assert_eq!(pointer.position(2.), Some(pos2(600., 400.)));
        pointer.latest = Some((Instant::now() - FRESH, pos2(1200., 800.)));
        assert_eq!(pointer.position(2.), None);
    }

    #[tokio::test]
    async fn accept_only_a_single_bounded_coordinate_pair() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pointer");
        let socket = UnixListener::bind(&path).unwrap();
        for (input, expected) in [
            ("42 18\n", Some(pos2(42., 18.))),
            ("", None),
            ("0 1 2\n", None),
            ("NaN 5\n", None),
            ("42 18", None),
        ] {
            let serve = async {
                let (mut peer, _) = socket.accept().await.unwrap();
                peer.write_all(input.as_bytes()).await.unwrap();
            };
            let (_, result) = tokio::join!(serve, sample(path.clone()));
            assert_eq!(result, expected);
        }
    }
}
