/// Native challenge solver for MoliPanda (Cloudflare Turnstile / Managed
/// Challenge, plus the widget families that can be answered by clicking).
///
/// Design goals: no third-party service, no new runtime dependency, and no work
/// at all on pages that are not challenged. A challenge that has already been
/// issued needs two things an anti-detect engine cannot provide by itself:
///   * a click on the widget, which usually lives in a closed shadow root, and
///   * collection of the token / cf_clearance that follows.
/// Both are done here over CDP. The DOM path is the reliable one: find the
/// widget iframe, pierce its closed shadow root with `DOM.describeNode`, and
/// call click() on the checkbox node. Coordinate clicks are the fallback.
use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

use crate::cdp::BrowserController;

macro_rules! sdbg {
    ($($arg:tt)*) => {
        if std::env::var("MOLIPANDA_SOLVER_DEBUG").map(|v| v != "0").unwrap_or(false) {
            std::eprintln!($($arg)*);
        }
    };
}

#[derive(Debug, Clone)]
pub struct SolveOptions {
    pub timeout: Duration,
    pub max_clicks: u32,
    pub click_gap: Duration,
    pub warmup: Duration,
    pub render_grace: Duration,
}

impl Default for SolveOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(45),
            max_clicks: 8,
            click_gap: Duration::from_secs(3),
            warmup: Duration::from_millis(900),
            render_grace: Duration::from_secs(10),
        }
    }
}

impl SolveOptions {
    pub fn from_env() -> Self {
        let mut o = Self::default();
        if let Ok(v) = std::env::var("MOLIPANDA_SOLVER_TIMEOUT_SECS") {
            if let Ok(n) = v.parse::<u64>() {
                o.timeout = Duration::from_secs(n.max(5));
            }
        }
        if let Ok(v) = std::env::var("MOLIPANDA_SOLVER_CLICKS") {
            if let Ok(n) = v.parse::<u32>() {
                o.max_clicks = n.max(1);
            }
        }
        o
    }
}

pub fn auto_solve_enabled() -> bool {
    std::env::var("MOLIPANDA_AUTO_SOLVE")
        .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
        .unwrap_or(true)
}

#[derive(Debug, Clone, Serialize)]
pub struct SolveResult {
    pub solved: bool,
    pub result: String, // token | test_token | clearance | blocked | none
    pub captcha: String,
    pub token: Option<String>,
    pub clearance: Option<String>,
    pub challenge: bool,
    pub kind: String,
    pub clicks: u32,
    pub duration_ms: u128,
    pub url: String,
    pub title: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Probe {
    pub detected: bool,
    pub kind: String,
    pub token: Option<String>,
    pub clearance: Option<String>,
    pub sitekey: Option<String>,
    pub challenge: bool,
    pub rendered: bool,
    pub title: String,
    pub url: String,
    pub body: String,
    pub frames: Vec<FrameRef>,
}

#[derive(Debug, Clone)]
pub struct FrameRef {
    pub id: String,
    pub url: String,
}

const PROBE_JS: &str = r#"(() => {
  const title = (document.title || '').trim();
  const url = location.href || '';
  const body = (document.body ? (document.body.innerText || document.body.textContent || '') : '').slice(0, 4000);
  // v0.7.0: Zero-allocation DOM selector checks instead of serializing full documentElement.innerHTML on every goto()
  const hasScriptOrFrame = (pat) => Boolean(document.querySelector(pat));
  const lowTitle = title.toLowerCase();
  const lowBody = body.toLowerCase();

  const usable = (v) => {
    const s = String(v == null ? '' : v).trim();
    if (!s) return '';
    if (/^\.[A-Z][A-Z_]*:?$/.test(s)) return ''; // FriendlyCaptcha state marker
    if (/^(undefined|null|false|0)$/i.test(s)) return '';
    return s;
  };

  const cfField = document.querySelector('input[name="cf-turnstile-response"], textarea[name="cf-turnstile-response"]');
  let token = usable(cfField && cfField.value);
  if (!token && window.turnstile && typeof window.turnstile.getResponse === 'function') {
    try { token = usable(window.turnstile.getResponse()); } catch (_) {}
  }
  const altchaField = document.querySelector('input[name="altcha"]');
  const altcha = usable(altchaField && altchaField.value);
  const frcField = document.querySelector('input[name="frc-captcha-response"], input[name="frc-captcha-solution"]');
  const friendly = usable(frcField && frcField.value);
  const hField = document.querySelector('input[name="h-captcha-response"], textarea[name="h-captcha-response"]');
  let hToken = usable(hField && hField.value);
  if (!hToken && window.hcaptcha && typeof window.hcaptcha.getResponse === 'function') {
    try { hToken = usable(window.hcaptcha.getResponse()); } catch (_) {}
  }
  const gField = document.querySelector('input[name="g-recaptcha-response"], textarea[name="g-recaptcha-response"]');
  let gToken = usable(gField && gField.value);
  if (!gToken && window.grecaptcha && typeof window.grecaptcha.getResponse === 'function') {
    try { gToken = usable(window.grecaptcha.getResponse()); } catch (_) {}
  }
  if (!token && altcha) token = altcha;
  if (!token && friendly) token = friendly;
  if (!token && hToken) token = hToken;
  if (!token && gToken) token = gToken;

