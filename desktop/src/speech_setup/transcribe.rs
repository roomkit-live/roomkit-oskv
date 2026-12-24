//! The embedded RoomKit transcribe.cpp provider needs one local GGUF.
use super::*;
use std::{env, path::PathBuf};
use tokio::io::AsyncWriteExt;

pub const MODEL_TITLE: &str = "Cohere Transcribe 2.0 Nano · CPU";
pub const MODEL_DETAIL: &str = "528 MB · audio stays on this computer";
const MODEL: &str = "cohere-transcribe-2.0-nano-gguf";
const WEIGHT: &str = "cohere-transcribe-2.0-nano-Q8_0.gguf";
const URL: &str = "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf";
pub(super) const WEIGHT_BYTES: u64 = 527_797_280;
pub(super) const WEIGHT_SHA256: &str =
    "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89";

const PROCESSOR: &str = "Local transcription needs a processor with AVX2. You can still type.";

// A downloaded OSKV is compiled for every processor with these instructions, and
// one from source for the processor that built it. See `scripts/package.sh`.
fn supported_processor() -> bool {
    #[cfg(target_arch = "x86_64")]
    if option_env!("OSKV_PACKAGE").is_some() {
        return is_x86_feature_detected!("avx2")
            && is_x86_feature_detected!("fma")
            && is_x86_feature_detected!("f16c")
            && is_x86_feature_detected!("bmi2");
    }
    true
}

pub struct Installation {
    pub weights: PathBuf,
    custom: bool,
}

impl Installation {
    pub fn discover() -> Result<Self> {
        let custom = env::var_os("OSKV_STT_MODEL_DIR");
        let directory = custom
            .as_ref()
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("ROOMKIT_MODELS_DIR")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| {
                        directories::BaseDirs::new().map(|d| d.cache_dir().join("roomkit/models"))
                    })
                    .map(|dir| dir.join(MODEL))
            })
            .ok_or(MODEL_ERROR)?;
        if !directory.is_absolute() {
            return Err(CUSTOM_ERROR);
        }
        Ok(Self {
            weights: directory.join(WEIGHT),
            custom: custom.is_some(),
        })
    }

    pub fn weights_present(&self) -> bool {
        self.weights
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() == WEIGHT_BYTES)
    }

    pub fn require_files(&self) -> Result<()> {
        if self.weights_present() {
            Ok(())
        } else if self.custom {
            Err(CUSTOM_ERROR)
        } else {
            Err(MODEL_ERROR)
        }
    }

    // Speech recognition is built into OSKV. Only the model can be damaged.
    pub(super) fn runtime_broken(&self, _: &ChannelError) -> bool {
        false
    }
    pub(super) fn discard_runtime(&mut self) -> Result<()> {
        Ok(())
    }

    async fn verify_weights(&self, progress: &impl Fn(Progress)) -> Outcome {
        match verify(&self.weights, progress).await {
            Err(_) if self.custom => Err(CUSTOM_ERROR.into()),
            result => result,
        }
    }

    pub(crate) async fn prepare(
        &self,
        operation: Operation,
        progress: &impl Fn(Progress),
    ) -> Outcome {
        // Before the download, and before the native code can crash.
        if !supported_processor() {
            return Err(PROCESSOR.into());
        }
        if self.custom
            || operation == Operation::Check
            || (operation == Operation::Install && self.weights_present())
        {
            self.require_files()?;
            return self.verify_weights(progress).await;
        }
        let dir = self.weights.parent().ok_or(MODEL_ERROR)?;
        fs::create_dir_all(dir).map_err(logged("voice setup · model folder", MODEL_ERROR))?;
        let temporary = tempfile::NamedTempFile::new_in(dir)
            .map_err(logged("voice setup · model file", MODEL_ERROR))?;
        let (file, path) = temporary.into_parts();
        download(tokio::fs::File::from_std(file), progress).await?;
        // Keep incomplete or corrupt downloads out of the shared RoomKit cache.
        verify(&path, progress).await?;
        path.persist(&self.weights)
            .map_err(|failed| logged("voice setup · model file", MODEL_ERROR)(failed.error))?;
        Ok(())
    }
}

async fn download(mut file: tokio::fs::File, progress: &impl Fn(Progress)) -> Result<()> {
    progress(Progress::Download(0));
    let tls = roomkit_providers_http::tls_config().map_err(|_| {
        report(
            "voice setup · download",
            "no TLS configuration",
            RUNTIME_ERROR,
        )
    })?;
    let client = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(logged("voice setup · download", RUNTIME_ERROR))?;
    let mut response = client
        .get(URL)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(logged("voice setup · download", RUNTIME_ERROR))?;
    let mut meter = weight_progress(Progress::Download, progress);
    let mut bytes = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(logged("voice setup · download", RUNTIME_ERROR))?
    {
        bytes += chunk.len() as u64;
        if bytes > WEIGHT_BYTES {
            break;
        }
        file.write_all(&chunk)
            .await
            .map_err(logged("voice setup · model file", MODEL_ERROR))?;
        meter(bytes);
    }
    file.flush()
        .await
        .map_err(logged("voice setup · model file", MODEL_ERROR))?;
    if bytes != WEIGHT_BYTES {
        return Err(report("voice setup · download", "wrong size", MODEL_ERROR));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn custom_weights_are_never_repaired_or_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let files = Installation {
            weights: dir.path().join(WEIGHT),
            custom: true,
        };
        fs::write(&files.weights, "partial").unwrap();
        assert_eq!(
            files
                .prepare(Operation::Repair(Part::Model), &|_| panic!())
                .await,
            Err(CUSTOM_ERROR.into())
        );
        assert_eq!(fs::read(&files.weights).unwrap(), b"partial");
        assert_eq!(
            verify(&files.weights, &|_| {}).await,
            Err(Failure::Damaged(Part::Model))
        );
    }
}
