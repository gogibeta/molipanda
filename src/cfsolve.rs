//! Optional out-of-process backend for the pure-Rust `cfsolve` Turnstile solver.
//!
//! `cfsolve` solves Turnstile and challenge pages without a browser: it replays a
//! recorded browser profile against Cloudflare's probes over an impersonated
//! BoringSSL handshake. MoliPanda keeps its own engine and only calls this binary
//! when the native attempt has already failed, so a normal page costs nothing and
//! the controller gains no build-time dependency.
//!
//! Enable with `MOLIPANDA_CFSOLVE=1`; point at the tool with
//! `MOLIPANDA_CFSOLVE_BIN` and at a profile with `MOLIPANDA_CFSOLVE_PROFILE`.
//!
//! A profile is recorded per Cloudflare challenge build. A stale profile makes
//! every solve fail with "no stored answer for probe N", which is reported here
//! rather than being mistaken for a token.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::cdp::BrowserController;

/// Marker the tool prints for a challenge-page clearance.
const CLEARANCE_PREFIX: &str = "cf_clearance=";

/// Outcome of one `cfsolve` run.
#[derive(Debug, Clone, Serialize)]
pub struct Outcome {
    pub token: Option<String>,
    pub clearance: Option<String>,
}

/// Whether the user asked for this backend. It is on unless explicitly disabled,
/// because a missing installation costs only a cheap filesystem check.
pub fn enabled() -> bool {
    std::env::var("MOLIPANDA_CFSOLVE")
        .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
        .unwrap_or(true)
}

/// Enabled *and* installed: the solver is only offered when both the binary and a
/// profile exist, so a default install never reports a spurious fallback error.
pub fn available() -> bool {
    enabled() && binary_path().is_some() && binary_path().and_then(|bin| profile_path(&bin)).is_some()
}

pub fn binary_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("MOLIPANDA_CFSOLVE_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    // The installed name differs on Windows.
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["challenge.exe", "challenge"]
    } else {
        &["challenge", "challenge.exe"]
    };
    if let Some(data) = dirs::data_dir() {
        let dir = data.join("molipanda").join("cfsolve");
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

pub fn profile_path(bin: &Path) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("MOLIPANDA_CFSOLVE_PROFILE") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    // The documented layout keeps profiles beside the binary's crate root.
    for candidate in [
        bin.with_file_name("profiles").join("safari-26-ios.json"),
        bin.parent()?.join("profiles").join("safari-26-ios.json"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Extracts the token or clearance from the tool's stdout.
///
/// The tool logs progress to stderr and prints only the result on success, but a
/// trailing newline or an interleaved log line must not be read as a token.
fn parse_result(stdout: &str) -> Option<Outcome> {
    for line in stdout.lines().rev() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(value) = line.strip_prefix(CLEARANCE_PREFIX) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(Outcome { token: None, clearance: Some(value.to_string()) });
            }
        }
        // A Turnstile token is one long, space-free token.
        if line.len() >= 20 && !line.contains(char::is_whitespace) {
            return Some(Outcome { token: Some(line.to_string()), clearance: None });
        }
    }
    None
}

