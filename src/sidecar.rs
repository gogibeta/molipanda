/// Headed-Chromium challenge solver, used only when the native Moli path cannot
/// produce a token or clear a Managed Challenge. This is deliberately a sidecar:
/// no new dependency, no engine changes, no memory cost until a challenge is
/// actually detected. It drives a real Chrome/Chromium over CDP and returns the
/// token, cookies and the real page text.
use anyhow::{anyhow, Context, Result};
use base64::Engine as _;
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

static SIDECAR_LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

use crate::cdp::CdpSession;

macro_rules! slog {
    ($($arg:tt)*) => {
        if std::env::var("MOLIPANDA_SIDECAR_DEBUG").map(|v| v != "0").unwrap_or(false) {
            std::eprintln!($($arg)*);
        }
    };
}

#[derive(Debug, Clone, Serialize)]
pub struct SidecarResult {
    pub token: Option<String>,
    pub clearance: Option<String>,
    pub title: String,
    pub url: String,
    pub text: String,
    pub html: String,
    pub cookies: Vec<Value>,
}

struct Sidecar {
    child: Child,
    profile: PathBuf,
    port: u16,
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        #[cfg(target_os = "linux")]
        {
            // xvfb-run wraps Chromium; killing the wrapper can leave Chrome
            // behind. Kill by the unique profile path instead.
            let marker = self.profile.to_string_lossy().to_string();
            let _ = std::process::Command::new("pkill")
                .arg("-f")
                .arg(&marker)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        // Keep the profile: a warm cookie jar (cf_clearance included) makes the
        // next challenge cheaper and much more reliable. Delete it only with
        // MOLIPANDA_SIDECAR_CLEAN=1.
        if std::env::var("MOLIPANDA_SIDECAR_CLEAN").map(|v| v != "0").unwrap_or(false) {
            let _ = std::fs::remove_dir_all(&self.profile);
        }
    }
}

fn find_chrome() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("MOLIPANDA_CHROME_BIN") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Some(pb);
        }
    }
    let names: &[&str] = if cfg!(target_os = "windows") {
        &["chrome.exe", "msedge.exe"]
    } else if cfg!(target_os = "macos") {
        &["Google Chrome", "Chromium"]
    } else {
        &["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "chrome", "microsoft-edge"]
    };
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in names {
                let c = dir.join(name);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
    }
    let fixed = if cfg!(target_os = "windows") {
        vec![
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ]
    } else {
        vec![
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
        ]
    };
    fixed.into_iter().map(PathBuf::from).find(|p| p.is_file())
}

fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(l.local_addr()?.port())
}

async fn wait_ready(port: u16, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()?;
    loop {
        if Instant::now() >= deadline {
            return Err(anyhow!("chromium sidecar did not expose CDP on port {}", port));
        }
        if let Ok(r) = client
            .get(format!("http://127.0.0.1:{}/json/version", port))
            .send()
            .await
        {
            if r.status().is_success() {
                return Ok(());
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

async fn first_tab(port: u16) -> Result<(String, String)> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()?;
    let tabs: Vec<Value> = client
        .get(format!("http://127.0.0.1:{}/json/list", port))
        .send()
        .await?
        .json()
        .await?;
    let tab = tabs
        .iter()
        .find(|t| t.get("type").and_then(|v| v.as_str()) == Some("page"))
        .or_else(|| tabs.first())
        .ok_or_else(|| anyhow!("chromium sidecar has no page tab"))?;
    let id = tab
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("0")
        .to_string();
    let ws = tab
        .get("webSocketDebuggerUrl")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("chromium sidecar tab has no websocket"))?
        .to_string();
    Ok((id, ws))
}

async fn spawn_sidecar() -> Result<Sidecar> {
    let chrome = find_chrome().ok_or_else(|| anyhow!("no Chrome/Chromium binary found"))?;
    let port = free_port()?;
    let profile = std::env::var("MOLIPANDA_SIDECAR_PROFILE")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| std::env::temp_dir())
                .join(".molipanda")
                .join("sidecar-profile")
        });
    std::fs::create_dir_all(&profile)?;

    let args: Vec<String> = vec![
        "--no-sandbox".into(),
        "--disable-dev-shm-usage".into(),
        "--disable-gpu".into(),
        format!("--remote-debugging-port={}", port),
        format!("--user-data-dir={}", profile.display()),
        "--window-size=1920,1080".into(),
        "--start-maximized".into(),
        "about:blank".into(),
    ];

    // Linux servers normally have no X server. A headed Chrome is required:
    // headless Chrome is challenged by Cloudflare on the same IP.
    let use_xvfb = cfg!(target_os = "linux") && std::env::var("DISPLAY").map(|v| v.is_empty()).unwrap_or(true);
    let mut cmd = if use_xvfb {
        let mut c = Command::new("xvfb-run");
        c.arg("-a").arg("-s").arg("-screen 0 1920x1080x24").arg(&chrome);
        c
    } else {
        Command::new(&chrome)
    };
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn chromium sidecar at {}", chrome.display()))?;
    wait_ready(port, Duration::from_secs(12)).await?;
    // Let the renderer, GPU process and network stack settle before the first
    // navigation; a cold Chrome that is navigated immediately gets a harder
    // Cloudflare challenge and can stall in "Performing security verification".
    tokio::time::sleep(Duration::from_millis(1800)).await;
    Ok(Sidecar { child, profile, port })
}

