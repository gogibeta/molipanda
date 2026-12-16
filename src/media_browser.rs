//! Tier 3 — Hardened Media & Universal Fallback Browser Engine
//!
//! Launches a stripped, low-RAM/low-CPU Chromium-class browser (`ungoogled-chromium`,
//! `chromium`, `google-chrome`, `brave`, or `msedge`) controlled natively over
//! MoliPanda's pure-Rust CDP WebSocket client (`src/cdp.rs`).
//!
//! Used automatically (or via `--engine media`) when Moli cannot handle a workload:
//! - Live WebRTC video/audio calls (Google Meet, Zoom, Teams, Discord, Jitsi)
//! - Interactive YouTube / Twitch / DRM / WebGL / Canvas apps
//! - Heavy JS SPAs or pages where Moli hangs, fails, or reports unsupported browser
//! - Direct OBS Studio / C++ / Rust streamer capture via Xvfb + PulseAudio/PipeWire null sink

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::{Child, Command};


#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaDisplayMode {
    /// `--headless=new`: lowest overhead for JS-heavy SPAs, WebGL, PDFs, or audio-only bots.
    Headless,
    /// Spawns an isolated Xvfb display (`:N`) + optional PulseAudio/PipeWire null sink
    /// so external C++/Rust/FFmpeg/OBS pipelines can capture 720p/1080p video + synced audio.
    VirtualDisplay,
    /// Launches a real OS window on the user's current desktop (`DISPLAY` / Wayland / Win / macOS).
    NativeWindow,
}

#[derive(Debug, Clone)]
pub struct MediaBrowserConfig {
    pub chrome_bin: Option<PathBuf>,
    pub host: String,
    pub port: u16,
    pub display_mode: MediaDisplayMode,
    pub width: u32,
    pub height: u32,
    pub audio_sink: bool,
    pub gpu: bool,
    pub kiosk: bool,
    pub app_url: Option<String>,
    pub profile_dir: Option<PathBuf>,
    pub proxy: Option<String>,
    pub user_agent: Option<String>,
    pub max_old_space_mb: u32,
}

