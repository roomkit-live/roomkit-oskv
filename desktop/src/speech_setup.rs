//! Explicit, optional provisioning. Recognition itself always runs in RoomKit.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as backend;
#[cfg(not(target_os = "linux"))]
mod mlx;
#[cfg(not(target_os = "linux"))]
use mlx as backend;

use crate::{
    config::{Profile, Result},
    providers,
};
pub use backend::{Installation, MODEL_DETAIL, MODEL_TITLE};
use backend::{WEIGHT_BYTES, WEIGHT_SHA256};
use roomkit::voice::SttProvider;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Duration};
use tokio::io::AsyncReadExt;

const RUNTIME_ERROR: &str = "Voice setup failed. Check your connection and disk space, then retry.";
const MODEL_ERROR: &str = "Speech model incomplete. Check the download and available space.";
const CUSTOM_ERROR: &str = "Check the custom speech paths. OSKV leaves those files unchanged.";

pub const CHECKSUM: &str = "Speech model verification failed. Repair to download a fresh copy.";
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    Stage(&'static str),
    Download(u8),
    Verify(u8),
}

impl Progress {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stage(label) => label,
            Self::Download(_) => "Downloading speech model from Hugging Face…",
            Self::Verify(_) => "Verifying local speech files…",
        }
    }

    pub fn percent(self) -> Option<u8> {
        match self {
            Self::Stage(_) => None,
            Self::Download(n) | Self::Verify(n) => Some(n),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Install,
    Check,
    Repair,
}

async fn verify(path: &Path, progress: &impl Fn(Progress)) -> Result<()> {
    progress(Progress::Verify(0));
    let mut file = tokio::fs::File::open(path).await.map_err(|_| MODEL_ERROR)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut read = 0;
    let mut report = weight_progress(Progress::Verify, progress);
    loop {
        let size = file.read(&mut buffer).await.map_err(|_| MODEL_ERROR)?;
        if size == 0 {
            break;
        }
        digest.update(&buffer[..size]);
        read += size as u64;
        report(read);
    }
    if hex::encode(digest.finalize()) != WEIGHT_SHA256 {
        return Err(CHECKSUM);
    }
    Ok(())
}

// Ignore repeated counts and retries that restart below the high-water mark.
fn weight_progress(stage: fn(u8) -> Progress, progress: &impl Fn(Progress)) -> impl FnMut(u64) {
    let mut last = 0;
    move |bytes| {
        let percent = (bytes.min(WEIGHT_BYTES) * 100 / WEIGHT_BYTES) as u8;
        if percent > last {
            progress(stage(percent));
            last = percent;
        }
    }
}

pub async fn check(operation: Operation, progress: impl Fn(Progress)) -> Result<()> {
    let files = Installation::discover()?;
    // The optional CLI and the GUI share the same environment.
    let root = Profile::directory()?.join("voice");
    fs::create_dir_all(&root).map_err(|_| RUNTIME_ERROR)?;
    let lock = fs::File::create(root.join("setup.lock")).map_err(|_| RUNTIME_ERROR)?;
    fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| "Voice setup is already running.")?;
    files.prepare(operation, &progress).await?;
    progress(Progress::Stage(
        "Testing local transcription without the microphone…",
    ));
    let provider = providers::speech(files)?;
    let result = tokio::time::timeout(Duration::from_secs(120), provider.warmup()).await;
    let _ = provider.close().await;
    result
        .map_err(|_| providers::SPEECH_ERROR)?
        .map_err(|_| providers::SPEECH_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_meter_is_bounded_and_never_moves_backwards() {
        let values = std::cell::RefCell::new(Vec::new());
        let receive = |p| values.borrow_mut().push(p);
        let mut record = weight_progress(Progress::Download, &receive);
        for bytes in [0, WEIGHT_BYTES / 2, WEIGHT_BYTES / 2, 1, u64::MAX] {
            record(bytes);
        }
        assert_eq!(
            *values.borrow(),
            [Progress::Download(50), Progress::Download(100)]
        );
    }
}