  const sitekeyEl = document.querySelector('[data-sitekey]');
  const sitekey = sitekeyEl ? (sitekeyEl.getAttribute('data-sitekey') || '') : '';

  // A DOM widget, not merely a passive Cloudflare telemetry script.
  const widgetEl = document.querySelector('.cf-turnstile, .cf-turnstile-wrapper, input[name="cf-turnstile-response"], iframe[src*="challenges.cloudflare.com"]');
  const hasWidget = Boolean(widgetEl);
  const managedTitle = /^(just a moment|please wait|checking your browser|attention required|verify you are human|one more step|security check)/i.test(title);
  const managedBody = /performing security verification|checking your browser|verify you are human|this website uses a security service to protect against|enable javascript and cookies to continue/i.test(lowBody);
  const hasOpt = typeof window._cf_chl_opt === 'object' && window._cf_chl_opt !== null;
  const challengeMarker = Boolean(document.querySelector('#challenge-form, #challenge-stage, #cf-stage, #challenge-running, .cf-challenge-running, .cf-turnstile-wrapper, .turnstile-wrapper, script[src*="cdn-cgi/challenge-platform"]'));
  // _cf_chl_opt alone is passive telemetry on many normal pages. It only means
  // an interstitial when the page is still a challenge shell.
  const leanShell = hasOpt && body.trim().length < 1500;
  const managed = managedTitle || managedBody || challengeMarker || leanShell;
  const cfScript = hasOpt || challengeMarker || hasScriptOrFrame('script[src*="challenges.cloudflare.com"], iframe[src*="challenges.cloudflare.com"]');

  let kind = '';
  let vendor = '';
  if (hasScriptOrFrame('.h-captcha, iframe[src*="hcaptcha.com"], script[src*="hcaptcha.com"]')) {
    vendor = 'hcaptcha'; kind = 'hcaptcha';
  } else if (hasScriptOrFrame('.g-recaptcha, iframe[src*="recaptcha"], script[src*="recaptcha"]')) {
    vendor = 'google'; kind = 'recaptcha';
  } else if (url.includes('/sorry/') || lowBody.includes('unusual traffic from your computer network')) {
    vendor = 'google'; kind = 'google_sorry';
  } else if (hasScriptOrFrame('altcha-widget, input[name="altcha"], script[src*="altcha"]')) {
    vendor = 'altcha'; kind = 'altcha';
  } else if (hasScriptOrFrame('.frc-captcha, input[name="frc-captcha-response"], input[name="frc-captcha-solution"], script[src*="friendlycaptcha"]')) {
    vendor = 'friendlycaptcha'; kind = 'friendly-captcha';
  } else if (hasScriptOrFrame('cap-widget')) {
    vendor = 'cap'; kind = 'cap';
  } else if (cfScript || hasWidget || managed) {
    vendor = 'cloudflare';
    kind = managed ? 'cf-managed' : 'turnstile';
  } else if (hasScriptOrFrame('iframe[src*="captcha-delivery.com"], script[src*="captcha-delivery.com"], script[src*="datadome"]')) {
    vendor = 'datadome'; kind = 'datadome';
  } else if (hasScriptOrFrame('#px-captcha, script[src*="perimeterx"], script[src*="px-cdn"]')) {
    vendor = 'perimeterx'; kind = 'perimeterx';
  }

  return {
    title, url, body: body.replace(/\s+/g, ' ').trim().slice(0, 500),
    token: token || '', sitekey: sitekey || '', kind, vendor,
    detected: Boolean(vendor),
    challenge: Boolean(managed || (hasWidget && !token)),
    rendered: Boolean(hasWidget || managed),
    turnstile_widget: hasWidget,
    managed,
  };
})()"#;

async fn cookies_for(browser: &BrowserController) -> Vec<crate::cdp::CookieEntry> {
    browser.get_cookies().await.unwrap_or_default()
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_default()
}

fn cookie_matches(cookie_domain: &str, host: &str) -> bool {
    if host.is_empty() || cookie_domain.is_empty() {
        return false;
    }
    let d = cookie_domain.trim_start_matches('.').to_lowercase();
    let h = host.to_lowercase();
    h == d || h.ends_with(&format!(".{}", d))
}

