//! Provision the MLX Python runtime and the pinned model snapshot.
mod runtime;
use super::*;
use roomkit_providers_mlx_audio::MlxAudioError;
use std::{env, io::ErrorKind, path::PathBuf, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
};

pub const MODEL_TITLE: &str = "Cohere Transcribe 2.0 · MLX";
pub const MODEL_DETAIL: &str = "2.1 GB plus runtime · audio stays on this Mac";
const REPO: &str = "mlx-community/cohere-transcribe-2.0-6bit";
const REVISION: &str = "5084d9c8cb806833dbd92568fb333dfb12a4c49a";
pub(super) const WEIGHT_SHA256: &str =
    "dcf851bfeab9fdba574b3427e75620da818b1ad3d6f56a2392b1c75f98dc6ba1";
const RUNTIME: &str = "mlx-audio-0.6.12";
const REQUIREMENTS: &[u8] = include_bytes!("../../voice/requirements.txt");
const WEIGHT: &str = "model.safetensors";
pub(super) const WEIGHT_BYTES: u64 = 2_095_739_688;
// Sizes belong to the pinned revision. Include the tokenizers and index so a
// cancelled snapshot cannot be mistaken for an installed model.
const FILES: &[(&str, u64)] = &[
    ("alignment_tokenizer/tokenizer.json", 1_639_617),
    ("alignment_tokenizer/tokenizer_config.json", 269),
    ("chat_template.jinja", 1_921),
    ("config.json", 2_424),
    ("generation_config.json", 250),
    ("model.safetensors.index.json", 238_569),
    ("processor_config.json", 1_187),
    ("special_tokens_map.json", 4_086),
    ("tokenizer.json", 1_816_684),
    ("tokenizer_config.json", 4_238),
    (WEIGHT, WEIGHT_BYTES),
];

pub struct Installation {
    pub python: PathBuf,
    pub weights: PathBuf,
    managed: PathBuf,
    cache: PathBuf,
    custom_python: bool,
    custom_weights: bool,
}

impl Installation {
    pub fn discover() -> Result<Self> {
        let home = env::home_dir().ok_or(RUNTIME_ERROR)?;
        let cache = env::var_os("HF_HUB_CACHE")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                env::var_os("HF_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        env::var_os("XDG_CACHE_HOME")
                            .map(PathBuf::from)
                            .unwrap_or_else(|| home.join(".cache"))
                            .join("huggingface")
                    })
                    .join("hub")
            });
        Ok(Self::resolve(
            &home,
            Profile::directory()?.join("voice"),
            cache,
            env::var_os("ROOMKIT_MLX_AUDIO_PYTHON").map(PathBuf::from),
            env::var_os("OSKV_STT_MODEL_DIR").map(PathBuf::from),
        ))
    }

    fn resolve(
        home: &Path,
        root: PathBuf,
        cache: PathBuf,
        python: Option<PathBuf>,
        weights: Option<PathBuf>,
    ) -> Self {
        let managed = root.join(RUNTIME);
        let shared = home
            .join("Library/Application Support/roomkit assistant/runtimes")
            .join(RUNTIME)
            .join("bin/python");
        Self {
            custom_python: python.is_some(),
            custom_weights: weights.is_some(),
            python: python.unwrap_or_else(|| {
                if !managed.join(".installed").is_file() && shared.is_file() {
                    shared
                } else {
                    managed.join("bin/python")
                }
            }),
            weights: weights.unwrap_or_else(|| {
                cache
                    .join(format!("models--{}", REPO.replace('/', "--")))
                    .join("snapshots")
                    .join(REVISION)
            }),
            managed,
            cache,
        }
    }

    fn runtime_present(&self) -> bool {
        self.python.is_absolute()
            && self.python.is_file()
            && (self.custom_python
                || !self.python.starts_with(&self.managed)
                || self.managed.join(".installed").is_file())
    }

    fn missing_files(&self) -> impl Iterator<Item = &'static str> + '_ {
        FILES.iter().filter_map(|&(name, size)| {
            let valid = self
                .weights
                .join(name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == size);
            (!valid).then_some(name)
        })
    }

    pub fn weights_present(&self) -> bool {
        if !self.weights.is_absolute() {
            return false;
        }
        if !self.custom_weights {
            return self.missing_files().next().is_none();
        }
        ["config.json", "tokenizer.json", WEIGHT]
            .iter()
            .all(|name| {
                self.weights
                    .join(name)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0)
            })
    }

    pub fn require_files(&self) -> Result<()> {
        if !self.runtime_present() {
            return Err(RUNTIME_ERROR);
        }
        if !self.weights_present() {
            return Err(MODEL_ERROR);
        }
        Ok(())
    }

    // A slow start can succeed later. With a custom interpreter or model, the
    // fault can be outside the files that OSKV installs.
    pub(super) fn runtime_broken(&self, error: &ChannelError) -> bool {
        !self.custom_python
            && !self.custom_weights
            && !matches!(error.downcast_ref(), Some(MlxAudioError::Timeout))
    }

    // An installer keeps the packages it finds, damaged or not. Remove OSKV's
    // environment, then use it in place of one shared with another application.
    pub(super) fn discard_runtime(&mut self) -> Result<()> {
        if self.custom_python {
            return Err(CUSTOM_ERROR);
        }
        match fs::remove_dir_all(&self.managed) {
            Err(error) if error.kind() != ErrorKind::NotFound => {
                return Err(logged("voice setup · old runtime", RUNTIME_ERROR)(error));
            }
            _ => {}
        }
        self.python = self.managed.join("bin/python");
        Ok(())
    }

    pub(super) async fn prepare(
        &self,
        operation: Operation,
        progress: &impl Fn(Progress),
    ) -> Outcome {
        if operation != Operation::Check {
            self.install(operation == Operation::Repair(Part::Model), progress)
                .await?;
        }
        self.require_files()?;
        self.verify_weights(progress).await
    }

    async fn install(&self, repair: bool, progress: &impl Fn(Progress)) -> Result<()> {
        if (self.custom_python && !self.runtime_present())
            || (self.custom_weights && !self.weights_present())
        {
            return Err(CUSTOM_ERROR);
        }
        if !self.custom_weights && !self.cache.is_absolute() {
            return Err(MODEL_ERROR);
        }
        if !self.runtime_present() {
            runtime::install(self, progress).await?;
        }
        if !self.custom_weights && (repair || !self.weights_present()) {
            self.download(repair, progress).await?;
        }
        Ok(())
    }

    async fn download(&self, repair: bool, progress: &impl Fn(Progress)) -> Result<()> {
        progress(Progress::Stage("Fetching speech files…"));
        let mut files: Vec<_> = self.missing_files().collect();
        if repair && !files.contains(&WEIGHT) {
            files.push(WEIGHT);
        }
        let mut child = installer(&self.python)
            .env("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1")
            .env("HF_HUB_DISABLE_TELEMETRY", "1")
            .args([
                "-I",
                "-c",
                include_str!("../../voice/download.py"),
                REPO,
                REVISION,
            ])
            .arg(&self.cache)
            .arg(&self.weights)
            .args(files)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(logged("voice setup · download", MODEL_ERROR))?;
        let mut lines = BufReader::new(child.stdout.take().ok_or(MODEL_ERROR)?).lines();
        let mut meter = weight_progress(Progress::Download, progress);
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(logged("voice setup · download", MODEL_ERROR))?
        {
            if let Ok(bytes) = line.parse::<u64>() {
                meter(bytes);
            }
        }
        succeeded("voice setup · download", child, MODEL_ERROR).await
    }

    async fn verify_weights(&self, progress: &impl Fn(Progress)) -> Outcome {
        if self.custom_weights {
            return Ok(());
        }
        verify(&self.weights.join(WEIGHT), progress).await
    }
}