const SIDE_JS: &str = r#"(() => {
  const usable = (v) => { const s = String(v == null ? '' : v).trim(); return /^\.[A-Z][A-Z_]*:?$/.test(s) ? '' : s; };
  const cf = document.querySelector('input[name="cf-turnstile-response"], textarea[name="cf-turnstile-response"]');
  let token = usable(cf && cf.value);
  if (!token && window.turnstile && typeof window.turnstile.getResponse === 'function') {
    try { token = usable(window.turnstile.getResponse()); } catch (_) {}
  }
  const other = document.querySelector('input[name="h-captcha-response"], textarea[name="h-captcha-response"], input[name="g-recaptcha-response"], textarea[name="g-recaptcha-response"], input[name="frc-captcha-response"], input[name="frc-captcha-solution"], input[name="altcha"]');
  if (!token) token = usable(other && other.value);
  const widget = document.querySelector('.cf-turnstile, [data-sitekey], .frc-captcha, altcha-widget');
  const r = widget ? widget.getBoundingClientRect() : null;
  const title = document.title || '';
  const body = (document.body ? document.body.innerText : '') || '';
  return {
    token: token || '',
    title,
    url: location.href,
    body: body.slice(0, 120000),
    html: (document.documentElement ? document.documentElement.outerHTML : '').slice(0, 200000),
    widget: Boolean(widget),
    rect: r ? { x: r.left, y: r.top, w: r.width, h: r.height } : null,
    challengeTitle: /^(just a moment|please wait|checking your browser|attention required|verify you are human|one more step|security check)/i.test(title),
    challengeBody: /performing security verification|this website uses a security service|verify you are human|checking your browser/i.test(body),
  };
})()"#;

fn find_checkbox(node: &Value) -> Option<i64> {
    fn walk(node: &Value, parent_label: Option<i64>, out: &mut Option<i64>) {
        if out.is_some() {
            return;
        }
        if node.get("nodeName").and_then(|v| v.as_str()) == Some("INPUT") {
            let attrs = node
                .get("attributes")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let mut checkbox = false;
            for pair in attrs.chunks(2) {
                if pair.len() == 2 && pair[0].as_str() == Some("type") && pair[1].as_str() == Some("checkbox") {
                    checkbox = true;
                }
            }
            if checkbox {
                let bid = node.get("backendNodeId").and_then(|v| v.as_i64()).unwrap_or(0);
                if bid > 0 {
                    *out = Some(parent_label.unwrap_or(bid));
                    return;
                }
            }
        }
        let label = if node.get("nodeName").and_then(|v| v.as_str()) == Some("LABEL") {
            node.get("backendNodeId").and_then(|v| v.as_i64())
        } else {
            parent_label
        };
        if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
            for child in children {
                walk(child, label, out);
                if out.is_some() { return; }
            }
        }
        if let Some(shadows) = node.get("shadowRoots").and_then(|v| v.as_array()) {
            for child in shadows {
                walk(child, label, out);
                if out.is_some() { return; }
            }
        }
    }
    let mut out = None;
    walk(node, None, &mut out);
    out
}

