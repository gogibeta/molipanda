//! Optional paid CAPTCHA service backend (2captcha-compatible HTTP API).
//!
//! This is the "solve anything" tier: it handles Turnstile, hCaptcha and
//! reCAPTCHA v2 by asking a human farm for a token, then injecting it into the
//! live page exactly like the native solver does. It costs money per solve, so it
//! only runs when a key is configured and every free backend has failed.
//!
//! Configure with `MOLIPANDA_CAPTCHA_KEY`; override the endpoint with
//! `MOLIPANDA_CAPTCHA_URL` (CapMonster/CapSolver-compatible bases also work when
//! they implement the same `in.php`/`res.php` protocol).

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::Value;

fn key() -> Option<String> {
    std::env::var("MOLIPANDA_CAPTCHA_KEY")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn base() -> String {
    std::env::var("MOLIPANDA_CAPTCHA_URL")
        .unwrap_or_else(|_| "https://2captcha.com".to_string())
        .trim_end_matches('/')
        .to_string()
}

pub fn enabled() -> bool {
    key().is_some()
}

/// Maps the detected challenge kind to the service's method name and field.
fn method(kind: &str) -> Option<(&'static str, &'static str)> {
    match kind {
        "turnstile" | "interstitial" => Some(("turnstile", "sitekey")),
        "hcaptcha" => Some(("hcaptcha", "sitekey")),
        "recaptcha" => Some(("userrecaptcha", "googlekey")),
        _ => None,
    }
}

/// Solves one challenge and returns the response token.
pub async fn solve(page_url: &str, sitekey: &str, kind: &str, timeout: Duration) -> Result<String> {
    let key = key().context("MOLIPANDA_CAPTCHA_KEY is not set")?;
    let (method, field) = method(kind).with_context(|| format!("unsupported kind {kind}"))?;
    let base = base();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;

    let form = [
        ("key", key.as_str()),
        ("method", method),
        (field, sitekey),
        ("pageurl", page_url),
        ("json", "1"),
        ("soft_id", "molipanda"),
    ];
    let created: Value = http
        .post(format!("{base}/in.php"))
        .form(&form)
        .send()
        .await
        .context("captcha service in.php request failed")?
        .json()
        .await
        .context("captcha service returned non-JSON")?;
    let id = created["request"]
        .as_str()
        .filter(|_| created["status"] == 1)
        .with_context(|| format!("captcha service rejected the task: {created}"))?
        .to_string();

    let deadline = tokio::time::Instant::now() + timeout.max(Duration::from_secs(30));
    loop {
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!("captcha service timed out for task {id}");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
        let state: Value = http
            .get(format!("{base}/res.php"))
            .query(&[("key", key.as_str()), ("action", "get"), ("id", id.as_str()), ("json", "1")])
            .send()
            .await
            .context("captcha service res.php request failed")?
            .json()
            .await
            .context("captcha service returned non-JSON")?;
        match (state["status"].as_i64(), state["request"].as_str()) {
            (Some(1), Some(token)) if !token.is_empty() => return Ok(token.to_string()),
            (Some(1), _) => anyhow::bail!("captcha service returned success without a token"),
            (_, Some("CAPCHA_NOT_READY")) => continue,
            (_, Some(error)) => anyhow::bail!("captcha service error: {error}"),
            _ => anyhow::bail!("unexpected captcha service response: {state}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_supported_kinds_only() {
        assert_eq!(method("turnstile"), Some(("turnstile", "sitekey")));
        assert_eq!(method("hcaptcha"), Some(("hcaptcha", "sitekey")));
        assert_eq!(method("recaptcha"), Some(("userrecaptcha", "googlekey")));
        assert!(method("none").is_none());
        assert!(method("unknown").is_none());
    }
}
