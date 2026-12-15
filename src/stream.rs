//! Tier 2 — Zero-Browser Direct Media Fast-Path (~40-80 MB RAM)
//!
//! Plays, inspects, records, or restreams YouTube, Twitch, Vimeo, HLS/DASH, and direct
//! video/audio URLs without launching any browser engine.
//!
//! Uses `yt-dlp` (for adaptive stream extraction when installed) + `ffmpeg` / `mpv`
//! (for `-c copy` low-CPU recording, RTMP/RTMPS relay to YouTube Live, or local playback).

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Instant;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
pub struct StreamToolsAvailable {
    pub yt_dlp: Option<String>,
    pub ffmpeg: Option<String>,
    pub mpv: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamInspectResult {
    pub url: String,
    pub title: Option<String>,
    pub duration_secs: Option<f64>,
    pub is_live: bool,
    pub resolution: Option<String>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub direct_urls: Vec<String>,
    pub extractor: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActiveStreamInfo {
    pub id: String,
    pub mode: String,
    pub source_url: String,
    pub destination: Option<String>,
    pub quality: String,
    pub pid: Option<u32>,
    pub uptime_secs: u64,
    pub running: bool,
}

struct ManagedStream {
    id: String,
    mode: String,
    source_url: String,
    destination: Option<String>,
    quality: String,
    started_at: Instant,
    child: Child,
}

#[derive(Default)]
pub struct StreamManager {
    streams: Mutex<HashMap<String, ManagedStream>>,
}

impl StreamManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            streams: Mutex::new(HashMap::new()),
        })
    }

    pub fn detect_tools() -> StreamToolsAvailable {
        StreamToolsAvailable {
            yt_dlp: find_bin(&["yt-dlp", "yt-dlp.exe"]).map(|p| p.display().to_string()),
            ffmpeg: find_bin(&["ffmpeg", "ffmpeg.exe"]).map(|p| p.display().to_string()),
            mpv: find_bin(&["mpv", "mpv.exe"]).map(|p| p.display().to_string()),
        }
    }

    /// Returns true if a URL is a direct media stream (`.mp4`, `.m3u8`, `.webm`, `.mkv`, `.mp3`, `.ts`).
    pub fn is_direct_media_url(url: &str) -> bool {
        let lower = url.to_lowercase();
        let path_part = lower.split('?').next().unwrap_or(&lower);
        [".mp4", ".m3u8", ".mpd", ".webm", ".mkv", ".mov", ".ts", ".mp3", ".opus", ".aac", ".ogg"]
            .iter()
            .any(|ext| path_part.ends_with(ext))
    }

    /// Resolve video/audio metadata & direct stream URLs with zero browser overhead.
    pub async fn inspect(url: &str, quality: &str) -> Result<StreamInspectResult> {
        if Self::is_direct_media_url(url) {
            let mut res = StreamInspectResult {
                url: url.to_string(),
                title: None,
                duration_secs: None,
                is_live: url.to_lowercase().contains(".m3u8"),
                resolution: None,
                vcodec: None,
                acodec: None,
                direct_urls: vec![url.to_string()],
                extractor: "direct".to_string(),
            };
            // v0.6.0: Probe direct media URLs with ffprobe when installed
            if let Some(ffprobe) = find_bin(&["ffprobe", "ffprobe.exe"]) {
                let probe_fut = Command::new(&ffprobe)
                    .args([
                        "-v", "quiet",
                        "-print_format", "json",
                        "-show_format",
                        "-show_streams",
                        url,
                    ])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .output();
                if let Ok(Ok(out)) = tokio::time::timeout(std::time::Duration::from_secs(8), probe_fut).await {
                    if out.status.success() {
                        if let Ok(v) = serde_json::from_slice::<Value>(&out.stdout) {
                            res.extractor = "ffprobe".to_string();
                            if let Some(dur) = v
                                .get("format")
                                .and_then(|f| f.get("duration"))
                                .and_then(|d| d.as_str())
                                .and_then(|s| s.parse::<f64>().ok())
                            {
                                res.duration_secs = Some(dur);
                            }
                            if let Some(title) = v
                                .get("format")
                                .and_then(|f| f.get("tags"))
                                .and_then(|t| t.get("title"))
                                .and_then(|s| s.as_str())
                            {
                                res.title = Some(title.to_string());
                            }
                            if let Some(streams) = v.get("streams").and_then(|s| s.as_array()) {
                                for st in streams {
                                    match st.get("codec_type").and_then(|c| c.as_str()) {
                                        Some("video") if res.vcodec.is_none() => {
                                            res.vcodec = st.get("codec_name").and_then(|c| c.as_str()).map(|s| s.to_string());
                                            if let (Some(w), Some(h)) = (
                                                st.get("width").and_then(|x| x.as_u64()),
                                                st.get("height").and_then(|x| x.as_u64()),
                                            ) {
                                                res.resolution = Some(format!("{}x{}", w, h));
                                            }
                                        }
                                        Some("audio") if res.acodec.is_none() => {
                                            res.acodec = st.get("codec_name").and_then(|c| c.as_str()).map(|s| s.to_string());
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                }
            }
            return Ok(res);
        }

        let ytdlp = find_bin(&["yt-dlp", "yt-dlp.exe"]).ok_or_else(|| {
            anyhow!(
                "Tier 2 direct media extraction requires `yt-dlp` for YouTube/Twitch/Vimeo URLs. \
                 Install it (e.g. `sudo apt install yt-dlp` or `pip install -U yt-dlp`), \
                 or use Tier 3 (`--engine media`) to open the page in Chromium."
            )
        })?;

        let fmt = format_selector(quality);
        let out = Command::new(&ytdlp)
            .args(["--no-playlist", "--dump-single-json", "-f", &fmt, url])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .context("Failed to execute yt-dlp")?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(anyhow!("yt-dlp inspect failed: {}", err.trim()));
        }

        let v: Value = serde_json::from_slice(&out.stdout)
            .context("Failed to parse yt-dlp JSON metadata")?;

        let mut direct_urls = Vec::new();
        if let Some(req_fmts) = v.get("requested_formats").and_then(|x| x.as_array()) {
            for f in req_fmts {
                if let Some(u) = f.get("url").and_then(|x| x.as_str()) {
                    direct_urls.push(u.to_string());
                }
            }
        } else if let Some(u) = v.get("url").and_then(|x| x.as_str()) {
            direct_urls.push(u.to_string());
        }

        Ok(StreamInspectResult {
            url: url.to_string(),
            title: v.get("title").and_then(|x| x.as_str()).map(|s| s.to_string()),
            duration_secs: v.get("duration").and_then(|x| x.as_f64()),
            is_live: v.get("is_live").and_then(|x| x.as_bool()).unwrap_or(false),
            resolution: v
                .get("resolution")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            vcodec: v.get("vcodec").and_then(|x| x.as_str()).map(|s| s.to_string()),
            acodec: v.get("acodec").and_then(|x| x.as_str()).map(|s| s.to_string()),
            direct_urls,
            extractor: v
                .get("extractor")
                .and_then(|x| x.as_str())
                .unwrap_or("yt-dlp")
                .to_string(),
        })
    }

    /// Start a managed zero-browser Tier 2 media worker (`record`, `relay`, or `play`).
    pub async fn start(
        &self,
        mode: &str,
        url: &str,
        destination: Option<&str>,
        quality: &str,
    ) -> Result<ActiveStreamInfo> {
        let mode_l = mode.to_lowercase();
        let id = format!("stream_{}", &uuid::Uuid::new_v4().to_string()[..8]);

        let mut child = match mode_l.as_str() {
            "play" => {
                let mpv = find_bin(&["mpv", "mpv.exe"]).ok_or_else(|| {
                    anyhow!(
                        "`mpv` is required for zero-browser local playback (`stream play`). \
                         Install `mpv` or use `stream record` / `stream relay` with `ffmpeg`."
                    )
                })?;
                let mut cmd = Command::new(mpv);
                cmd.arg("--no-terminal")
                    .arg(format!("--ytdl-format={}", format_selector(quality)))
                    .arg(url)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                cmd.spawn().context("Failed to launch mpv")?
            }
            "record" => {
                let dest = destination.ok_or_else(|| {
                    anyhow!("`record` mode requires an output file path (e.g. output.mp4)")
                })?;
                let inspected = Self::inspect(url, quality).await?;
                if inspected.direct_urls.is_empty() {
                    return Err(anyhow!("No playable media URLs resolved for {}", url));
                }
                let ffmpeg = find_bin(&["ffmpeg", "ffmpeg.exe"]).ok_or_else(|| {
                    anyhow!("`ffmpeg` is required for Tier 2 `record` mode. Install `ffmpeg`.")
                })?;
                let mut cmd = Command::new(ffmpeg);
                cmd.arg("-y").arg("-loglevel").arg("error");
                for u in &inspected.direct_urls {
                    cmd.arg("-i").arg(u);
                }
                // Stream-copy (`-c copy`) gives <2% CPU and ~40-80 MB RAM!
                cmd.arg("-c").arg("copy").arg(dest)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                cmd.spawn().context("Failed to launch ffmpeg recorder")?
            }
            "relay" => {
                let rtmp = destination.ok_or_else(|| {
                    anyhow!(
                        "`relay` mode requires an RTMP/RTMPS destination URL \
                         (e.g. rtmps://a.rtmps.youtube.com/live2/<stream-key>)"
                    )
                })?;
                let inspected = Self::inspect(url, quality).await?;
                if inspected.direct_urls.is_empty() {
                    return Err(anyhow!("No playable media URLs resolved for {}", url));
                }
                let ffmpeg = find_bin(&["ffmpeg", "ffmpeg.exe"]).ok_or_else(|| {
                    anyhow!("`ffmpeg` is required for Tier 2 `relay` mode. Install `ffmpeg`.")
                })?;
                let mut cmd = Command::new(ffmpeg);
                cmd.arg("-re").arg("-loglevel").arg("error");
                for u in &inspected.direct_urls {
                    cmd.arg("-i").arg(u);
                }
                // Stream-copy FLV to RTMP/RTMPS when codecs are compatible (ultra-low CPU)
                cmd.args(["-c", "copy", "-f", "flv", rtmp])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::piped())
                    .kill_on_drop(true);
                cmd.spawn().context("Failed to launch ffmpeg RTMP relay")?
            }
            other => {
                return Err(anyhow!(
                    "Unknown stream mode '{}'. Use: inspect, play, record, or relay.",
                    other
                ));
            }
        };

        // v0.6.0: Verify child survived startup instead of silently succeeding on bad URLs/destinations
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        if let Ok(Some(status)) = child.try_wait() {
            if !status.success() {
                let mut err_buf = String::new();
                if let Some(mut se) = child.stderr.take() {
                    use tokio::io::AsyncReadExt;
                    let _ = se.read_to_string(&mut err_buf).await;
                }
                let msg = err_buf.trim();
                return Err(anyhow!(
                    "Tier 2 stream '{}' exited immediately ({}): {}",
                    mode_l,
                    status,
                    if msg.is_empty() { "unknown ffmpeg/mpv error" } else { msg }
                ));
            }
        }

        let pid = child.id();
        let managed = ManagedStream {
            id: id.clone(),
            mode: mode_l.clone(),
            source_url: url.to_string(),
            destination: destination.map(|s| s.to_string()),
            quality: quality.to_string(),
            started_at: Instant::now(),
            child,
        };
        self.streams.lock().await.insert(id.clone(), managed);

        Ok(ActiveStreamInfo {
            id,
            mode: mode_l,
            source_url: url.to_string(),
            destination: destination.map(|s| s.to_string()),
            quality: quality.to_string(),
            pid,
            uptime_secs: 0,
            running: true,
        })
    }

    pub async fn status(&self) -> Vec<ActiveStreamInfo> {
        let mut guard = self.streams.lock().await;
        let mut list = Vec::new();
        for s in guard.values_mut() {
            let running = matches!(s.child.try_wait(), Ok(None));
            list.push(ActiveStreamInfo {
                id: s.id.clone(),
                mode: s.mode.clone(),
                source_url: s.source_url.clone(),
                destination: s.destination.clone(),
                quality: s.quality.clone(),
                pid: s.child.id(),
                uptime_secs: s.started_at.elapsed().as_secs(),
                running,
            });
        }
        list
    }

    pub async fn stop(&self, id: Option<&str>) -> Value {
        let mut guard = self.streams.lock().await;
        let mut stopped = Vec::new();
        if let Some(target_id) = id {
            if let Some(mut s) = guard.remove(target_id) {
                let _ = s.child.kill().await;
                let _ = s.child.wait().await;
                stopped.push(target_id.to_string());
            }
        } else {
            for (k, mut s) in guard.drain() {
                let _ = s.child.kill().await;
                let _ = s.child.wait().await;
                stopped.push(k);
            }
        }
        json!({ "stopped": stopped, "count": stopped.len() })
    }

    /// Wait until a managed stream process exits naturally (e.g. finite MP4 recording reaches EOF).
    pub async fn wait_exit(&self, id: &str) -> Option<std::process::ExitStatus> {
        loop {
            {
                let mut guard = self.streams.lock().await;
                match guard.get_mut(id) {
                    Some(s) => match s.child.try_wait() {
                        Ok(Some(st)) => {
                            guard.remove(id);
                            return Some(st);
                        }
                        Ok(None) => {}
                        Err(_) => {
                            guard.remove(id);
                            return None;
                        }
                    },
                    None => return None,
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
}

fn format_selector(quality: &str) -> String {
    match quality.to_lowercase().as_str() {
        "1080p" => "bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/best[height<=1080]".into(),
        "720p" => "bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/best[height<=720]".into(),
        "480p" => "bestvideo[height<=480][ext=mp4]+bestaudio[ext=m4a]/best[height<=480]".into(),
        "audio" => "bestaudio[ext=m4a]/bestaudio".into(),
        _ => "bestvideo[ext=mp4]+bestaudio[ext=m4a]/best".into(),
    }
}

fn find_bin(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var("PATH").ok()?;
    for name in names {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(name);
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}