async fn click_shadow_at(sess: &CdpSession, x: f64, y: f64) -> bool {
    let Ok(loc) = sess
        .send(
            "DOM.getNodeForLocation",
            json!({ "x": x.round() as i64, "y": y.round() as i64, "includeUserAgentShadowDOM": true }),
        )
        .await
    else {
        return false;
    };
    let Some(bid) = loc.get("backendNodeId").and_then(|v| v.as_i64()) else {
        return false;
    };
    let Ok(desc) = sess
        .send("DOM.describeNode", json!({ "backendNodeId": bid, "depth": -1, "pierce": true }))
        .await
    else {
        return false;
    };
    let node = desc.get("node").cloned().unwrap_or(Value::Null);
    let Some(checkbox) = find_checkbox(&node) else {
        return false;
    };
    let Ok(resolved) = sess.send("DOM.resolveNode", json!({ "backendNodeId": checkbox })).await else {
        return false;
    };
    let Some(obj) = resolved.get("object").and_then(|v| v.get("objectId")).and_then(|v| v.as_str()) else {
        return false;
    };
    let _ = sess
        .send(
            "Runtime.callFunctionOn",
            json!({
                "objectId": obj,
                "functionDeclaration": "function(){ try { this.click(); } catch (e) {} return true; }",
                "returnByValue": true,
            }),
        )
        .await;
    true
}
fn find_cf_iframes(node: &Value, out: &mut Vec<i64>) {
    if let Some(name) = node.get("nodeName").and_then(|v| v.as_str()) {
        if name.eq_ignore_ascii_case("IFRAME") {
            let attrs = node.get("attributes").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let mut src = String::new();
            for pair in attrs.chunks(2) {
                if pair.len() == 2 && pair[0].as_str() == Some("src") {
                    src = pair[1].as_str().unwrap_or("").to_string();
                }
            }
            if src.contains("challenges.cloudflare.com") || src.contains("/cdn-cgi/challenge") {
                if let Some(bid) = node.get("backendNodeId").and_then(|v| v.as_i64()) {
                    out.push(bid);
                }
            }
        }
    }
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        for child in children { find_cf_iframes(child, out); }
    }
    if let Some(shadows) = node.get("shadowRoots").and_then(|v| v.as_array()) {
        for child in shadows { find_cf_iframes(child, out); }
    }
}
async fn click_sidecar(sess: &CdpSession, v: &Value) -> Result<()> {
    slog!("[sidecar] click_sidecar rect={:?}", v.get("rect"));
    // Trusted click on the visible widget host: left edge + vertical centre is
    // the checkbox, not the label text.
    if let Some(r) = v.get("rect") {
        let has_box = r.get("x").and_then(|x| x.as_f64()).is_some()
            && r.get("y").and_then(|y| y.as_f64()).is_some();
        let x = r.get("x").and_then(|x| x.as_f64()).unwrap_or(0.0) + 30.0;
        let y = r.get("y").and_then(|y| y.as_f64()).unwrap_or(0.0)
            + r.get("h").and_then(|h| h.as_f64()).unwrap_or(0.0) / 2.0;
        if has_box && x.is_finite() && y.is_finite() && x >= 0.0 && y >= 0.0 {
            let _ = sess
                .send("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x.round(), "y": y.round() }))
                .await;
            tokio::time::sleep(Duration::from_millis(90)).await;
            let _ = sess
                .send(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mousePressed", "x": x.round(), "y": y.round(), "button": "left", "buttons": 1, "clickCount": 1 }),
                )
                .await;
            tokio::time::sleep(Duration::from_millis(70)).await;
            let _ = sess
                .send(
                    "Input.dispatchMouseEvent",
                    json!({ "type": "mouseReleased", "x": x.round(), "y": y.round(), "button": "left", "buttons": 0, "clickCount": 1 }),
                )
                .await;
            return Ok(());
        }
    }
    // Managed challenge: the iframe lives in a closed shadow root, so
    // Page.getFrameTree may not list it. DOM.getDocument(pierce:true) does.
    if let Ok(doc) = sess.send("DOM.getDocument", json!({ "depth": -1, "pierce": true })).await {
        let mut bids = Vec::new();
        if let Some(root) = doc.get("root") {
            find_cf_iframes(root, &mut bids);
        }
        slog!("[sidecar] DOM iframes: {}", bids.len());
        for bid in bids {
            if let Ok(quads) = sess.send("DOM.getContentQuads", json!({ "backendNodeId": bid })).await {
                if let Some(q) = quads.get("quads").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_array()) {
                    if q.len() >= 8 {
                        let xs: Vec<f64> = (0..4).filter_map(|i| q[i * 2].as_f64()).collect();
                        let ys: Vec<f64> = (0..4).filter_map(|i| q[i * 2 + 1].as_f64()).collect();
                        if !xs.is_empty() && !ys.is_empty() {
                            let left = xs.iter().cloned().fold(f64::INFINITY, f64::min);
                            let top = ys.iter().cloned().fold(f64::INFINITY, f64::min);
                            let bottom = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                            let x = left + 10.0;
                            let y = (top + bottom) / 2.0;
                            slog!("[sidecar] managed click at {},{}", x, y);
                            let _ = sess.send("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x.round(), "y": y.round(), "button": "none", "buttons": 0 })).await;
                            tokio::time::sleep(Duration::from_millis(80)).await;
                            let _ = sess.send("Input.dispatchMouseEvent", json!({ "type": "mousePressed", "x": x.round(), "y": y.round(), "button": "left", "buttons": 1, "clickCount": 1 })).await;
                            tokio::time::sleep(Duration::from_millis(60)).await;
                            let _ = sess.send("Input.dispatchMouseEvent", json!({ "type": "mouseReleased", "x": x.round(), "y": y.round(), "button": "left", "buttons": 0, "clickCount": 1 })).await;
                            return Ok(());
                        }
                    }
                }
            }
        }
    }
    // Managed challenge: click the Turnstile iframe through the DOM.
    let tree = sess.send("Page.getFrameTree", json!({})).await?;
    fn frame_ids(n: &Value, out: &mut Vec<String>) {
        if let Some(f) = n.get("frame") {
            if let Some(id) = f.get("id").and_then(|v| v.as_str()) {
                let u = f.get("url").and_then(|v| v.as_str()).unwrap_or("");
                if u.contains("challenges.cloudflare.com") || u.contains("/cdn-cgi/challenge") {
                    out.push(id.to_string());
                }
            }
        }
        if let Some(ch) = n.get("childFrames").and_then(|v| v.as_array()) {
            for c in ch {
                frame_ids(c, out);
            }
        }
    }
    let mut ids = Vec::new();
    if let Some(root) = tree.get("frameTree") {
        frame_ids(root, &mut ids);
    }
    for id in ids {
        let owner = sess.send("DOM.getFrameOwner", json!({ "frameId": id })).await;
        let Ok(owner) = owner else { continue };
        let Some(bid) = owner.get("backendNodeId").and_then(|v| v.as_i64()) else {
            continue;
        };
        let quads = sess.send("DOM.getContentQuads", json!({ "backendNodeId": bid })).await;
        let Ok(quads) = quads else { continue };
        let Some(q) = quads.get("quads").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_array()) else {
            continue;
        };
        if q.len() < 8 {
            continue;
        }
        let xs: Vec<f64> = (0..4).filter_map(|i| q[i * 2].as_f64()).collect();
        let ys: Vec<f64> = (0..4).filter_map(|i| q[i * 2 + 1].as_f64()).collect();
        if xs.is_empty() || ys.is_empty() {
            continue;
        }
        // Managed Challenge: the checkbox sits near the left edge (~10 px in),
        // unlike the embedded 300x65 widget where 30 px is the checkbox.
        let x = xs.iter().cloned().fold(f64::INFINITY, f64::min) + 30.0;
        let y = (ys.iter().cloned().fold(f64::INFINITY, f64::min)
            + ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max))
            / 2.0;
        // Closed-shadow checkbox first (managed challenges), then coordinates.
        if click_shadow_at(sess, x, y).await {
            return Ok(());
        }
        let _ = sess
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": x.round(), "y": y.round(), "button": "none", "buttons": 0 }),
            )
            .await;
        tokio::time::sleep(Duration::from_millis(90)).await;
        let _ = sess
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mousePressed", "x": x.round(), "y": y.round(), "button": "left", "buttons": 1, "clickCount": 1 }),
            )
            .await;
        tokio::time::sleep(Duration::from_millis(70)).await;
        let _ = sess
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseReleased", "x": x.round(), "y": y.round(), "button": "left", "buttons": 0, "clickCount": 1 }),
            )
            .await;
    }
    Ok(())
}

