//! First-run installation and health checks.
//!
//! The release binary is self-sufficient except for two side tools: the Moli
//! engine and the pure-Rust `cfsolve` challenge solver. `molipanda setup` checks
//! both, builds cfsolve on request (the installer script is embedded, so a
//! standalone binary needs no repository checkout), and can prove the result by
//! solving a live test widget.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};

use crate::moli::MoliProcess;

#[derive(Debug)]
pub struct Status {
    pub moli: Option<PathBuf>,
    pub cfsolve: Option<PathBuf>,
    pub profile: Option<PathBuf>,
    pub data_dir: PathBuf,
}

impl Status {
    pub fn ready(&self) -> bool {
        self.moli.is_some() && self.cfsolve.is_some() && self.profile.is_some()
    }
}

fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("molipanda")
        .join("cfsolve")
}

pub fn status() -> Status {
    let moli = MoliProcess::find_binary(None).ok();
    let cfsolve = crate::cfsolve::binary_path();
    let profile = cfsolve
        .as_deref()
        .and_then(crate::cfsolve::profile_path);
    Status { moli, cfsolve, profile, data_dir: data_dir() }
}

fn line(label: &str, value: Option<&Path>, fallback: &str) {
    match value {
        Some(path) => println!("  {label:<10} {}", path.display()),
        None => println!("  {label:<10} {fallback}"),
    }
}

/// Builds cfsolve from the embedded installer script.
///
/// The script is the same file maintainers run; embedding it keeps a downloaded
/// binary self-contained. Requires bash, git, cargo, cmake, a C compiler and
/// nasm for BoringSSL.
/// Downloads and unpacks the platform archive with the system `tar`.
///
/// This keeps first-run setup working on Windows, where `bash` may be absent.
async fn fetch_prebuilt() -> Result<()> {
    let os = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => other,
    };
    let asset = format!("cfsolve-{os}-{arch}.tar.gz");
    let base = std::env::var("MOLIPANDA_CFSOLVE_DIST").unwrap_or_else(|_| {
        "https://github.com/gogibeta/molipanda/releases/download/cfsolve-latest".into()
    });
    let url = format!("{}/{asset}", base.trim_end_matches('/'));
    println!("==> Downloading prebuilt solver ({asset})...");
    let bytes = reqwest::Client::new()
        .get(&url)
        .timeout(Duration::from_secs(180))
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let archive = std::env::temp_dir().join(&asset);
    std::fs::write(&archive, &bytes)?;
    let dir = data_dir();
    std::fs::create_dir_all(&dir)?;
    let status = tokio::process::Command::new("tar")
        .args(["-xzf"])
        .arg(&archive)
        .arg("-C")
        .arg(&dir)
        .arg("--strip-components=1")
        .status()
        .await
        .context("running tar (install a tar that supports --strip-components)")?;
    let _ = std::fs::remove_file(&archive);
    if !status.success() {
        anyhow::bail!("tar failed to unpack {asset}");
    }
    let exe = if cfg!(target_os = "windows") { "challenge.exe" } else { "challenge" };
    if !dir.join(exe).is_file() {
        anyhow::bail!("{exe} missing after unpacking {asset}");
    }
    println!("==> Installed {}", dir.join(exe).display());
    Ok(())
}

async fn install_cfsolve() -> Result<()> {
    let script = include_str!("../scripts/install-cfsolve.sh");
    let path = std::env::temp_dir().join(format!("molipanda-cfsolve-{}.sh", std::process::id()));
    std::fs::write(&path, script).with_context(|| format!("writing {}", path.display()))?;
    if fetch_prebuilt().await.is_ok() {
        return Ok(());
    }
    println!("==> Prebuilt unavailable; building from source (~3-5 min)...");
    let status = tokio::process::Command::new("bash")
        .arg(&path)
        .status()
        .await
        .context("running bash (install bash to build cfsolve)")?;
    let _ = std::fs::remove_file(&path);
    if !status.success() {
        anyhow::bail!("cfsolve build failed ({status})");
    }
    Ok(())
}

/// Solves a live test widget so "installed" means "working".
async fn verify() -> Result<()> {
    let url = "https://100milionseek.top/signup";
    let sitekey = "0x4AAAAAAF90sonhEtKz99j2";
    println!("==> Verifying against a production Turnstile widget...");
    let outcome = crate::cfsolve::run(url, Some(sitekey), Duration::from_secs(90)).await?;
    match outcome.token {
        Some(token) if token.len() > 100 => println!("  token       {} chars", token.len()),
        Some(token) => println!("  token       unexpected short token ({} chars)", token.len()),
        None => println!("  clearance   {}", outcome.clearance.unwrap_or_default()),
    };
    Ok(())
}

pub async fn run(install: bool, do_verify: bool) -> Result<()> {
    println!("molipanda setup");
    let mut state = status();
    line("moli", state.moli.as_deref(), "NOT FOUND (https://github.com/lexmount/moli)");
    line("cfsolve", state.cfsolve.as_deref(), "not installed");
    line("profile", state.profile.as_deref(), "not installed");
    line("data dir", Some(&state.data_dir), "");

    if install && state.cfsolve.is_none() {
        install_cfsolve().await?;
        state = status();
        line("cfsolve", state.cfsolve.as_deref(), "still missing");
        line("profile", state.profile.as_deref(), "still missing");
    }

    if state.moli.is_none() {
        println!("  hint        install Moli: https://github.com/lexmount/moli/releases");
    }
    if do_verify {
        if !crate::cfsolve::available() {
            anyhow::bail!("cfsolve is not installed; run: molipanda setup --install-cfsolve");
        }
        verify().await?;
    }
    println!(
        "  status      {}",
        if state.ready() { "ready" } else { "incomplete" }
    );
    Ok(())
}

/// One-line hint shown at startup when the solver is missing.
pub fn hint_if_missing() {
    if !crate::cfsolve::available() {
        eprintln!("[setup] pure-Rust solver not installed; run: molipanda setup --install-cfsolve");
    }
}