pub async fn probe(browser: &BrowserController) -> Probe {
    let mut p = Probe::default();
    if let Ok(v) = browser.eval(PROBE_JS).await {
        p.title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
        p.url = v.get("url").and_then(|x| x.as_str()).unwrap_or("").to_string();
        p.body = v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string();
        p.kind = v.get("kind").and_then(|x| x.as_str()).unwrap_or("").to_string();
        p.detected = v.get("detected").and_then(|x| x.as_bool()).unwrap_or(false);
        p.challenge = v.get("challenge").and_then(|x| x.as_bool()).unwrap_or(false);
        p.rendered = v.get("rendered").and_then(|x| x.as_bool()).unwrap_or(false);
        let token = v.get("token").and_then(|x| x.as_str()).unwrap_or("").trim();
        if !token.is_empty() {
            p.token = Some(token.to_string());
        }
        let sitekey = v.get("sitekey").and_then(|x| x.as_str()).unwrap_or("").trim();
        if !sitekey.is_empty() {
            p.sitekey = Some(sitekey.to_string());
        }
    }

    p.frames = list_frames(browser).await;
    if p.frames.iter().any(|f| is_cloudflare_frame(&f.url)) {
        p.detected = true;
        p.rendered = true;
        if p.kind.is_empty() {
            p.kind = if p.challenge { "cf-managed".to_string() } else { "turnstile".to_string() };
        }
    }

    let host = host_of(&p.url);
    let cookies = cookies_for(browser).await;
    if let Some(c) = cookies
        .iter()
        .find(|c| c.name == "cf_clearance" && !c.value.is_empty() && cookie_matches(&c.domain, &host))
    {
        p.clearance = Some(c.value.clone());
    }
    p
}

fn is_cloudflare_frame(url: &str) -> bool {
    let u = url.to_lowercase();
    u.contains("challenges.cloudflare.com")
        || u.contains("challenge-platform")
        || u.contains("/cdn-cgi/challenge")
        || u.contains("turnstile.cloudflare.com")
}

fn is_captcha_frame(url: &str) -> bool {
    let u = url.to_lowercase();
    is_cloudflare_frame(&u)
        || u.contains("hcaptcha.com")
        || u.contains("recaptcha")
        || u.contains("google.com/sorry")
}

pub async fn list_frames(browser: &BrowserController) -> Vec<FrameRef> {
    let Ok(session) = browser.active_session().await else {
        return Vec::new();
    };
    let Ok(tree) = session.send("Page.getFrameTree", json!({})).await else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(root) = tree.get("frameTree") {
        collect_frames(root, &mut out);
    }
    out
}

fn collect_frames(node: &Value, out: &mut Vec<FrameRef>) {
    if let Some(frame) = node.get("frame") {
        if let (Some(id), Some(url)) = (
            frame.get("id").and_then(|v| v.as_str()),
            frame.get("url").and_then(|v| v.as_str()),
        ) {
            out.push(FrameRef {
                id: id.to_string(),
                url: url.to_string(),
            });
        }
    }
    if let Some(children) = node.get("childFrames").and_then(|v| v.as_array()) {
        for child in children {
            collect_frames(child, out);
        }
    }
}

async fn frame_rect(browser: &BrowserController, frame_id: &str) -> Option<(f64, f64, f64, f64)> {
    let session = browser.active_session().await.ok()?;
    let owner = match session
        .send("DOM.getFrameOwner", json!({ "frameId": frame_id }))
        .await
    {
        Ok(v) => v,
        Err(e) => {
            sdbg!("[solver] getFrameOwner error: {}", e);
            return None;
        }
    };
    let backend = match owner.get("backendNodeId").and_then(|v| v.as_i64()) {
        Some(v) => v,
        None => {
            sdbg!("[solver] getFrameOwner no backend: {}", owner);
            return None;
        }
    };
    let quads = match session
        .send("DOM.getContentQuads", json!({ "backendNodeId": backend }))
        .await
    {
        Ok(v) => v,
        Err(e) => {
            sdbg!("[solver] getContentQuads error: {}", e);
            return None;
        }
    };
    let q = match quads.get("quads").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_array()) {
        Some(v) => v,
        None => {
            sdbg!("[solver] no quads: {}", quads);
            return None;
        }
    };
    if q.len() < 8 {
        return None;
    }
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for i in 0..4 {
        xs.push(q[i * 2].as_f64()?);
        ys.push(q[i * 2 + 1].as_f64()?);
    }
    let left = xs.iter().cloned().fold(f64::INFINITY, f64::min);
    let right = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let top = ys.iter().cloned().fold(f64::INFINITY, f64::min);
    let bottom = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    if !left.is_finite() || !top.is_finite() || right <= left || bottom <= top {
        return None;
    }
    Some((left, top, right - left, bottom - top))
}