// The output of an installer can include local paths. Keep its exit status.
async fn succeeded(step: &str, mut child: Child, shown: &'static str) -> Result<()> {
    let status = child.wait().await.map_err(logged(step, shown))?;
    if !status.success() {
        return Err(report(step, status, shown));
    }
    Ok(())
}

// Do not pass API keys, shell configuration or arbitrary package indexes to installers.
fn installer(binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    for name in ["HOME", "TMPDIR", "LANG"] {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn incomplete_runtime_and_partial_snapshot_are_not_ready() {
        let home = env::temp_dir().join(format!("oskv-speech-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        let resolve =
            || Installation::resolve(&home, home.join("voice"), home.join("cache"), None, None);
        let files = resolve();
        fs::create_dir_all(files.python.parent().unwrap()).unwrap();
        fs::write(&files.python, []).unwrap();
        assert_eq!(files.require_files(), Err(RUNTIME_ERROR));
        fs::write(files.managed.join(".installed"), RUNTIME).unwrap();
        fs::create_dir_all(&files.weights).unwrap();
        for name in ["config.json", "tokenizer.json"] {
            fs::write(files.weights.join(name), "{}").unwrap();
        }
        assert_eq!(files.require_files(), Err(MODEL_ERROR));
        fs::write(files.weights.join("model.safetensors"), "broken").unwrap();
        assert_eq!(files.require_files(), Err(MODEL_ERROR));
        assert_eq!(
            files.verify_weights(&|_| {}).await,
            Err(Failure::Damaged(Part::Model))
        );
        let custom = Installation::resolve(
            &home,
            home.join("voice"),
            home.join("cache"),
            Some("relative".into()),
            Some(home.join("missing")),
        );
        assert_eq!(
            custom.install(false, &|_| panic!("must not install")).await,
            Err(CUSTOM_ERROR)
        );
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn a_repair_removes_only_the_private_runtime() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let resolve = |python| {
            Installation::resolve(home, home.join("voice"), home.join("cache"), python, None)
        };
        let runtime = |root: &Path| {
            fs::create_dir_all(root.join("bin")).unwrap();
            fs::write(root.join("bin/python"), "damaged").unwrap();
            fs::write(root.join(".installed"), RUNTIME).unwrap();
        };
        let failed = || ChannelError::from(MlxAudioError::Worker("cannot start"));

        let shared = home
            .join("Library/Application Support/roomkit assistant/runtimes")
            .join(RUNTIME);
        runtime(&shared);
        let mut files = resolve(None);
        fs::create_dir_all(&files.weights).unwrap();
        assert_eq!(files.python, shared.join("bin/python"));
        assert!(files.runtime_broken(&failed()));
        files.discard_runtime().unwrap();
        // The next step installs a private runtime. The other app keeps its own.
        assert_eq!(files.python, files.managed.join("bin/python"));
        assert!(!files.runtime_present() && shared.join("bin/python").is_file());

        runtime(&files.managed);
        assert!(resolve(None).runtime_present());
        files.discard_runtime().unwrap();
        assert!(!files.managed.exists() && files.weights.is_dir());
        assert!(!files.runtime_broken(&MlxAudioError::Timeout.into()));

        let custom = shared.join("bin/python");
        let mut files = resolve(Some(custom.clone()));
        assert!(!files.runtime_broken(&failed()));
        assert_eq!(files.discard_runtime(), Err(CUSTOM_ERROR));
        assert!(custom.is_file());
    }
}
