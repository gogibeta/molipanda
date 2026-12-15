use anyhow::{anyhow, Context, Result};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};

use crate::stealth::{DEFAULT_USER_AGENT, STEALTH_INIT_SCRIPT};

#[derive(Debug, Clone)]
pub struct MoliLaunchConfig {
    pub moli_bin: Option<PathBuf>,
    pub host: String,
    pub port: u16,
    pub headed: bool,
    pub stealth: bool,
    #[allow(dead_code)]
    pub profile_dir: Option<PathBuf>,
    pub proxy: Option<String>,
    pub cookie_file: Option<PathBuf>,
    pub cookie_jar: Option<PathBuf>,
    pub user_agent: Option<String>,
    pub accept_lang: Option<String>,
    pub screencast_interval_ms: u64,
    pub load_resources: bool,
}

impl Default for MoliLaunchConfig {
    fn default() -> Self {
        Self {
            moli_bin: None,
            host: "127.0.0.1".to_string(),
            port: 0, // auto-pick free port
            headed: false,
            stealth: true,
            profile_dir: None,
            proxy: None,
            cookie_file: None,
            cookie_jar: None,
            user_agent: None,
            accept_lang: Some("en-US,en".to_string()),
            screencast_interval_ms: 150,
            load_resources: false,
        }
    }
}

pub struct MoliProcess {
    child: Child,
    pub host: String,
    pub port: u16,
    #[allow(dead_code)]
    pub profile_dir: Option<PathBuf>,
    stealth_script_path: Option<PathBuf>,
}

