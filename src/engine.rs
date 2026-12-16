//! Top-Level 3-Tier Hybrid Engine Router & Universal Automatic Fallback
//!
//! Keeps MoliPanda 100% pure-Rust while routing every workload to the lightest
//! capable engine:
//! - **Tier 1 (Moli)**: Default ultra-low-RAM (~60-150 MB) engine for 95% of web/AI tasks.
//! - **Tier 2 (Direct Stream)**: Zero-browser (~40-80 MB) YouTube/HLS/MP4 fast-path (`src/stream.rs`).
//! - **Tier 3 (Hardened Media Browser)**: On-demand `ungoogled-chromium` / Chromium
//!   (`src/media_browser.rs`) driven over MoliPanda's existing pure-Rust `CdpSession`
//!   for Google Meet, Zoom, Teams, YouTube interactive, WebRTC, DRM, WebGL, and
//!   **universal automatic fallback** whenever Moli hangs, fails, or hits an unsupported page.

use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::Mutex;

use crate::cdp::BrowserController;
use crate::media_browser::{MediaBrowserConfig, MediaBrowserInfo, MediaBrowserProcess};
use crate::moli::{MoliLaunchConfig, MoliProcess};
use crate::stream::StreamManager;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineMode {
    /// Start on Tier 1 (Moli); proactively route media/WebRTC domains to Tier 3,
    /// and reactively fall back to Tier 3 whenever Moli fails or detects unsupported media/JS.
    Auto,
    /// Force Tier 1 (Moli) only — never escalate to Tier 3.
    Moli,
    /// Force Tier 3 (Hardened Chromium) from startup.
    Media,
}

impl EngineMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "moli" | "tier1" | "lite" => Self::Moli,
            "media" | "chromium" | "chrome" | "tier3" => Self::Media,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveTier {
    Moli,
    Media,
}

#[derive(Debug, Clone, Serialize)]
pub struct FallbackEvent {
    pub from: ActiveTier,
    pub to: ActiveTier,
    pub url: String,
    pub reason: String,
}

/// Built-in domains that inherently require real-time WebRTC, live video/audio decode,
/// DRM/EME, or heavy GPU compositing (proactively routed to Tier 3 in `auto` mode).
const DEFAULT_MEDIA_DOMAINS: &[&str] = &[
    "meet.google.com",
    "zoom.us",
    "teams.microsoft.com",
    "teams.live.com",
    "discord.com",
    "meet.jit.si",
    "whereby.com",
    "daily.co",
    "gather.town",
    "webex.com",
    "youtube.com",
    "youtu.be",
    "music.youtube.com",
    "twitch.tv",
    "kick.com",
    "vimeo.com",
    "netflix.com",
    "open.spotify.com",
    "figma.com",
    "canva.com",
];

/// Returns `Some(reason)` if a URL should proactively run on Tier 3 (Hardened Media Browser).
pub fn classify_media_url(url: &str) -> Option<String> {
    let lower = url.to_lowercase();
    let host = extract_host(&lower)?;
    for domain in DEFAULT_MEDIA_DOMAINS {
        if host == *domain || host.ends_with(&format!(".{}", domain)) {
            return Some(format!("proactive_media_domain:{}", domain));
        }
    }
    if let Ok(extra) = std::env::var("MOLIPANDA_MEDIA_DOMAINS") {
        for raw in extra.split(',') {
            let d = raw.trim().to_lowercase();
            if !d.is_empty() && (host == d || host.ends_with(&format!(".{}", d))) {
                return Some(format!("custom_media_domain:{}", d));
            }
        }
    }
    None
}

fn extract_host(url_lower: &str) -> Option<&str> {
    let after_scheme = url_lower
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url_lower);
    let authority = after_scheme.split('/').next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?;
    if host.is_empty() {
        None
    } else {
        Some(host)
    }
}