fn find_checkbox_node(node: &Value) -> Option<i64> {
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
            let mut is_checkbox = false;
            for pair in attrs.chunks(2) {
                if pair.len() == 2
                    && pair[0].as_str() == Some("type")
                    && pair[1].as_str() == Some("checkbox")
                {
                    is_checkbox = true;
                }
            }
            if is_checkbox {
                let bid = node.get("backendNodeId").and_then(|v| v.as_i64()).unwrap_or(0);
                if bid > 0 {
                    *out = Some(parent_label.unwrap_or(bid));
                    return;
                }
            }
        }
        let this_label = if node.get("nodeName").and_then(|v| v.as_str()) == Some("LABEL") {
            node.get("backendNodeId").and_then(|v| v.as_i64())
        } else {
            parent_label
        };
        if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
            for child in children {
                walk(child, this_label, out);
                if out.is_some() {
                    return;
                }
            }
        }
        if let Some(shadows) = node.get("shadowRoots").and_then(|v| v.as_array()) {
            for child in shadows {
                walk(child, this_label, out);
                if out.is_some() {
                    return;
                }
            }
        }
    }
    let mut out = None;
    walk(node, None, &mut out);
    out
}

async fn click_backend_node(browser: &BrowserController, backend_node_id: i64) -> Result<()> {
    let session = browser.active_session().await?;
    let resolved = session
        .send("DOM.resolveNode", json!({ "backendNodeId": backend_node_id }))
        .await?;
    let object_id = resolved
        .get("object")
        .and_then(|v| v.get("objectId"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("DOM.resolveNode returned no objectId"))?;
    session
        .send(
            "Runtime.callFunctionOn",
            json!({
                "objectId": object_id,
                "functionDeclaration": "function(){ try { this.click(); } catch (e) {} return true; }",
                "returnByValue": true,
            }),
        )
        .await?;
    Ok(())
}

async fn click_shadow_checkbox_at(browser: &BrowserController, x: f64, y: f64) -> bool {
    let Ok(session) = browser.active_session().await else {
        return false;
    };
    let loc = match session
        .send(
            "DOM.getNodeForLocation",
            json!({ "x": x.round() as i64, "y": y.round() as i64, "includeUserAgentShadowDOM": true }),
        )
        .await
    {
        Ok(v) => v,
        Err(e) => {
            sdbg!("[solver] getNodeForLocation error at {:.0},{:.0}: {}", x, y, e);
            return false;
        }
    };
    let Some(bid) = loc.get("backendNodeId").and_then(|v| v.as_i64()) else {
        sdbg!("[solver] getNodeForLocation no backend at {:.0},{:.0}", x, y);
        return false;
    };
    sdbg!("[solver] node at {:.0},{:.0} bid={}", x, y, bid);
    let Ok(described) = session
        .send(
            "DOM.describeNode",
            json!({ "backendNodeId": bid, "depth": -1, "pierce": true }),
        )
        .await
    else {
        return false;
    };
    let node = described.get("node").cloned().unwrap_or(Value::Null);
    if let Some(checkbox_bid) = find_checkbox_node(&node) {
        sdbg!("[solver] checkbox bid={} -> clicking", checkbox_bid);
        let r = click_backend_node(browser, checkbox_bid).await;
        sdbg!("[solver] click result {:?}", r);
        return r.is_ok();
    }
    sdbg!("[solver] no checkbox in pierced node (name={:?})", node.get("nodeName"));
    false
}

async fn click_frame_widget(browser: &BrowserController, frame: &FrameRef) -> bool {
    let Some((left, top, w, h)) = frame_rect(browser, &frame.id).await else {
        sdbg!("[solver] no rect for frame {}", frame.url);
        return false;
    };
    sdbg!("[solver] frame rect {:.0},{:.0} {:.0}x{:.0} {}", left, top, w, h, frame.url);
    // DOM-piercing first. It is the only path that reliably reaches a checkbox
    // inside a closed shadow root, and it does not risk toggling the checkbox a
    // second time (a coordinate click followed by a DOM click can cancel out).
    for (px, py) in [
        (left + w / 2.0, top + h / 2.0),
        (left + w * 0.15, top + h / 2.0),
        (left + 30.0, top + h / 2.0),
    ] {
        let hit = click_shadow_checkbox_at(browser, px, py).await;
        sdbg!("[solver] shadow click at {:.0},{:.0} -> {}", px, py, hit);
        if hit {
            return true;
        }
    }
    // Coordinate fallback for a widget whose DOM is not exposed.
    let x = left + 30.0_f64.min(w / 2.0);
    let y = top + h / 2.0;
    if x.is_finite() && y.is_finite() {
        let _ = browser.mouse_click(x, y, "left").await;
        return true;
    }
    false
}

async fn click_page_widget(browser: &BrowserController) -> bool {
    let js = r#"(() => {
      const vis = e => { const s = getComputedStyle(e); const r = e.getBoundingClientRect(); return s.display !== 'none' && s.visibility !== 'hidden' && r.width > 0 && r.height > 0; };
      const sels = ['.cf-turnstile[data-sitekey]', '[data-sitekey]', '.cf-turnstile', '.frc-captcha', 'altcha-widget', '[id^=cf-turnstile]', '[class*=turnstile]'];
      let el = null;
      for (const s of sels) { for (const e of document.querySelectorAll(s)) { if (vis(e)) { el = e; break; } } if (el) break; }
      if (!el) return { ok: false };
      try { el.scrollIntoView({ block: 'center', inline: 'nearest', behavior: 'instant' }); } catch (_) { el.scrollIntoView(); }
      const r = el.getBoundingClientRect();
      return { ok: true, x: r.left + Math.min(30, r.width / 2), y: r.top + r.height / 2 };
    })()"#;
    let Ok(v) = browser.eval(js).await else {
        return false;
    };
    if v.get("ok").and_then(|x| x.as_bool()) != Some(true) {
        return false;
    }
    let x = v.get("x").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let y = v.get("y").and_then(|x| x.as_f64()).unwrap_or(0.0);
    if x > 0.0 && y > 0.0 {
        let _ = browser.mouse_click(x, y, "left").await;
    }
    let _ = browser
        .eval(
            r#"(() => { const e = document.querySelector('.cf-turnstile[data-sitekey], [data-sitekey], .cf-turnstile, .h-captcha, .g-recaptcha, .frc-captcha, altcha-widget'); if (e) { try { e.click(); } catch (_) {} } return true; })()"#,
        )
        .await;
    true
}

