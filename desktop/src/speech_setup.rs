//! Explicit, optional provisioning. Recognition itself always runs in RoomKit.
use crate::{
    config::{Profile, Result},
    providers,
};
use roomkit::voice::SttProvider;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const REPO: &str = "mlx-community/cohere-transcribe-2.0-6bit";
const REVISION: &str = "5084d9c8cb806833dbd92568fb333dfb12a4c49a";
const WEIGHT_SHA256: &str = "dcf851bfeab9fdba574b3427e75620da818b1ad3d6f56a2392b1c75f98dc6ba1";
const RUNTIME: &str = "mlx-audio-0.6.12";
const REQUIREMENTS: &[u8] = include_bytes!("../voice/requirements.txt");
const RUNTIME_ERROR: &str = "Voice runtime unavailable. Check uv and the Python installation.";
const MODEL_ERROR: &str = "Speech model incomplete. Check the download and available space.";
const CUSTOM_ERROR: &str = "Check the custom speech paths. OSKV leaves those files unchanged.";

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

    fn weights_present(&self) -> bool {
        self.weights.is_absolute()
            && ["config.json", "tokenizer.json", "model.safetensors"]
                .iter()
                .all(|file| {
                    self.weights
                        .join(file)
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

    fn install(&self, progress: &impl Fn(&'static str)) -> Result<()> {
        if (self.custom_python && !self.runtime_present())
            || (self.custom_weights && !self.weights_present())
        {
            return Err(CUSTOM_ERROR);
        }
        if !self.runtime_present() {
            progress("Installing the local speech runtime…");
            let uv = uv_path().ok_or("Install uv, then try voice setup again.")?;
            let mut create = installer(&uv);
            create
                .args([
                    "venv",
                    "--no-config",
                    "--python",
                    "3.12",
                    "--allow-existing",
                ])
                .arg(&self.managed);
            run(create, None, RUNTIME_ERROR)?;
            let mut pip = installer(&uv);
            pip.args(["pip", "install", "--no-config", "--python"])
                .arg(&self.python)
                .args(["--only-binary", ":all:", "--require-hashes", "-r", "-"]);
            run(pip, Some(REQUIREMENTS), RUNTIME_ERROR)?;
            fs::write(self.managed.join(".installed"), RUNTIME).map_err(|_| RUNTIME_ERROR)?;
        }
        if !self.weights_present() {
            if !self.cache.is_absolute() {
                return Err(MODEL_ERROR);
            }
            progress("Downloading speech model from Hugging Face…");
            let mut download = installer(&self.python);
            download
                .env("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1")
                .env("HF_HUB_DISABLE_TELEMETRY", "1")
                .args([
                    "-I",
                    "-m",
                    "huggingface_hub.cli.hf",
                    "download",
                    REPO,
                    "--revision",
                    REVISION,
                    "--cache-dir",
                ])
                .arg(&self.cache);
            run(download, None, MODEL_ERROR)?;
        }
        Ok(())
    }

    fn verify_weights(&self) -> Result<()> {
        if !self.custom_weights {
            let mut file =
                fs::File::open(self.weights.join("model.safetensors")).map_err(|_| MODEL_ERROR)?;
            let mut digest = Sha256::new();
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let size = file.read(&mut buffer).map_err(|_| MODEL_ERROR)?;
                if size == 0 {
                    break;
                }
                digest.update(&buffer[..size]);
            }
            if hex::encode(digest.finalize()) != WEIGHT_SHA256 {
                return Err("Speech model checksum mismatch. Check the cached snapshot.");
            }
        }
        Ok(())
    }
}

fn uv_path() -> Option<PathBuf> {
    let home = env::home_dir()?;
    let paths = [
        home.join(".local/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ];
    paths
        .into_iter()
        .chain(env::split_paths(&env::var_os("PATH").unwrap_or_default()))
        .filter(|p| p.is_absolute())
        .map(|p| p.join("uv"))
        .find(|p| p.is_file())
}

// Do not pass API keys, shell configuration or arbitrary package indexes to installers.
fn installer(binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
    for name in ["HOME", "TMPDIR", "LANG"] {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    cmd
}

fn run(mut command: Command, input: Option<&[u8]>, error: &'static str) -> Result<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| error)?;
    let mut stdin = child.stdin.take().ok_or(error)?;
    let written = stdin.write_all(input.unwrap_or_default());
    drop(stdin);
    let status = child.wait().map_err(|_| error)?;
    if status.success() && written.is_ok() {
        Ok(())
    } else {
        Err(error)
    }
}

pub fn check(install: bool, progress: impl Fn(&'static str)) -> Result<()> {
    let files = Installation::discover()?;
    if install {
        files.install(&progress)?;
    }
    files.require_files()?;
    progress("Verifying local speech files…");
    files.verify_weights()?;
    progress("Testing local transcription without the microphone…");
    let provider = providers::speech()?;
    crate::runtime().block_on(async {
        let result = provider.warmup().await;
        let _ = provider.close().await;
        result.map_err(|_| providers::SPEECH_ERROR)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_runtime_and_partial_snapshot_are_not_ready() {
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
        assert!(files.verify_weights().is_err());
        let custom = Installation::resolve(
            &home,
            home.join("voice"),
            home.join("cache"),
            Some("relative".into()),
            Some(home.join("missing")),
        );
        assert_eq!(
            custom.install(&|_| panic!("must not install")),
            Err(CUSTOM_ERROR)
        );
        fs::remove_dir_all(home).unwrap();
    }
}