/// Reactive post-navigation capability probe executed on Tier 1 (Moli) in `auto` mode.
/// Detects pages that Moli cannot render/play properly:
/// 1. Explicit "browser not supported" / "WebRTC not supported" walls
/// 2. Live `<video>` / `<audio>` elements that failed to decode or are stuck at time 0
/// 3. Empty/broken heavy SPA body after navigation
pub const MOLI_INCOMPATIBILITY_PROBE_JS: &str = r#"(function() {
  const txt = (document.body && document.body.innerText ? document.body.innerText : '').toLowerCase();
  const title = (document.title || '').toLowerCase();
  const combined = title + ' ' + txt.slice(0, 2500);

  const unsupportedPhrases = [
    'your browser is not supported',
    'this browser is not supported',
    'browser is no longer supported',
    'please update your browser',
    'unsupported browser',
    'webrtc is not supported',
    'does not support webrtc',
    'enable webgl',
    'webgl is not supported'
  ];
  for (const phrase of unsupportedPhrases) {
    if (combined.includes(phrase)) {
      return { needs_fallback: true, reason: 'unsupported_browser_notice:' + phrase };
    }
  }

  // Only flag video decode failure on an actively playing video or a large primary
  // player that errored/stalled — never on paused SERP preview thumbnails (e.g. Google).
  const videos = Array.from(document.querySelectorAll('video'));
  const brokenPrimaryVideo = videos.some(v => {
    const hasSrc = (v.src && v.src.length > 0) || v.querySelector('source') !== null || v.readyState > 0;
    if (!hasSrc) return false;
    const rect = v.getBoundingClientRect ? v.getBoundingClientRect() : { width: 0, height: 0 };
    const isLarge = rect.width >= 300 && rect.height >= 180;
    const isActivelyPlaying = !v.paused && !v.ended && v.readyState >= 1;
    const decoded = (v.videoWidth || 0) > 0 && (v.currentTime || 0) > 0;
    if (decoded) return false;
    if (v.error && isLarge) return true;
    if (isActivelyPlaying && (v.videoWidth || 0) === 0) return true;
    if (isLarge && v.autoplay && !v.paused && (v.videoWidth || 0) === 0) return true;
    return false;
  });
  if (brokenPrimaryVideo) {
    return { needs_fallback: true, reason: 'video_decode_unavailable_in_moli' };
  }

  // Reactive WAF / Akamai / empty hydrated SPA fallback (e.g. eBay block, Target blank shell)
  const trimmedTxt = txt.trim();
  if (trimmedTxt.length < 420) {
    const wafHit =
      (combined.includes('access denied') && combined.includes('reference #')) ||
      combined.includes('pardon our interruption') ||
      combined.includes('please verify yourself') ||
      combined.includes('security measure') ||
      combined.includes('edgesuite.net') ||
      combined.includes('you do not have permission to access');
    if (wafHit) {
      return { needs_fallback: true, reason: 'waf_block_in_moli' };
    }
    const semanticCount = document.querySelectorAll('a,p,h1,h2,h3,article,main').length;
    const scriptCount = document.scripts ? document.scripts.length : 0;
    if (trimmedTxt.length < 40 && semanticCount === 0 && scriptCount >= 3 && location.href.startsWith('http')) {
      return { needs_fallback: true, reason: 'empty_spa_shell_in_moli' };
    }
  }

  return { needs_fallback: false, reason: null };
})()"#;

struct RouterInner {
    mode: EngineMode,
    active: ActiveTier,
    moli_cfg: MoliLaunchConfig,
    media_cfg: MediaBrowserConfig,
    moli: Option<MoliProcess>,
    media: Option<MediaBrowserProcess>,
    history: Vec<FallbackEvent>,
}

pub struct EngineRouter {
    inner: Mutex<RouterInner>,
}