async fn click_once(browser: &BrowserController, p: &Probe) -> bool {
    let mut found = false;
    if p.kind.starts_with("cf") || p.kind == "turnstile" || p.detected {
        for f in p.frames.iter().filter(|f| is_cloudflare_frame(&f.url)) {
            if click_frame_widget(browser, f).await {
                // One click per pass: a second click can toggle the checkbox back.
                return true;
            }
        }
        if click_page_widget(browser).await {
            return true;
        }
        if !found {
            if let Ok(vp) = browser.eval("({ w: window.innerWidth, h: window.innerHeight })").await {
                let w = vp.get("w").and_then(|x| x.as_f64()).unwrap_or(1280.0);
                let h = vp.get("h").and_then(|x| x.as_f64()).unwrap_or(720.0);
                let _ = browser.mouse_click((w / 2.0) - 140.0, h / 2.0, "left").await;
                found = true;
            }
        }
        if !found {
            // Trusted keyboard fallback used by the reference solvers.
            let _ = browser.press_key("Tab").await;
            tokio::time::sleep(Duration::from_millis(180)).await;
            let _ = browser.press_key("space").await;
            found = true;
        }
    } else if p.kind == "hcaptcha" || p.kind == "recaptcha" || p.kind == "google_sorry" {
        for f in p.frames.iter().filter(|f| is_captcha_frame(&f.url)) {
            if click_frame_widget(browser, f).await {
                found = true;
            }
        }
    } else if p.kind == "friendly-captcha" || p.kind == "altcha" || p.kind == "cap" {
        if click_page_widget(browser).await {
            found = true;
        }
    }
    found
}

async fn navigate_raw(browser: &BrowserController, url: &str) {
    if let Ok(session) = browser.active_session().await {
        let _ = session
            .send("Page.navigate", json!({ "url": url }))
            .await;
    }
}

// Apply the same conservative reporting rules to every exit, including fallbacks.
// This only downgrades a claim of success; it never schedules another attempt.
fn finalize_report(mut report: SolveResult, live: &Probe) -> SolveResult {
    if !report.solved {
        return report;
    }
    if is_interstitial_wall(live) {
        report.solved = false;
        report.result = "blocked".into();
        report.challenge = true;
        report.error = Some("Verification is still displayed; manual review required".into());
    } else if report.token.as_deref() == Some("XXXX.DUMMY.TOKEN.XXXX") {
        report.solved = false;
        report.result = "test_token".into();
        report.error = Some("Test response only; production verification not established".into());
    } else if report.result == "none" {
        report.solved = false;
    }
    report
}