pub async fn solve(url: &str, timeout: Duration) -> Result<SidecarResult> {
    // One Chrome profile, one solve at a time. Concurrent MCP sessions share the
    // cookie jar and would otherwise fight over Chrome's profile lock.
    let _guard = SIDECAR_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let side = spawn_sidecar().await?;
    let (target_id, ws_url) = first_tab(side.port).await?;
    let sess = CdpSession::connect(&ws_url, target_id).await?;
    let _ = sess.send("DOM.enable", json!({})).await;
    let _ = sess.send("Page.bringToFront", json!({})).await;
    let _ = sess.send("Emulation.setFocusEmulationEnabled", json!({ "enabled": true })).await;
    let _ = sess.send("Page.navigate", json!({ "url": url })).await;
    tokio::time::sleep(Duration::from_millis(2200)).await;

    let started = Instant::now();
    let deadline = started + timeout.max(Duration::from_secs(8));
    let mut last_click = Instant::now() - Duration::from_secs(5);
    let mut last_v = Value::Null;
    let mut warned = false;
    let mut reloaded = 0u32;

    loop {
        let v = match sess
            .send("Runtime.evaluate", json!({ "expression": SIDE_JS, "returnByValue": true, "awaitPromise": true }))
            .await
        {
            Ok(r) => r.get("result").and_then(|x| x.get("value")).cloned().unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        if !v.is_null() {
            last_v = v.clone();
            let token = v.get("token").and_then(|x| x.as_str()).unwrap_or("").trim();
            if !token.is_empty() {
                break;
            }
            let challenge_title = v.get("challengeTitle").and_then(|x| x.as_bool()).unwrap_or(false);
            let challenge_body = v.get("challengeBody").and_then(|x| x.as_bool()).unwrap_or(false);
            let widget = v.get("widget").and_then(|x| x.as_bool()).unwrap_or(false);
            let body = v.get("body").and_then(|x| x.as_str()).unwrap_or("");
            // Managed challenge passed: real page, no widget token to wait for.
            if !challenge_title && !challenge_body && !widget && body.len() > 200 {
                break;
            }
            if (widget || challenge_title || challenge_body) && last_click.elapsed() > Duration::from_secs(3) {
                slog!("[sidecar] click widget rect={:?} title={:?}", v.get("rect"), v.get("title"));
                if std::env::var("MOLIPANDA_SIDECAR_DEBUG").map(|x| x != "0").unwrap_or(false) {
                    if let Ok(shot) = sess.send("Page.captureScreenshot", json!({ "format": "png" })).await {
                        if let Some(d) = shot.get("data").and_then(|x| x.as_str()) {
                            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(d) {
                                let _ = std::fs::write(
                                    std::env::temp_dir().join("molipanda-sidecar-shot.png"),
                                    bytes,
                                );
                            }
                        }
                    }
                }
                let _ = click_sidecar(&sess, &v).await;
                last_click = Instant::now();
            }
            // A managed challenge sometimes sets cf_clearance but does not
            // auto-navigate. One cache-busting reload is what the headed browser
            // does by hand.
            if reloaded < 2 && (challenge_title || challenge_body) && started.elapsed() > Duration::from_secs(8 + reloaded as u64 * 5) {
                reloaded += 1;
                let _ = sess.send("Page.reload", json!({ "ignoreCache": true })).await;
                tokio::time::sleep(Duration::from_millis(900)).await;
            }
            // A fresh top-level navigation (not just a reload) is what turns a
            // cleared cf_clearance cookie into the real page. Do it once, late.
            if reloaded == 2 && (challenge_title || challenge_body) && started.elapsed() > Duration::from_secs(18) {
                reloaded = 3;
                let _ = sess.send("Page.navigate", json!({ "url": url })).await;
                tokio::time::sleep(Duration::from_millis(1800)).await;
            }
        }
        if Instant::now() >= deadline {
            warned = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(450)).await;
    }

    // Read the final page once more, and any clearance cookie.
    let v = match sess
        .send("Runtime.evaluate", json!({ "expression": SIDE_JS, "returnByValue": true, "awaitPromise": true }))
        .await
    {
        Ok(r) => r.get("result").and_then(|x| x.get("value")).cloned().unwrap_or(last_v),
        Err(_) => last_v,
    };
    let cookies = sess
        .send("Network.getAllCookies", json!({}))
        .await
        .ok()
        .and_then(|r| r.get("cookies").and_then(|v| v.as_array()).cloned())
        .unwrap_or_default();
    let clearance = cookies
        .iter()
        .find(|c| {
            c.get("name").and_then(|v| v.as_str()) == Some("cf_clearance")
                && !c.get("value").and_then(|v| v.as_str()).unwrap_or("").is_empty()
        })
        .and_then(|c| c.get("value").and_then(|v| v.as_str()).map(|s| s.to_string()));

    slog!("[sidecar] final token={:?} clearance={} title={:?}", v.get("token"), clearance.is_some(), v.get("title"));
    let result = SidecarResult {
        token: {
            let t = v.get("token").and_then(|x| x.as_str()).unwrap_or("").trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        },
        clearance,
        title: v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        url: v.get("url").and_then(|x| x.as_str()).unwrap_or(url).to_string(),
        text: v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        html: v.get("html").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        cookies,
    };
    let _ = sess.send("Browser.close", json!({})).await;
    drop(side);
    if result.token.is_none() && result.clearance.is_none() && result.text.len() < 50 && warned {
        return Err(anyhow!("sidecar challenge did not clear"));
    }
    Ok(result)
}

/// Write a token into the right response field so the page's own form logic can
/// consume it. Tokens are bound to the site key, not to the browser TLS.
pub async fn inject_token(sess: &CdpSession, token: &str, kind: &str) -> Result<()> {
    let token_json = serde_json::to_string(token)?;
    let kind_json = serde_json::to_string(kind)?;
    let js = format!(
        r#"(() => {{
          const token = {token};
          const kind = {kind};
          const names = kind === 'hcaptcha' ? ['h-captcha-response']
            : kind === 'recaptcha' ? ['g-recaptcha-response']
            : kind === 'friendly-captcha' ? ['frc-captcha-response','frc-captcha-solution']
            : kind === 'altcha' ? ['altcha']
            : ['cf-turnstile-response'];
          const set = (el) => {{
            if (!el) return false;
            try {{
              const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
              const d = Object.getOwnPropertyDescriptor(proto, 'value');
              if (d && d.set) d.set.call(el, token); else el.value = token;
              el.dispatchEvent(new Event('input', {{ bubbles: true }}));
              el.dispatchEvent(new Event('change', {{ bubbles: true }}));
              return true;
            }} catch (_) {{ return false; }}
          }};
          let done = false;
          for (const n of names) {{
            for (const el of document.querySelectorAll('input[name="'+n+'"], textarea[name="'+n+'"]')) done = set(el) || done;
          }}
          if (!done && kind === 'turnstile') {{
            for (const el of document.querySelectorAll('#cf-chl-widget-response, [id^=cf-chl-widget][id$=response]')) done = set(el) || done;
          }}
          return done;
        }})()"#,
        token = token_json,
        kind = kind_json
    );
    let _ = sess
        .send("Runtime.evaluate", json!({ "expression": js, "returnByValue": true }))
        .await?;
    Ok(())
}