//! Set up a private environment. The temporary uv binary never goes on PATH.
use super::*;

// Published macOS arm64 archive and GitHub release asset digest.
const ARCHIVE: &str =
    "https://github.com/astral-sh/uv/releases/download/0.13.0/uv-aarch64-apple-darwin.tar.gz";
const SHA256: &str = "a9c1b29002cf3c83f07fa9cd8a887a3be0107d90e23189721221e7257db8e3d6";
const MEMBER: &str = "uv-aarch64-apple-darwin/uv";
const FETCH_ERROR: &str =
    "Could not download the voice installer. Check your connection and retry.";

async fn bootstrap(temp: &Path) -> Result<PathBuf> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err("Automatic voice setup requires an Apple silicon Mac.");
    }
    let archive = temp.join("uv.tar.gz");
    // Ignore user curl configuration and restrict every redirect to HTTPS.
    let mut download = installer(Path::new("/usr/bin/curl"));
    download
        .args([
            "-q",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--max-time",
            "180",
            "--max-filesize",
            "14692549",
            "--retry",
            "2",
            "--output",
        ])
        .arg(&archive)
        .arg(ARCHIVE);
    let step = "voice setup · fetch uv";
    run(step, download, None, FETCH_ERROR).await?;
    let bytes = tokio::fs::read(&archive)
        .await
        .map_err(logged(step, FETCH_ERROR))?;
    if hex::encode(Sha256::digest(bytes)) != SHA256 {
        note(step, "wrong checksum");
        return Err("Voice installer verification failed. Retry the download.");
    }
    let mut extract = installer(Path::new("/usr/bin/tar"));
    extract
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(temp)
        .arg(MEMBER);
    run("voice setup · extract uv", extract, None, FETCH_ERROR).await?;
    Ok(temp.join(MEMBER))
}

pub(super) async fn install(files: &Installation, progress: &impl Fn(Progress)) -> Result<()> {
    let temp =
        tempfile::tempdir().map_err(logged("voice setup · temporary folder", RUNTIME_ERROR))?;
    let uv = match uv_path() {
        Some(uv) => uv,
        None => {
            progress(Progress::Stage("Preparing the voice installer…"));
            bootstrap(temp.path()).await?
        }
    };
    progress(Progress::Stage("Setting up Python for voice input…"));
    let mut create = installer(&uv);
    create
        .args([
            "venv",
            "--no-config",
            "--python",
            "3.12",
            "--allow-existing",
        ])
        .arg(&files.managed);
    run("voice setup · uv venv", create, None, RUNTIME_ERROR).await?;
    progress(Progress::Stage("Installing the local speech runtime…"));
    let mut pip = installer(&uv);
    pip.args(["pip", "install", "--no-config", "--python"])
        .arg(&files.python)
        .args(["--only-binary", ":all:", "--require-hashes", "-r", "-"]);
    run(
        "voice setup · uv pip install",
        pip,
        Some(REQUIREMENTS),
        RUNTIME_ERROR,
    )
    .await?;
    fs::write(files.managed.join(".installed"), RUNTIME)
        .map_err(logged("voice setup · .installed", RUNTIME_ERROR))
}

async fn run(
    step: &str,
    mut command: Command,
    input: Option<&[u8]>,
    shown: &'static str,
) -> Result<()> {
    let mut child = command
        .stdin(Stdio::piped())
        .spawn()
        .map_err(logged(step, shown))?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().ok_or(shown)?;
        stdin.write_all(input).await.map_err(logged(step, shown))?;
    }
    succeeded(step, child, shown).await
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

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[tokio::test]
#[ignore = "downloads the pinned installer from GitHub"]
async fn bootstrap_runs_without_an_existing_uv_installation() {
    let temp = tempfile::tempdir().unwrap();
    let executable = bootstrap(temp.path()).await.unwrap();
    assert!(executable.starts_with(temp.path()));
    let version = installer(&executable)
        .arg("--version")
        .stdout(Stdio::piped())
        .output()
        .await
        .unwrap();
    assert!(version.status.success());
    assert!(version.stdout.starts_with(b"uv 0.13.0"));
}