/// Runs the tool for one URL. `sitekey` narrows the solve to a single widget.
pub async fn run(url: &str, sitekey: Option<&str>, timeout: Duration) -> Result<Outcome> {
    let bin = binary_path().context("cfsolve binary not found (set MOLIPANDA_CFSOLVE_BIN)")?;
    let profile = profile_path(&bin).context("cfsolve profile not found (set MOLIPANDA_CFSOLVE_PROFILE)")?;
    let work = std::env::temp_dir().join(format!(
        "molipanda-cfsolve-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&work);

    let mut command = tokio::process::Command::new(&bin);
    command
        .arg("--page")
        .arg(url)
        .arg(&work)
        .arg("--solve")
        .arg("--fingerprint")
        .arg(&profile);
    if let Some(sitekey) = sitekey.filter(|key| !key.is_empty()) {
        command.arg("--sitekey").arg(sitekey);
    }
    // Keep the solver's egress identical to the browser's when a proxy is set.
    if let Ok(proxy) = std::env::var("MOLIPANDA_CFSOLVE_PROXY") {
        if !proxy.trim().is_empty() {
            command.arg("--proxy").arg(proxy.trim());
        }
    }

    let output = tokio::time::timeout(timeout, command.output())
        .await
        .map_err(|_| anyhow::anyhow!("cfsolve timed out after {:?}", timeout))?
        .context("failed to start cfsolve")?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let _ = std::fs::remove_dir_all(&work);

    if let Some(outcome) = parse_result(&stdout) {
        return Ok(outcome);
    }
    let reason = stderr
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no output")
        .trim()
        .to_string();
    Err(anyhow::anyhow!("cfsolve produced no result: {reason}"))
}

/// Last-chance solve after the native attempt failed.
///
/// Writes the token into the live page so the site's own JavaScript sees it, or
/// installs a `cf_clearance` cookie when the tool cleared a challenge page.
pub async fn attempt(
    browser: &BrowserController,
    url: &str,
    sitekey: Option<&str>,
    timeout: Duration,
    mut report: crate::solver::SolveResult,
) -> crate::solver::SolveResult {
    let outcome = match run(url, sitekey, timeout).await {
        Ok(outcome) => outcome,
        Err(error) => {
            // Keep the native reason, and add why the fallback did not help: a
            // stale profile must not look like an unexplained timeout.
            let base = report
                .error
                .take()
                .unwrap_or_else(|| "native solve failed".to_string());
            report.error = Some(format!("{base}; cfsolve: {error}"));
            return report;
        }
    };
    if let Some(token) = outcome.token {
        if let Ok(session) = browser.active_session().await {
            let _ = crate::sidecar::inject_token(&session, &token, "turnstile").await;
        }
        report.solved = true;
        report.result = "token".to_string();
        report.token = Some(token);
        report.challenge = false;
        report.error = Some("solved by cfsolve (out-of-process)".to_string());
        return report;
    }
    if let Some(clearance) = outcome.clearance {
        // A clearance cookie is bound to the identity that earned it: IP, and the
        // User-Agent string. Align the browser before installing the cookie.
        if let Ok(profile_file) = profile_path(&binary_path().unwrap_or_default()).context("profile") {
            if let Ok(text) = std::fs::read_to_string(profile_file) {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                    let headers = &json["transport"]["headers"];
                    let ua = headers
                        .as_object()
                        .and_then(|map| map.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent")))
                        .and_then(|(_, v)| v.as_str());
                    if let Some(ua) = ua {
                        let platform = if ua.contains("iPhone") {
                            "iPhone"
                        } else if ua.contains("Android") {
                            "Linux armv8l"
                        } else {
                            "Linux x86_64"
                        };
                        let _ = browser.set_user_agent_override(ua, platform).await;
                    }
                }
            }
        }
        // Cloudflare sets the cookie for the registrable domain; a host-only
        // cookie is not always sent on the following navigation.
        let host = url::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string));
        let domain = host.as_deref().map(|h| format!(".{h}"));
        let _ = browser
            .set_cookie(
                "cf_clearance",
                &clearance,
                domain.as_deref(),
                Some("/"),
                None,
                Some(true),
                Some(true),
            )
            .await;
        // The wall is still the current document. A cache-bypassing reload with a
        // short settle proves whether the cookie actually admits this engine.
        let _ = browser.reload_plain(true).await;
        // The wall is replaced only after the cleared document commits. Poll until
        // the title stops looking like a challenge shell, so success is not
        // reported from a half-navigated page.
        let mut settled = false;
        for _ in 0..18 {
            tokio::time::sleep(Duration::from_millis(700)).await;
            if let Ok(page) = browser.detect_challenge().await {
                let title = page["title"].as_str().unwrap_or("").to_ascii_lowercase();
                let wall = title.is_empty()
                    || ["just a moment", "attention required", "checking your browser", "please wait"]
                        .iter()
                        .any(|needle| title.contains(needle));
                let body = page["snippet"].as_str().unwrap_or("").to_ascii_lowercase();
                if !wall && !body.contains("performing security verification") {
                    report.title = page["title"].as_str().unwrap_or("").to_string();
                    settled = true;
                    break;
                }
            }
        }
        report.solved = settled;
        report.result = "clearance".to_string();
        report.clearance = Some(clearance);
        report.challenge = false;
        report.error = Some("cleared by cfsolve (out-of-process)".to_string());
        return report;
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_token_printed_last() {
        let out = "progress\nSaved fresh iframe\n0.abcDEF1234567890_-XYZ\n";
        let parsed = parse_result(out).expect("token");
        assert_eq!(parsed.token.as_deref(), Some("0.abcDEF1234567890_-XYZ"));
        assert!(parsed.clearance.is_none());
    }

    #[test]
    fn parses_clearance_with_prefix() {
        let parsed = parse_result("cf_clearance=abc123\n").expect("clearance");
        assert_eq!(parsed.clearance.as_deref(), Some("abc123"));
    }

    #[test]
    fn ignores_progress_text() {
        assert!(parse_result("Recovered 38 ordered probes\nError: answering probe 20\n").is_none());
    }

    #[test]
    fn enabled_unless_explicitly_disabled() {
        // Default is on; availability additionally requires an installation.
        assert!(enabled() || std::env::var("MOLIPANDA_CFSOLVE").is_ok());
    }
}