pub async fn solve_current(browser: &BrowserController, opts: &SolveOptions) -> SolveResult {
    // Read the live page once: a cookie is not access, and a widget that merely
    // stays on the page (nowsecure.nl) must not be mistaken for an unsolved wall.
    let live = probe(browser).await;
    let wall = is_interstitial_wall(&live);
    let mut report = SolveResult {
        solved: false,
        result: "none".into(),
        captcha: live.kind.clone(),
        token: None,
        clearance: None,
        challenge: live.challenge,
        kind: live.kind.clone(),
        clicks: 0,
        duration_ms: 0,
        url: live.url.clone(),
        title: live.title.clone(),
        error: None,
    };

    // Out-of-process pure-Rust solver first: no browser work, usually a few
    // seconds, and the only backend that currently completes real sitekeys.
    let is_cf_kind = matches!(
        live.kind.as_str(),
        "turnstile" | "interstitial" | "cf-managed" | "cloudflare" | ""
    );
    if crate::cfsolve::available() && is_cf_kind && (live.detected || wall) && !live.url.is_empty() {
        report = crate::cfsolve::attempt(
            browser,
            &live.url,
            live.sitekey.as_deref(),
            opts.timeout,
            report,
        )
        .await;
    }

    // Native click/token path keeps working without any external tool.
    if !report.solved {
        let fallback = report.error.take();
        report = collect_result(browser, opts).await;
        if report.error.is_none() {
            report.error = fallback;
        }
    }

    // Paid service tier: the only backend that can answer image/grid challenges,
    // so it runs last and only when a key is configured.
    if !report.solved && crate::captcha_api::enabled() {
        let kind = live.kind.as_str();
        if let (Some(sitekey), true) = (
            live.sitekey.clone(),
            matches!(kind, "turnstile" | "interstitial" | "hcaptcha" | "recaptcha"),
        ) {
            let target = if live.url.is_empty() { report.url.clone() } else { live.url.clone() };
            match crate::captcha_api::solve(&target, &sitekey, kind, opts.timeout).await {
                Ok(token) => {
                    if let Ok(session) = browser.active_session().await {
                        let _ = crate::sidecar::inject_token(&session, &token, kind).await;
                    }
                    report.solved = true;
                    report.result = "token".into();
                    report.token = Some(token);
                    report.challenge = false;
                    report.error = Some("solved by captcha service".into());
                }
                Err(error) => {
                    let base = report.error.take().unwrap_or_else(|| "native solve failed".into());
                    report.error = Some(format!("{base}; captcha-api: {error}"));
                }
            }
        }
    }

    // cfsolve reloads the page after installing clearance. Finalize against a
    // fresh observation, or a cleared page would still be judged by the old wall.
    let live = probe(browser).await;
    finalize_report(report, &live)
}

/// True only when the document is still Cloudflare's challenge *shell*.
///
/// Deliberately narrow: a page that keeps an embedded Turnstile widget after
/// passing looks identical to a wall if you only ask "is a widget present?".
fn is_interstitial_wall(p: &Probe) -> bool {
    let title = p.title.to_ascii_lowercase();
    if title.contains("just a moment")
        || title.contains("attention required")
        || title.contains("checking your browser")
        || title.contains("one more step")
        || title.contains("security check")
        || title.contains("please wait")
    {
        return true;
    }
    let body = p.body.to_ascii_lowercase();
    body.contains("performing security verification")
        || body.contains("checking your browser before accessing")
        || body.contains("enable javascript and cookies to continue")
        || body.contains("verify you are human by completing the action below")
}

