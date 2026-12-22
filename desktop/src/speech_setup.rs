//! Explicit, optional provisioning. Recognition itself always runs in RoomKit.
#[cfg(not(target_os = "macos"))]
mod transcribe;
#[cfg(not(target_os = "macos"))]
use transcribe as backend;
#[cfg(target_os = "macos")]
mod mlx;
#[cfg(target_os = "macos")]
use mlx as backend;

use crate::{
    cause::{logged, note, report},
    config::{Profile, Result},
    providers,
};
pub use backend::{Installation, MODEL_DETAIL, MODEL_TITLE};
use backend::{WEIGHT_BYTES, WEIGHT_SHA256};
use roomkit::{ChannelError, voice::SttProvider};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Duration};
use tokio::io::AsyncReadExt;

const RUNTIME_ERROR: &str = "Voice setup failed. Check your connection and disk space, then retry.";
const MODEL_ERROR: &str = "Speech model incomplete. Check the download and available space.";
const CUSTOM_ERROR: &str = "Check the custom speech paths. OSKV leaves those files unchanged.";

pub const CHECKSUM: &str = "Speech model verification failed. Repair to download a fresh copy.";
const BROKEN_RUNTIME: &str =
    "Local transcription does not start. Repair to reinstall its private runtime.";

/// What a repair replaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Model,
    Runtime,
}

/// A failed setup or test. It tells apart only what changes the next step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Failure {
    /// The files look complete but do not work.
    Damaged(Part),
    Other(&'static str),
}

impl From<&'static str> for Failure {
    fn from(message: &'static str) -> Self {
        Self::Other(message)
    }
}

impl From<Failure> for &'static str {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Damaged(Part::Model) => CHECKSUM,
            Failure::Damaged(Part::Runtime) => BROKEN_RUNTIME,
            Failure::Other(message) => message,
        }
    }
}

pub type Outcome = std::result::Result<(), Failure>;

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
    Repair(Part),
}

async fn verify(path: &Path, progress: &impl Fn(Progress)) -> Outcome {
    progress(Progress::Verify(0));
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(logged("voice setup · open the model", MODEL_ERROR))?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut read = 0;
    let mut report = weight_progress(Progress::Verify, progress);
    loop {
        let size = file
            .read(&mut buffer)
            .await
            .map_err(logged("voice setup · read the model", MODEL_ERROR))?;
        if size == 0 {
            break;
        }
        digest.update(&buffer[..size]);
        read += size as u64;
        report(read);
    }
    if hex::encode(digest.finalize()) != WEIGHT_SHA256 {
        note("voice setup · model", "wrong checksum");
        return Err(Failure::Damaged(Part::Model));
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

pub async fn check(operation: Operation, progress: impl Fn(Progress)) -> Outcome {
    let mut files = Installation::discover()?;
    // The optional CLI and the GUI share the same environment.
    let root = Profile::directory()?.join("voice");
    fs::create_dir_all(&root).map_err(logged("voice setup · folder", RUNTIME_ERROR))?;
    let lock = fs::File::create(root.join("setup.lock"))
        .map_err(logged("voice setup · setup.lock", RUNTIME_ERROR))?;
    fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| "Voice setup is already running.")?;
    if operation == Operation::Repair(Part::Runtime) {
        files.discard_runtime()?;
    }
    files.prepare(operation, &progress).await?;
    progress(Progress::Stage(
        "Testing local transcription without the microphone…",
    ));
    let provider = providers::speech(&files)?;
    let result = tokio::time::timeout(Duration::from_secs(120), provider.warmup()).await;
    let _ = provider.close().await;
    let error = match result.map_err(logged("voice test", providers::SPEECH_ERROR))? {
        Ok(()) => return Ok(()),
        Err(error) => error,
    };
    note("voice test", &error);
    // If a new runtime fails too, offer a retry before another repair.
    let repaired = operation == Operation::Repair(Part::Runtime);
    Err(if !repaired && files.runtime_broken(&error) {
        Failure::Damaged(Part::Runtime)
    } else {
        Failure::Other(providers::SPEECH_ERROR)
    })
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