impl EngineRouter {
    /// Start the router in the requested `EngineMode` and return `(Arc<EngineRouter>, initial_http_base)`.
    pub async fn start(
        mode: EngineMode,
        moli_cfg: MoliLaunchConfig,
        media_cfg: MediaBrowserConfig,
    ) -> Result<(Arc<Self>, String)> {
        match mode {
            EngineMode::Media => {
                let media = MediaBrowserProcess::spawn(media_cfg.clone()).await?;
                let base = media.http_base();
                let router = Arc::new(Self {
                    inner: Mutex::new(RouterInner {
                        mode,
                        active: ActiveTier::Media,
                        moli_cfg,
                        media_cfg,
                        moli: None,
                        media: Some(media),
                        history: Vec::new(),
                    }),
                });
                Ok((router, base))
            }
            EngineMode::Auto | EngineMode::Moli => {
                let moli = MoliProcess::spawn(moli_cfg.clone()).await?;
                let base = moli.http_base();
                let router = Arc::new(Self {
                    inner: Mutex::new(RouterInner {
                        mode,
                        active: ActiveTier::Moli,
                        moli_cfg,
                        media_cfg,
                        moli: Some(moli),
                        media: None,
                        history: Vec::new(),
                    }),
                });
                Ok((router, base))
            }
        }
    }

    #[allow(dead_code)]
    pub async fn mode(&self) -> EngineMode {
        self.inner.lock().await.mode
    }

    pub async fn active_tier(&self) -> ActiveTier {
        self.inner.lock().await.active
    }