async fn collect_result(browser: &BrowserController, opts: &SolveOptions) -> SolveResult {
    let started = Instant::now();
    let mut clicks = 0u32;
    let mut last_error: Option<String> = None;
    let mut p = probe(browser).await;
    let start_url = p.url.clone();
    let mut challenge_seen = false;
    let mut inactive_samples = 0u32;
    let mut clearance_at: Option<Instant> = None;
    let mut recovery_attempted = false;
    let mut sidecar_tried = false;

    let warmup_deadline = started + opts.warmup;
    while Instant::now() < warmup_deadline {
        if p.token.is_some() || (!p.challenge && p.detected) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        p = probe(browser).await;
    }

    let deadline = started + opts.timeout;
    let mut next_click = Instant::now();
    loop {
        p = probe(browser).await;

        if let Some(token) = p.token.clone() {
            return SolveResult {
                solved: true,
                result: "token".to_string(),
                captcha: if p.kind.is_empty() { "turnstile".to_string() } else { p.kind.clone() },
                token: Some(token),
                clearance: p.clearance.clone(),
                challenge: false,
                kind: p.kind,
                clicks,
                duration_ms: started.elapsed().as_millis(),
                url: p.url,
                title: p.title,
                error: None,
            };
        }

        if p.clearance.is_some() && !p.challenge && challenge_seen {
            return SolveResult {
                solved: true,
                result: "clearance".to_string(),
                captcha: if p.kind.is_empty() { "cf-managed".to_string() } else { p.kind.clone() },
                token: None,
                clearance: p.clearance,
                challenge: false,
                kind: p.kind,
                clicks,
                duration_ms: started.elapsed().as_millis(),
                url: p.url,
                title: p.title,
                error: None,
            };
        }

        if p.challenge {
            challenge_seen = true;
            inactive_samples = 0;
        } else if !p.url.is_empty() {
            // A failed evaluate during navigation leaves url empty; do not count
            // that transient as evidence the challenge is gone.
            inactive_samples += 1;
        }

        // Two quiet samples avoid declaring a transient navigation state solved.
        if !p.detected && !p.challenge && inactive_samples >= 2 {
            return SolveResult {
                solved: true,
                result: if challenge_seen && p.clearance.is_some() { "clearance".to_string() } else { "none".to_string() },
                captcha: if p.kind.is_empty() { "cloudflare".to_string() } else { p.kind.clone() },
                token: None,
                clearance: p.clearance,
                challenge: false,
                kind: p.kind,
                clicks,
                duration_ms: started.elapsed().as_millis(),
                url: p.url,
                title: p.title,
                error: None,
            };
        }

        // A cookie can coexist with a visible interstitial.
        if p.clearance.is_some() && challenge_seen {
            let now = Instant::now();
            let since = *clearance_at.get_or_insert(now);
            if now.duration_since(since) > Duration::from_millis(1500) {
                if !recovery_attempted && !start_url.is_empty() {
                    recovery_attempted = true;
                    // A failed non-interactive attempt leaves a retry marker
                    // that makes Cloudflare challenge the next request again.
                    let _ = browser.delete_cookie("cf_chl_rc_ni", None).await;
                    let _ = browser.delete_cookie("cf_chl_2", None).await;
                    let _ = navigate_raw(browser, &start_url).await;
                    tokio::time::sleep(Duration::from_millis(900)).await;
                    continue;
                }
                let still = p.challenge;
                let clearance = p.clearance.clone();
                return SolveResult {
                    solved: true,
                    result: "clearance".to_string(),
                    captcha: if p.kind.is_empty() { "cf-managed".to_string() } else { p.kind.clone() },
                    token: None,
                    clearance,
                    challenge: still,
                    kind: p.kind,
                    clicks,
                    duration_ms: started.elapsed().as_millis(),
                    url: p.url,
                    title: p.title,
                    error: None,
                };
            }
        } else if p.clearance.is_none() {
            clearance_at = None;
        }

        // v0.6.3: Fast-fail on hCaptcha / reCAPTCHA / google_sorry image-grid challenges
        // when no paid API key is configured (<=1 click / <=3s instead of burning 30-45s).
        if matches!(p.kind.as_str(), "hcaptcha" | "recaptcha" | "google_sorry")
            && !crate::captcha_api::enabled()
            && (clicks >= 1 || started.elapsed() > Duration::from_secs(3))
        {
            return SolveResult {
                solved: false,
                result: "unsupported_image_captcha".to_string(),
                captcha: p.kind.clone(),
                token: None,
                clearance: p.clearance,
                challenge: p.challenge,
                kind: p.kind,
                clicks,
                duration_ms: started.elapsed().as_millis(),
                url: p.url,
                title: p.title,
                error: Some(
                    "Interactive image captcha requires MOLIPANDA_CAPTCHA_KEY or headed human takeover"
                        .to_string(),
                ),
            };
        }

        // An embedded widget that never renders is not worth the whole timeout.
        if p.kind == "turnstile" && !p.rendered && started.elapsed() > opts.render_grace {
            return SolveResult {
                solved: false,
                result: "none".to_string(),
                captcha: "turnstile".to_string(),
                token: None,
                clearance: p.clearance,
                challenge: p.challenge,
                kind: p.kind,
                clicks,
                duration_ms: started.elapsed().as_millis(),
                url: p.url,
                title: p.title,
                error: Some("turnstile widget did not render".to_string()),
            };
        }

        if Instant::now() >= deadline {
            // Last chance: a real headed browser can still read a managed
            // challenge that Moli's engine cannot complete. It is only started
            // now, after the native attempts have failed.
            if !sidecar_tried
                && std::env::var("MOLIPANDA_SIDECAR").map(|v| v != "0").unwrap_or(false)
            {
                if let Ok(sr) = crate::sidecar::solve(&start_url, Duration::from_secs(28)).await {
                    if let Some(token) = sr.token.clone() {
                        if let Ok(sess) = browser.active_session().await {
                            let _ = crate::sidecar::inject_token(&sess, &token, &p.kind).await;
                        }
                        return SolveResult {
                            solved: true,
                            result: "token".to_string(),
                            captcha: p.kind.clone(),
                            token: Some(token),
                            clearance: p.clearance,
                            challenge: false,
                            kind: p.kind,
                            clicks,
                            duration_ms: started.elapsed().as_millis(),
                            url: sr.url,
                            title: sr.title,
                            error: Some("solved via headed-Chromium sidecar".to_string()),
                        };
                    }
                    if let Some(clearance) = sr.clearance.clone() {
                        let _ = browser
                            .set_cookie("cf_clearance", &clearance, None, Some("/"), Some(&start_url), Some(true), Some(true))
                            .await;
                        return SolveResult {
                            solved: true,
                            result: "clearance".to_string(),
                            captcha: if p.kind.is_empty() { "cf-managed".to_string() } else { p.kind.clone() },
                            token: None,
                            clearance: Some(clearance),
                            challenge: sr.title.to_lowercase().contains("just a moment"),
                            kind: p.kind,
                            clicks,
                            duration_ms: started.elapsed().as_millis(),
                            url: sr.url,
                            title: sr.title,
                            error: Some("resolved via headed-Chromium sidecar".to_string()),
                        };
                    }
                    if sr.text.len() > 80 {
                        return SolveResult {
                            solved: true,
                            result: "none".to_string(),
                            captcha: p.kind.clone(),
                            token: None,
                            clearance: p.clearance,
                            challenge: false,
                            kind: p.kind,
                            clicks,
                            duration_ms: started.elapsed().as_millis(),
                            url: sr.url,
                            title: sr.title,
                            error: Some("page recovered via headed-Chromium sidecar".to_string()),
                        };
                    }
                }
            }
            return SolveResult {
                solved: false,
                result: "none".to_string(),
                captcha: if p.kind.is_empty() { "unknown".to_string() } else { p.kind.clone() },
                token: None,
                clearance: p.clearance,
                challenge: p.challenge,
                kind: p.kind,
                clicks,
                duration_ms: started.elapsed().as_millis(),
                url: p.url,
                title: p.title,
                error: last_error.or_else(|| Some("challenge did not clear before timeout".to_string())),
            };
        }

        // A Turnstile widget can be genuinely stuck in Moli's engine (its
        // non-interactive proof never completes). After a short native grace,
        // use the headed-Chromium sidecar to obtain the token, then write that
        // token into this page. Tokens are site-key bound, not TLS bound.
        if p.kind == "turnstile"
            && p.token.is_none()
            && !sidecar_tried
            && std::env::var("MOLIPANDA_SIDECAR").map(|v| v != "0").unwrap_or(false)
            && started.elapsed() > Duration::from_secs(4)
        {
            sidecar_tried = true;
            if let Ok(sr) = crate::sidecar::solve(&start_url, Duration::from_secs(22)).await {
                if let Some(token) = sr.token.clone() {
                    if let Ok(sess) = browser.active_session().await {
                        let _ = crate::sidecar::inject_token(&sess, &token, "turnstile").await;
                    }
                    return SolveResult {
                        solved: true,
                        result: "token".to_string(),
                        captcha: "turnstile".to_string(),
                        token: Some(token),
                        clearance: p.clearance,
                        challenge: false,
                        kind: p.kind,
                        clicks,
                        duration_ms: started.elapsed().as_millis(),
                        url: sr.url,
                        title: sr.title,
                        error: None,
                    };
                }
            }
        }

        // Once cf_clearance exists, stop clicking and let Cloudflare redirect.
        // A second click during "Performing security verification" can reset it.
        if p.challenge && p.clearance.is_none() && clicks < opts.max_clicks && Instant::now() >= next_click {
            if click_once(browser, &p).await {
                clicks += 1;
            } else {
                last_error = Some("challenge detected but no clickable widget found".to_string());
            }
            next_click = Instant::now() + opts.click_gap;
        }

        tokio::time::sleep(Duration::from_millis(350)).await;
    }
}