impl Default for MediaBrowserConfig {
    fn default() -> Self {
        let max_old_space_mb = std::env::var("MOLIPANDA_MAX_OLD_SPACE_MB")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(256);
        let gpu = std::env::var("MOLIPANDA_MEDIA_GPU")
            .map(|v| v != "0" && !v.is_empty())
            .unwrap_or(false);
        Self {
            chrome_bin: None,
            host: "127.0.0.1".to_string(),
            port: 0,
            display_mode: MediaDisplayMode::Headless,
            width: 1280,
            height: 720,
            audio_sink: false,
            gpu,
            kiosk: false,
            app_url: None,
            profile_dir: None,
            proxy: None,
            user_agent: None,
            max_old_space_mb,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaBrowserInfo {
    pub binary: String,
    pub http_base: String,
    pub display_mode: MediaDisplayMode,
    pub width: u32,
    pub height: u32,
    pub display: Option<String>,
    pub audio_sink_name: Option<String>,
    pub audio_monitor: Option<String>,
    pub pid: Option<u32>,
}

pub struct MediaBrowserProcess {
    child: Child,
    xvfb_child: Option<Child>,
    pub host: String,
    pub port: u16,
    pub binary: PathBuf,
    pub display_mode: MediaDisplayMode,
    pub width: u32,
    pub height: u32,
    pub display: Option<String>,
    pub audio_sink_name: Option<String>,
    pub audio_monitor: Option<String>,
    audio_module_id: Option<String>,
    ephemeral_profile: Option<PathBuf>,
}

impl MediaBrowserProcess {
    /// Locate a Chromium-class binary, preferring `ungoogled-chromium` for lowest RAM/CPU.
    pub fn find_binary(explicit: Option<&PathBuf>) -> Option<PathBuf> {
        if let Some(p) = explicit {
            if p.exists() {
                return Some(p.clone());
            }
        }
        if let Ok(env_bin) = std::env::var("MOLIPANDA_CHROME_BIN") {
            let p = PathBuf::from(env_bin);
            if p.exists() {
                return Some(p);
            }
        }
        let candidates: &[&str] = if cfg!(target_os = "windows") {
            &[
                "chrome.exe",
                "chromium.exe",
                "msedge.exe",
                "brave.exe",
            ]
        } else if cfg!(target_os = "macos") {
            &[
                "/Applications/Chromium.app/Contents/MacOS/Chromium",
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            ]
        } else {
            &[
                "ungoogled-chromium",
                "chromium",
                "chromium-browser",
                "google-chrome",
                "google-chrome-stable",
                "brave-browser",
                "microsoft-edge",
            ]
        };

        for cand in candidates {
            let p = PathBuf::from(cand);
            if p.is_absolute() && p.exists() {
                return Some(p);
            }
            if let Ok(path_var) = std::env::var("PATH") {
                for dir in std::env::split_paths(&path_var) {
                    let full = dir.join(cand);
                    if full.exists() {
                        return Some(full);
                    }
                }
            }
        }

        if cfg!(target_os = "windows") {
            for base in [
                std::env::var("PROGRAMFILES").ok(),
                std::env::var("PROGRAMFILES(X86)").ok(),
                std::env::var("LOCALAPPDATA").ok(),
            ]
            .into_iter()
            .flatten()
            {
                for rel in [
                    "Google\\Chrome\\Application\\chrome.exe",
                    "Chromium\\Application\\chrome.exe",
                    "Microsoft\\Edge\\Application\\msedge.exe",
                    "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
                ] {
                    let p = PathBuf::from(&base).join(rel);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    pub fn has_xvfb() -> bool {
        find_in_path("Xvfb").is_some()
    }

    pub fn has_pactl() -> bool {
        find_in_path("pactl").is_some()
    }

    fn pick_free_port(host: &str) -> Result<u16> {
        let listener = TcpListener::bind(format!("{}:0", host))
            .context("Failed to bind ephemeral TCP port for Media Browser")?;
        Ok(listener.local_addr()?.port())
    }

    fn pick_free_display() -> u16 {
        for num in 95..199u16 {
            let lock_path = format!("/tmp/.X{}-lock", num);
            let sock_path = format!("/tmp/.X11-unix/X{}", num);
            if !std::path::Path::new(&lock_path).exists()
                && !std::path::Path::new(&sock_path).exists()
            {
                return num;
            }
        }
        99
    }

    pub async fn spawn(cfg: MediaBrowserConfig) -> Result<Self> {
        let bin = Self::find_binary(cfg.chrome_bin.as_ref()).ok_or_else(|| {
            anyhow!(
                "No Chromium-class browser found for Tier 3 Media/Fallback mode. \
                 Install `ungoogled-chromium` or `chromium` (e.g. `sudo apt install chromium`), \
                 or set MOLIPANDA_CHROME_BIN / --chrome-bin."
            )
        })?;

        let port = if cfg.port == 0 {
            Self::pick_free_port(&cfg.host)?
        } else {
            cfg.port
        };

        let (profile_dir, ephemeral_profile) = if let Some(ref p) = cfg.profile_dir {
            std::fs::create_dir_all(p)
                .with_context(|| format!("Failed to create media profile dir {}", p.display()))?;
            (p.clone(), None)
        } else {
            let tmp = std::env::temp_dir().join(format!("molipanda_media_{}", port));
            std::fs::create_dir_all(&tmp)?;
            (tmp.clone(), Some(tmp))
        };

        // Optional Xvfb virtual display on Linux for OBS / C++ / FFmpeg screen capture
        let mut xvfb_child = None;
        let mut display_str: Option<String> = None;
        let effective_mode = match cfg.display_mode {
            MediaDisplayMode::VirtualDisplay => {
                if cfg!(target_os = "linux") && Self::has_xvfb() {
                    let disp_num = Self::pick_free_display();
                    let disp = format!(":{}", disp_num);
                    let screen = format!("{}x{}x24", cfg.width, cfg.height);
                    let xchild = Command::new("Xvfb")
                        .arg(&disp)
                        .arg("-screen")
                        .arg("0")
                        .arg(&screen)
                        .arg("-ac")
                        .arg("+extension")
                        .arg("RANDR")
                        .arg("-nolisten")
                        .arg("tcp")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .kill_on_drop(true)
                        .spawn()
                        .context("Failed to spawn Xvfb virtual display")?;
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    xvfb_child = Some(xchild);
                    display_str = Some(disp);
                    MediaDisplayMode::VirtualDisplay
                } else {
                    MediaDisplayMode::Headless
                }
            }
            MediaDisplayMode::NativeWindow => {
                display_str = std::env::var("DISPLAY").ok();
                MediaDisplayMode::NativeWindow
            }
            MediaDisplayMode::Headless => MediaDisplayMode::Headless,
        };

        // Optional PulseAudio / PipeWire null sink for clean isolated audio capture
        let mut audio_sink_name = None;
        let mut audio_monitor = None;
        let mut audio_module_id = None;
        if cfg.audio_sink && cfg!(target_os = "linux") && Self::has_pactl() {
            let sink = format!("molipanda_sink_{}", port);
            let out = Command::new("pactl")
                .args([
                    "load-module",
                    "module-null-sink",
                    &format!("sink_name={}", sink),
                    &format!("sink_properties=device.description=MoliPanda_{}", port),
                ])
                .output()
                .await;
            if let Ok(o) = out {
                if o.status.success() {
                    let mod_id = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if !mod_id.is_empty() {
                        audio_module_id = Some(mod_id);
                        audio_monitor = Some(format!("{}.monitor", sink));
                        audio_sink_name = Some(sink);
                    }
                }
            }
        }

        let mut cmd = Command::new(&bin);
        cmd.arg(format!("--remote-debugging-port={}", port))
            .arg(format!("--remote-debugging-address={}", cfg.host))
            .arg("--remote-allow-origins=*")
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg(format!("--window-size={},{}", cfg.width, cfg.height))
            .arg("--window-position=0,0")
            // Hardened low-RAM / low-CPU flags (strip Chromium background bloat)
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-extensions")
            .arg("--disable-sync")
            .arg("--disable-background-networking")
            .arg("--disable-component-update")
            .arg("--disable-default-apps")
            .arg("--disable-domain-reliability")
            .arg("--disable-client-side-phishing-detection")
            .arg("--metrics-recording-only")
            .arg("--disable-dev-shm-usage")
            .arg("--disable-crash-reporter")
            .arg("--disable-breakpad")
            .arg("--disk-cache-size=16777216")
            .arg("--media-cache-size=16777216")
            // v0.7.0: Do not cap renderer processes to 2 so cross-site BrowserContext disposal cleanly reaps old heaps.
            .arg("--disable-back-forward-cache")
            // Stealth baseline
            .arg("--disable-blink-features=AutomationControlled");

        let is_live_media_session = !matches!(effective_mode, MediaDisplayMode::Headless)
            || cfg.audio_sink
            || std::env::var("MOLIPANDA_MEDIA_ANTI_THROTTLE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);

        if is_live_media_session {
            // Live Meet / OBS / VirtualDisplay / NativeWindow: keep audio service & full playback
            cmd.arg("--disable-features=Translate,OptimizationHints,MediaRouter,CalculateNativeWinOcclusion,BackForwardCache,SpareRendererForSitePerProcess,InterestFeedContentSuggestions,AutofillServerCommunication,CertificateTransparencyComponentUpdater")
                .arg(format!("--js-flags=--max-old-space-size={}", cfg.max_old_space_mb))
                .arg("--disable-background-timer-throttling")
                .arg("--disable-renderer-backgrounding")
                .arg("--disable-backgrounding-occluded-windows")
                .arg("--autoplay-policy=no-user-gesture-required")
                .arg("--use-fake-ui-for-media-stream")
                .arg("--use-fake-device-for-media-stream");
        } else {
            // Headless Tier 3 fallback: strip BFCache, spare renderer, out-of-process audio,
            // and eager video autoplay to cut peak RAM without breaking JS/SPA rendering.
            let headless_heap = cfg.max_old_space_mb.min(192);
            cmd.arg("--disable-features=Translate,OptimizationHints,MediaRouter,CalculateNativeWinOcclusion,BackForwardCache,SpareRendererForSitePerProcess,InterestFeedContentSuggestions,AutofillServerCommunication,CertificateTransparencyComponentUpdater,MediaFeeds,AudioServiceOutOfProcess")
                .arg(format!("--js-flags=--max-old-space-size={}", headless_heap));
        }

        // Sandbox handling on root/container environments
        if cfg!(target_os = "linux") {
            cmd.arg("--no-sandbox");
        }

        match effective_mode {
            MediaDisplayMode::Headless => {
                cmd.arg("--headless=new");
                if !cfg.gpu {
                    cmd.arg("--disable-gpu").arg("--in-process-gpu");
                }
            }
            MediaDisplayMode::VirtualDisplay | MediaDisplayMode::NativeWindow => {
                if cfg.kiosk {
                    cmd.arg("--kiosk");
                }
                if !cfg.gpu {
                    cmd.arg("--disable-gpu-sandbox");
                } else if cfg!(target_os = "linux") {
                    cmd.arg("--enable-features=VaapiVideoDecodeLinuxGL,VaapiVideoDecoder")
                        .arg("--ignore-gpu-blocklist");
                }
            }
        }

        if let Some(ref proxy) = cfg.proxy {
            cmd.arg(format!("--proxy-server={}", proxy));
        }

        // v0.6.3: Use explicit UA if provided; otherwise in headless mode derive a clean
        // non-HeadlessChrome UA matching the exact installed Chromium major version so
        // User-Agent, Sec-CH-UA, and JS engine features stay 100% honest and consistent.
        if let Some(ref ua) = cfg.user_agent {
            cmd.arg(format!("--user-agent={}", ua));
        } else if effective_mode == MediaDisplayMode::Headless {
            if let Some(ua) = detect_clean_chromium_ua(&bin) {
                cmd.arg(format!("--user-agent={}", ua));
            }
        }
        if let Ok(tz) = std::env::var("MOLIPANDA_TIMEZONE") {
            let tz = tz.trim();
            if !tz.is_empty() {
                cmd.env("TZ", tz);
            }
        }

        if let Some(ref app_url) = cfg.app_url {
            cmd.arg(format!("--app={}", app_url));
        } else {
            cmd.arg("about:blank");
        }

        if let Some(ref disp) = display_str {
            cmd.env("DISPLAY", disp);
        }
        if let Some(ref sink) = audio_sink_name {
            cmd.env("PULSE_SINK", sink);
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let child = cmd
            .spawn()
            .with_context(|| format!("Failed to spawn media browser at {}", bin.display()))?;

        let proc = Self {
            child,
            xvfb_child,
            host: cfg.host.clone(),
            port,
            binary: bin,
            display_mode: effective_mode,
            width: cfg.width,
            height: cfg.height,
            display: display_str,
            audio_sink_name,
            audio_monitor,
            audio_module_id,
            ephemeral_profile,
        };

        // Wait until CDP HTTP server responds on /json/version
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()?;
        let url = format!("http://{}:{}/json/version", proc.host, proc.port);
        let mut ready = false;
        for _ in 0..100 {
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
                "Tier 3 Media Browser did not become ready on {} within 10 seconds",
                url
            ));
        }

        Ok(proc)
    }

    pub fn http_base(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    pub fn info(&self) -> MediaBrowserInfo {
        MediaBrowserInfo {
            binary: self.binary.display().to_string(),
            http_base: self.http_base(),
            display_mode: self.display_mode,
            width: self.width,
            height: self.height,
            display: self.display.clone(),
            audio_sink_name: self.audio_sink_name.clone(),
            audio_monitor: self.audio_monitor.clone(),
            pid: self.child.id(),
        }
    }

    pub async fn shutdown(&mut self) {
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        if let Some(ref mut xvfb) = self.xvfb_child {
            let _ = xvfb.kill().await;
            let _ = xvfb.wait().await;
        }
        if let Some(ref mod_id) = self.audio_module_id.take() {
            let _ = Command::new("pactl")
                .args(["unload-module", mod_id])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await;
        }
        if let Some(ref tmp) = self.ephemeral_profile.take() {
            let _ = std::fs::remove_dir_all(tmp);
        }
    }
}

impl Drop for MediaBrowserProcess {
    fn drop(&mut self) {
        if let Some(ref mod_id) = self.audio_module_id.take() {
            let _ = std::process::Command::new("pactl")
                .args(["unload-module", mod_id])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        if let Some(ref tmp) = self.ephemeral_profile.take() {
            let _ = std::fs::remove_dir_all(tmp);
        }
    }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var("PATH").ok()?;
    for dir in std::env::split_paths(&path_var) {
        let cand = dir.join(name);
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

/// JavaScript helper injected via CDP (`meet_optimize` MCP tool) to minimize CPU/RAM
/// during live Google Meet sessions: mutes mic/camera (zero local encoding), dismisses
/// common overlays, hides chat/self-view, and reports active `<video>` resolution & state.
pub const GOOGLE_MEET_OPTIMIZE_JS: &str = r#"(function() {
  const actions = [];
  const clickByAria = (patterns) => {
    const btns = Array.from(document.querySelectorAll('button, [role="button"]'));
    for (const b of btns) {
      const label = ((b.getAttribute('aria-label') || '') + ' ' + (b.innerText || '')).toLowerCase();
      for (const p of patterns) {
        if (label.includes(p)) {
          b.click();
          return label.trim().slice(0, 60);
        }
      }
    }
    return null;
  };
  // Ensure microphone is turned off
  const mic = clickByAria(['turn off microphone']);
  if (mic) actions.push('muted_mic:' + mic);
  // Ensure camera is turned off (eliminates local WebRTC video encode CPU)
  const cam = clickByAria(['turn off camera']);
  if (cam) actions.push('disabled_cam:' + cam);
  // Dismiss common info/got-it banners
  const gotIt = clickByAria(['got it', 'dismiss']);
  if (gotIt) actions.push('dismissed:' + gotIt);

  const videos = Array.from(document.querySelectorAll('video')).map(v => ({
    width: v.videoWidth || 0,
    height: v.videoHeight || 0,
    paused: v.paused,
    readyState: v.readyState,
    currentTime: Math.round((v.currentTime || 0) * 100) / 100
  }));

  return {
    url: location.href,
    title: document.title,
    actions,
    active_videos: videos.filter(v => v.width > 0 && v.height > 0),
    total_video_elements: videos.length
  };
})()"#;

/// Detect the installed Chromium/Chrome major version via `--version` and build a
/// clean, platform-native User-Agent without the `HeadlessChrome/` marker.
fn detect_clean_chromium_ua(binary: &std::path::Path) -> Option<String> {
    let out = std::process::Command::new(binary)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let major = text
        .split_whitespace()
        .find_map(|tok| {
            let first = tok.split(".").next()?;
            if first.len() >= 2 && first.chars().all(|c| c.is_ascii_digit()) && tok.contains(".") {
                Some(first.to_string())
            } else {
                None
            }
        })?;
    #[cfg(target_os = "macos")]
    let os_part = "Macintosh; Intel Mac OS X 10_15_7";
    #[cfg(target_os = "windows")]
    let os_part = "Windows NT 10.0; Win64; x64";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let os_part = "X11; Linux x86_64";
    Some(format!(
        "Mozilla/5.0 ({os_part}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36"
    ))
}