    /// Navigate with full 3-tier proactive routing + reactive universal fallback.
    pub async fn smart_goto(&self, ctrl: &BrowserController, url: &str) -> Result<Value> {
        let (mode, active) = {
            let g = self.inner.lock().await;
            (g.mode, g.active)
        };

        // 1. Proactive routing:
        //    (a) In `Auto` mode on Tier 1 Moli, route media/WebRTC/streaming URLs straight to Tier 3.
        //    (b) In `Auto` mode on Tier 3 Media, automatically demote back to Tier 1 Moli when
        //        navigating to a normal non-media URL, shutting down Chromium to reclaim ~400-800 MB RAM
        //        (unless MOLIPANDA_MEDIA_KEEP_ALIVE=1 is set).
        let mut auto_demoted: Option<Value> = None;
        if mode == EngineMode::Auto && active == ActiveTier::Moli {
            if let Some(reason) = classify_media_url(url) {
                if MediaBrowserProcess::find_binary(self.inner.lock().await.media_cfg.chrome_bin.as_ref()).is_some() {
                    let fb = self
                        .switch_to_media(ctrl, Some(url), &reason)
                        .await?;
                    let mut nav = ctrl.goto(url).await?;
                    Self::settle_media_spa(ctrl).await;
                    if let Some(obj) = nav.as_object_mut() {
                        obj.insert("engine".into(), json!("media"));
                        obj.insert("fallback".into(), fb);
                    }
                    return Ok(nav);
                }
            }
        } else if mode == EngineMode::Auto
            && active == ActiveTier::Media
            && !url.starts_with("about:")
            && classify_media_url(url).is_none()
        {
            let keep_alive = std::env::var("MOLIPANDA_MEDIA_KEEP_ALIVE")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if let Ok(demote_info) = self
                .switch_to_moli_with_reason(ctrl, !keep_alive, Some(url), "auto_demote_non_media_url")
                .await
            {
                auto_demoted = Some(demote_info);
            }
        }

        // 1b. Cross-site Tier 3 renderer teardown: when staying on Tier 3 Media and navigating
        //     to a different origin (e.g. youtube.com -> open.spotify.com), open a fresh blank tab
        //     and close the previous tab first so Chromium immediately reaps the old renderer process.
        if active == ActiveTier::Media && self.active_tier().await == ActiveTier::Media {
            let new_host = extract_host(&url.to_lowercase()).map(|s| s.to_string());
            if let Some(nh) = new_host {
                let cur_url = ctrl
                    .eval("location.href")
                    .await
                    .ok()
                    .and_then(|v| v.as_str().map(|s| s.to_lowercase()))
                    .unwrap_or_default();
                let old_host = extract_host(&cur_url).map(|s| s.to_string());
                if let Some(oh) = old_host {
                    if oh != nh && !cur_url.starts_with("about:") {
                        // v0.7.0: Atomically recycle Tier 3 BrowserContext via browser-level CDP
                        // so Chromium deterministically reaps the previous origin's renderer, SW, and V8 heap.
                        let _ = ctrl
                            .eval("(() => { try { window.onbeforeunload = null; document.querySelectorAll('video,audio').forEach(e => { e.pause(); e.removeAttribute('src'); e.load(); }); } catch(_) {} })()")
                            .await;
                        if ctrl.recycle_browser_context().await.is_err() {
                            if let Some(old_id) = ctrl.active_tab_id().await {
                                if ctrl.new_tab(Some("about:blank")).await.is_ok() {
                                    let _ = ctrl.close_tab(Some(&old_id)).await;
                                }
                            }
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    }
                }
            }
        }

        // 2. Attempt navigation on the currently active engine
        match ctrl.goto(url).await {
            Ok(mut nav) => {
                // 3. Reactive universal fallback: if running on Moli in `Auto` mode, probe for
                //    unsupported-browser walls or stuck `<video>` playback.
                if mode == EngineMode::Auto && self.active_tier().await == ActiveTier::Moli {
                    if let Ok(probe) = ctrl.eval(MOLI_INCOMPATIBILITY_PROBE_JS).await {
                        let needs_fb = probe
                            .get("needs_fallback")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        if needs_fb {
                            let reason = probe
                                .get("reason")
                                .and_then(|v| v.as_str())
                                .unwrap_or("moli_capability_gap")
                                .to_string();
                            if MediaBrowserProcess::find_binary(
                                self.inner.lock().await.media_cfg.chrome_bin.as_ref(),
                            )
                            .is_some()
                            {
                                let fb = self.switch_to_media(ctrl, Some(url), &reason).await?;
                                let mut nav2 = ctrl.goto(url).await?;
                                Self::settle_media_spa(ctrl).await;
                                if let Some(obj) = nav2.as_object_mut() {
                                    obj.insert("engine".into(), json!("media"));
                                    obj.insert("fallback".into(), fb);
                                }
                                return Ok(nav2);
                            }
                        }
                    }
                }

                let tier_name = match self.active_tier().await {
                    ActiveTier::Moli => "moli",
                    ActiveTier::Media => "media",
                };
                if let Some(obj) = nav.as_object_mut() {
                    obj.insert("engine".into(), json!(tier_name));
                    if let Some(demote) = auto_demoted {
                        obj.insert("demoted".into(), demote);
                    }
                }
                Ok(nav)
            }
            Err(err) => {
                // 4. Reactive error fallback: Moli hung, crashed, or timed out on a heavy SPA
                if mode == EngineMode::Auto && self.active_tier().await == ActiveTier::Moli {
                    let has_chrome = MediaBrowserProcess::find_binary(
                        self.inner.lock().await.media_cfg.chrome_bin.as_ref(),
                    )
                    .is_some();
                    if has_chrome {
                        let reason = format!("moli_navigation_error:{}", err);
                        let fb = self.switch_to_media(ctrl, Some(url), &reason).await?;
                        let mut nav2 = ctrl.goto(url).await?;
                        if let Some(obj) = nav2.as_object_mut() {
                            obj.insert("engine".into(), json!("media"));
                            obj.insert("fallback".into(), fb);
                        }
                        return Ok(nav2);
                    }
                }
                Err(err)
            }
        }
    }

    /// Seamlessly escalate/switch the live `BrowserController` to Tier 3 (Hardened Chromium),
    /// migrating cookies from Moli without restarting the MCP server.
    pub async fn switch_to_media(
        &self,
        ctrl: &BrowserController,
        target_url: Option<&str>,
        reason: &str,
    ) -> Result<Value> {
        // Export cookies while still attached to Moli (best-effort)
        let saved_cookies = ctrl.get_cookies().await.ok();
        let keep_moli = std::env::var("MOLIPANDA_KEEP_MOLI_ON_ESCALATE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let (media_base, media_info, prev_tier, moli_stopped) = {
            let mut g = self.inner.lock().await;
            let prev = g.active;
            // v0.6.2: Single-browser-resident policy — shut down Tier 1 Moli before
            // spawning Tier 3 Chromium so accumulated Moli RAM (~75-400 MB) never stacks
            // on top of Chromium's peak footprint.
            let mut stopped_moli = false;
            if !keep_moli {
                if let Some(mut m) = g.moli.take() {
                    m.shutdown().await;
                    stopped_moli = true;
                }
            }
            if g.media.is_none() {
                let media = MediaBrowserProcess::spawn(g.media_cfg.clone()).await?;
                g.media = Some(media);
            }
            g.active = ActiveTier::Media;
            let base = g.media.as_ref().unwrap().http_base();
            let info = g.media.as_ref().unwrap().info();
            g.history.push(FallbackEvent {
                from: prev,
                to: ActiveTier::Media,
                url: target_url.unwrap_or("").to_string(),
                reason: reason.to_string(),
            });
            (base, info, prev, stopped_moli)
        };

        ctrl.switch_backend(media_base).await?;
        // v0.7.1: Immediately move the initial Tier 3 tab into an isolated BrowserContext
        // (never navigate Chromium's default BrowserContext to YouTube/heavy sites, because
        // the default BrowserContext cannot be disposed and retains ServiceWorkers/renderers).
        let _ = ctrl.recycle_browser_context().await;

        // Re-hydrate cookies into Tier 3 (best-effort)
        let mut migrated_cookies = 0usize;
        if let Some(cookies) = saved_cookies {
            for c in cookies {
                let dom = if c.domain.is_empty() { None } else { Some(c.domain.as_str()) };
                let path = if c.path.is_empty() { None } else { Some(c.path.as_str()) };
                if ctrl
                    .set_cookie(&c.name, &c.value, dom, path, None, Some(c.secure), Some(c.http_only))
                    .await
                    .is_ok()
                {
                    migrated_cookies += 1;
                }
            }
        }

        Ok(json!({
            "switched": true,
            "from": prev_tier,
            "to": "media",
            "reason": reason,
            "moli_stopped": moli_stopped,
            "migrated_cookies": migrated_cookies,
            "media_browser": media_info
        }))
    }

    /// Brief bounded hydration settle (up to 1.8s) for heavy Tier 3 SPAs like YouTube Home
    /// whose initial `domcontentloaded` body is an empty Polymer shell.
    async fn settle_media_spa(ctrl: &BrowserController) {
        for _ in 0..12 {
            if let Ok(len) = ctrl
                .eval("document.body ? document.body.innerText.trim().length : 0")
                .await
            {
                if len.as_u64().unwrap_or(0) >= 120 {
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
    }

    /// Switch back to Tier 1 (Moli) to reclaim RAM once heavy media/Meet work is finished.
    /// Optionally shuts down Tier 3 Chromium if `shutdown_media` is true.
    pub async fn switch_to_moli(
        &self,
        ctrl: &BrowserController,
        shutdown_media: bool,
    ) -> Result<Value> {
        self.switch_to_moli_with_reason(ctrl, shutdown_media, None, "manual_switch_to_moli")
            .await
    }

    pub async fn switch_to_moli_with_reason(
        &self,
        ctrl: &BrowserController,
        shutdown_media: bool,
        target_url: Option<&str>,
        reason: &str,
    ) -> Result<Value> {
        let saved_cookies = ctrl.get_cookies().await.ok();

        let (moli_base, prev_tier, media_stopped) = {
            let mut g = self.inner.lock().await;
            let prev = g.active;
            if g.moli.is_none() {
                let moli = MoliProcess::spawn(g.moli_cfg.clone()).await?;
                g.moli = Some(moli);
            }
            g.active = ActiveTier::Moli;
            let base = g.moli.as_ref().unwrap().http_base();
            let mut stopped = false;
            if shutdown_media {
                if let Some(mut m) = g.media.take() {
                    m.shutdown().await;
                    stopped = true;
                }
            }
            g.history.push(FallbackEvent {
                from: prev,
                to: ActiveTier::Moli,
                url: target_url.unwrap_or("").to_string(),
                reason: reason.to_string(),
            });
            (base, prev, stopped)
        };

        ctrl.switch_backend(moli_base).await?;

        let mut migrated_cookies = 0usize;
        if let Some(cookies) = saved_cookies {
            for c in cookies {
                let dom = if c.domain.is_empty() { None } else { Some(c.domain.as_str()) };
                let path = if c.path.is_empty() { None } else { Some(c.path.as_str()) };
                if ctrl
                    .set_cookie(&c.name, &c.value, dom, path, None, Some(c.secure), Some(c.http_only))
                    .await
                    .is_ok()
                {
                    migrated_cookies += 1;
                }
            }
        }

        Ok(json!({
            "switched": true,
            "from": prev_tier,
            "to": "moli",
            "reason": reason,
            "media_browser_stopped": media_stopped,
            "migrated_cookies": migrated_cookies
        }))
    }

    pub async fn status(&self) -> Value {
        let g = self.inner.lock().await;
        let media_info: Option<MediaBrowserInfo> = g.media.as_ref().map(|m| m.info());
        let chrome_found = MediaBrowserProcess::find_binary(g.media_cfg.chrome_bin.as_ref())
            .map(|p| p.display().to_string());
        json!({
            "mode": g.mode,
            "active_tier": g.active,
            "tier1_moli": {
                "running": g.moli.is_some(),
                "http_base": g.moli.as_ref().map(|m| m.http_base()),
                "pid": g.moli.as_ref().and_then(|m| m.pid()),
            },
            "tier2_stream": StreamManager::detect_tools(),
            "tier3_media": {
                "running": g.media.is_some(),
                "detected_binary": chrome_found,
                "xvfb_available": MediaBrowserProcess::has_xvfb(),
                "pactl_available": MediaBrowserProcess::has_pactl(),
                "active_instance": media_info,
            },
            "fallback_history": g.history,
        })
    }

    pub async fn shutdown(&self) {
        let mut g = self.inner.lock().await;
        if let Some(mut m) = g.moli.take() {
            m.shutdown().await;
        }
        if let Some(mut mb) = g.media.take() {
            mb.shutdown().await;
        }
    }

    /// Helper for explicit `switch_engine` calls that accept `"moli"` or `"media"`.
    pub async fn switch_engine(
        &self,
        ctrl: &BrowserController,
        target: &str,
        shutdown_previous: bool,
    ) -> Result<Value> {
        match target.trim().to_lowercase().as_str() {
            "media" | "chromium" | "chrome" | "tier3" => {
                self.switch_to_media(ctrl, None, "manual_switch_to_media")
                    .await
            }
            "moli" | "tier1" | "lite" => self.switch_to_moli(ctrl, shutdown_previous).await,
            other => Err(anyhow!(
                "Unknown target engine '{}'. Use 'moli' (Tier 1) or 'media' (Tier 3 Chromium).",
                other
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_media_and_normal_urls() {
        assert!(classify_media_url("https://meet.google.com/abc-defg-hij").is_some());
        assert!(classify_media_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ").is_some());
        assert!(classify_media_url("https://zoom.us/j/123456").is_some());
        assert!(classify_media_url("https://teams.microsoft.com/l/meetup-join/x").is_some());
        assert!(classify_media_url("https://example.com").is_none());
        assert!(classify_media_url("https://basescan.org/tx/0x123").is_none());
    }

    #[test]
    fn parses_engine_modes() {
        assert_eq!(EngineMode::parse("auto"), EngineMode::Auto);
        assert_eq!(EngineMode::parse("moli"), EngineMode::Moli);
        assert_eq!(EngineMode::parse("media"), EngineMode::Media);
        assert_eq!(EngineMode::parse("chromium"), EngineMode::Media);
    }

    #[test]
    fn google_serp_not_classified_as_media_and_probe_is_tightened() {
        assert!(classify_media_url("https://www.google.com/search?q=rust+browser").is_none());
        assert!(MOLI_INCOMPATIBILITY_PROBE_JS.contains("isActivelyPlaying"));
        assert!(MOLI_INCOMPATIBILITY_PROBE_JS.contains("waf_block_in_moli"));
        assert!(MOLI_INCOMPATIBILITY_PROBE_JS.contains("empty_spa_shell_in_moli"));
    }
}
