use serde_json::Value;
use std::path::{Path, PathBuf};

/// Optional zero-friction discovery of `.env` files and OpenCode provider auth.
/// Never overwrites already-set environment variables and never fails when no keys exist.
/// MoliPanda works 100% in direct/zero-key mode when no keys are found.
pub fn load_optional_env() {
    let mut candidates: Vec<PathBuf> = vec![PathBuf::from(".env")];
    if let Some(cfg) = config_dir() {
        candidates.push(cfg.join("molipanda").join(".env"));
    }
    if let Some(home) = home_dir() {
        candidates.push(home.join(".molipanda").join(".env"));
    }
    for path in candidates {
        if path.is_file() {
            load_dotenv_file(&path);
        }
    }
    load_opencode_auth_fallback();
}

fn load_dotenv_file(path: &Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim();
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        if std::env::var_os(key).is_some() {
            continue;
        }
        let val = unquote(v.trim());
        if !val.is_empty() {
            std::env::set_var(key, val);
        }
    }
}

fn unquote(s: &str) -> String {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

/// If the user already configured Drex, Jev, WebJev, or OpenRouter inside OpenCode's
/// local auth store (`~/.local/share/opencode/auth.json`), reuse those keys seamlessly
/// without asking the user to re-enter them in MoliPanda. Never overrides explicit env vars.
fn load_opencode_auth_fallback() {
    let Some(home) = home_dir() else {
        return;
    };
    let auth_paths = [
        home.join(".local/share/opencode/auth.json"),
        home.join(".config/opencode/auth.json"),
    ];
    for p in auth_paths {
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        for (provider, entry) in &map {
            let key = entry
                .get("key")
                .or_else(|| entry.get("apiKey"))
                .or_else(|| entry.get("api_key"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let Some(secret) = key else { continue };
            let p_low = provider.to_lowercase();
            let env_name = if p_low.contains("nace") || p_low.contains("drex") {
                Some("NACE_API_KEY")
            } else if p_low.contains("webjev") {
                Some("WEBJEV_API_KEY")
            } else if p_low == "jev" || p_low.contains("typesafe") {
                Some("JEV_API_KEY")
            } else if p_low == "openrouter" {
                Some("OPENROUTER_API_KEY")
            } else {
                None
            };
            if let Some(target_var) = env_name {
                if std::env::var_os(target_var).is_none() {
                    std::env::set_var(target_var, secret);
                }
            }
        }
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg));
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        if !appdata.is_empty() {
            return Some(PathBuf::from(appdata));
        }
    }
    home_dir().map(|h| h.join(".config"))
}