pub async fn solve_if_needed(browser: &BrowserController, opts: &SolveOptions) -> Option<SolveResult> {
    let p = probe(browser).await;
    if !p.challenge && p.token.is_none() {
        return None;
    }
    Some(solve_current(browser, opts).await)
}

#[cfg(test)]
mod reporting_tests {
    use super::*;

    fn observation(result: &str) -> SolveResult {
        SolveResult {
            solved: true,
            result: result.into(),
            captcha: String::new(),
            token: None,
            clearance: None,
            challenge: false,
            kind: String::new(),
            clicks: 0,
            duration_ms: 0,
            url: "https://example.invalid/".into(),
            title: String::new(),
            error: None,
        }
    }

    #[test]
    fn visible_interstitial_overrides_cookie_success() {
        let mut report = observation("clearance");
        report.challenge = true;
        report.title = "Just a moment...".into();
        report.clearance = Some("fixture".into());
        let live = Probe {
            title: report.title.clone(),
            ..Probe::default()
        };
        let json = serde_json::to_value(finalize_report(report, &live)).unwrap();
        assert_eq!(json["solved"], false);
        assert_eq!(json["result"], "blocked");
        assert_eq!(json["challenge"], true);
        assert!(json["error"].is_string());
    }

    #[test]
    fn token_claim_cannot_override_a_titleless_verification_screen() {
        let mut report = observation("token");
        report.token = Some("fixture".into());
        let live = Probe {
            body: "Performing security verification".into(),
            ..Probe::default()
        };
        let result = finalize_report(report, &live);
        assert!(!result.solved);
        assert_eq!(result.result, "blocked");
    }

    #[test]
    fn dummy_response_is_only_a_test_result() {
        let mut report = observation("token");
        report.token = Some("XXXX.DUMMY.TOKEN.XXXX".into());
        let report = finalize_report(report, &Probe::default());
        assert!(!report.solved);
        assert_eq!(report.result, "test_token");
    }

    #[test]
    fn ordinary_page_and_timeout_are_distinct_non_successes() {
        let ordinary = finalize_report(observation("none"), &Probe::default());
        assert!(!ordinary.solved && ordinary.error.is_none());
        let mut timeout = observation("none");
        timeout.solved = false;
        timeout.challenge = true;
        timeout.error = Some("timeout".into());
        assert_eq!(
            finalize_report(
                timeout,
                &Probe {
                    title: "Just a moment".into(),
                    ..Probe::default()
                }
            )
            .error
            .as_deref(),
            Some("timeout")
        );
    }
}