impl MoliProcess {
    pub fn find_binary(explicit: Option<&PathBuf>) -> Result<PathBuf> {
        if let Some(p) = explicit {
            if p.exists() {
                return Ok(p.clone());
            }
            return Err(anyhow!("Specified moli binary does not exist: {}", p.display()));
        }
        if let Ok(env_bin) = std::env::var("MOLI_BIN") {
            let p = PathBuf::from(env_bin);
            if p.exists() {
                return Ok(p);
            }
        }
        // Windows executables carry .exe; also look beside this binary, which is
        // where the installers put both programs.
        let names: &[&str] = if cfg!(target_os = "windows") {
            &["moli.exe", "moli"]
        } else {
            &["moli", "moli.exe"]
        };
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in names {
                    let candidate = dir.join(name);
                    if candidate.exists() {
                        return Ok(candidate);
                    }
                }
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for name in names {
                    let candidate = dir.join(name);
                    if candidate.exists() {
                        return Ok(candidate);
                    }
                }
            }
        }
        if let Some(home) = dirs::home_dir() {
            for dir in [".local/bin", ".cargo/bin"] {
                for name in names {
                    let candidate = home.join(dir).join(name);
                    if candidate.exists() {
                        return Ok(candidate);
                    }
                }
            }
        }
        Err(anyhow!(
            "Could not find `moli` binary in PATH or ~/.local/bin/moli. Install Moli or pass --moli-bin."
        ))
    }

    pub fn pick_free_port(host: &str) -> Result<u16> {
        let listener = TcpListener::bind(format!("{}:0", host))
            .context("Failed to bind ephemeral TCP port for Moli")?;
        Ok(listener.local_addr()?.port())
    }

    pub async fn spawn(cfg: MoliLaunchConfig) -> Result<Self> {
        let bin = Self::find_binary(cfg.moli_bin.as_ref())?;
        let port = if cfg.port == 0 {
            Self::pick_free_port(&cfg.host)?
        } else {
            cfg.port
        };

        let mut cmd = Command::new(&bin);
        cmd.arg("serve")
            .arg("--host")
            .arg(&cfg.host)
            .arg("--port")
            .arg(port.to_string())
            .arg("--remote-allow-origins")
            .arg("*")
            .arg("--log-level")
            .arg("warn");

        // v0.6.0: Headless Moli defaults to ultra-lean `--lazy` mode (no eager image/font
        // downloads) for fast navigation and minimal RAM. Pass `--headed`, `--resources`,
        // or `MOLIPANDA_REALTIME=1` when full realtime layout/resource loading is needed.
        let force_lazy = std::env::var("MOLIPANDA_LAZY")
            .map(|v| v != "0")
            .unwrap_or(false);
        let explicit_realtime = std::env::var("MOLIPANDA_REALTIME")
            .map(|v| v != "0")
            .unwrap_or(false);
        let realtime = !force_lazy && (cfg.headed || cfg.load_resources || explicit_realtime);
        if realtime {
            cmd.arg("--realtime")
                .arg("--resource")
                .arg("--screencast-interval-ms")
                .arg(cfg.screencast_interval_ms.to_string());
        } else {
            // Enable lazy layout so screenshots/bounding boxes work on demand with minimal idle RAM
            cmd.arg("--lazy")
                .arg("--screencast-interval-ms")
                .arg(cfg.screencast_interval_ms.to_string());
            if cfg.load_resources {
                cmd.arg("--resource");
            }
        }
        if std::env::var("MOLIPANDA_DISABLE_WEB_SECURITY")
            .map(|v| v != "0")
            .unwrap_or(false)
        {
            cmd.arg("--disable-web-security");
        }
        if std::env::var("MOLIPANDA_DISABLE_SUBFRAMES")
            .map(|v| v != "0")
            .unwrap_or(false)
        {
            cmd.arg("--disable-subframes");
        }

        if let Some(ref prof) = cfg.profile_dir {
            std::fs::create_dir_all(prof)
                .with_context(|| format!("Failed to create profile dir {}", prof.display()))?;
            cmd.arg("--profile-dir").arg(prof);
        }

        if let Some(ref proxy) = cfg.proxy {
            cmd.arg("--http-proxy").arg(proxy);
        }

        if let Some(ref cf) = cfg.cookie_file {
            if cf.exists() {
                cmd.arg("--cookie").arg(cf);
            }
        }
        if let Some(ref cj) = cfg.cookie_jar {
            cmd.arg("--cookie-jar").arg(cj);
        }

        let ua = cfg
            .user_agent
            .as_deref()
            .unwrap_or(DEFAULT_USER_AGENT);
        cmd.arg("--user-agent").arg(ua);

        if let Some(ref lang) = cfg.accept_lang {
            cmd.arg("--accept-lang").arg(lang);
        }

        let mut stealth_script_path = None;
        if cfg.stealth {
            let tmp_path = std::env::temp_dir().join(format!("molipanda_stealth_{}.js", port));
            let net_tap = std::env::var("MOLIPANDA_NET_TAP")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let script = STEALTH_INIT_SCRIPT
                .replace("__MP_TARGET_OS__", std::env::consts::OS)
                .replace("__MP_NET_TAP__", if net_tap { "true" } else { "false" });
            std::fs::write(&tmp_path, script)
                .context("Failed to write stealth init script")?;
            cmd.arg("--document-start-script-file").arg(&tmp_path);
            stealth_script_path = Some(tmp_path);
        }

        // Moli's Trusted Types sink rejects the plain string that Cloudflare's
        // challenge passes to new Worker(blobUrl), so the non-interactive proof
        // never runs. The patched Moli accepts it; set the flag defensively too.
        cmd.env("MOLI_DISABLE_TRUSTED_TYPES", "1");
        if let Ok(tz) = std::env::var("MOLIPANDA_TIMEZONE") {
            let tz = tz.trim();
            if !tz.is_empty() {
                cmd.env("TZ", tz);
            }
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn moli binary at {}", bin.display()))?;

        let proc = Self {
            child,
            host: cfg.host.clone(),
            port,
            profile_dir: cfg.profile_dir.clone(),
            stealth_script_path,
        };

        // Wait until Moli CDP HTTP server responds on /json/version
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()?;
        let url = format!("http://{}:{}/json/version", proc.host, proc.port);
        let mut ready = false;
        for _ in 0..60 {
            if let Ok(resp) = client.get(&url).send().await {
                if resp.status().is_success() {
                    ready = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if !ready {
            return Err(anyhow!(
                "Moli did not become ready on {} within 6 seconds",
                url
            ));
        }

        Ok(proc)
    }

    pub fn http_base(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    #[allow(dead_code)]
    pub fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    pub async fn shutdown(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        if let Some(ref p) = self.stealth_script_path {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for MoliProcess {
    fn drop(&mut self) {
        if let Some(ref p) = self.stealth_script_path {
            let _ = std::fs::remove_file(p);
        }
    }
}
