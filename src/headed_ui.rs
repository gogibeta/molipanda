use anyhow::Result;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::{Html, IntoResponse},
    routing::get,
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Mutex};

use crate::agent::{AgentEvent, AgentSession};

const HEADED_UI_HTML: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>MoliPanda — Headed AI &amp; Interactive Control</title>
<style>
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body { background: #0d1117; color: #e6edf3; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; height: 100vh; display: flex; flex-direction: column; overflow: hidden; }
  .tabs { display: flex; align-items: center; gap: 6px; padding: 6px 10px; background: #161b22; border-bottom: 1px solid #262c36; overflow-x: auto; }
  .tab { display: flex; align-items: center; gap: 6px; padding: 5px 10px; background: #21262d; border-radius: 6px; cursor: pointer; font-size: 12px; max-width: 210px; white-space: nowrap; border: 1px solid transparent; }
  .tab.active { background: #1f6feb33; border-color: #388bfd; color: #fff; }
  .tab span { overflow: hidden; text-overflow: ellipsis; }
  .tab .x { opacity: 0.7; font-weight: bold; padding: 0 3px; }
  .tab .x:hover { opacity: 1; color: #ff7b72; }
  .toolbar { display: flex; align-items: center; gap: 6px; padding: 6px 10px; background: #161b22; border-bottom: 1px solid #262c36; }
  button { background: #21262d; color: #e6edf3; border: 1px solid #30363d; border-radius: 6px; padding: 5px 10px; font-size: 12px; cursor: pointer; white-space: nowrap; }
  button:hover { background: #30363d; }
  button.primary { background: #238636; border-color: #2ea043; }
  button.danger { background: #b62324; border-color: #f85149; }
  button.active-toggle { background: #1f6feb; border-color: #388bfd; }
  input.url, input.prompt { flex: 1; background: #0d1117; color: #e6edf3; border: 1px solid #30363d; border-radius: 6px; padding: 6px 10px; font-size: 13px; outline: none; }
  input.url:focus, input.prompt:focus { border-color: #388bfd; }
  .main { flex: 1; display: flex; overflow: hidden; position: relative; min-height: 0; }
  .stage { flex: 1; display: flex; align-items: center; justify-content: center; background: #090c10; overflow: auto; position: relative; }
  #screen { max-width: 100%; max-height: 100%; cursor: pointer; border: 1px solid #262c36; background: #fff; outline: none; }
  .drawer { width: 350px; background: #161b22; border-left: 1px solid #262c36; display: none; flex-direction: column; padding: 10px; gap: 8px; overflow-y: auto; font-size: 12px; }
  .drawer.open { display: flex; }
  pre { background: #0d1117; padding: 8px; border-radius: 6px; overflow-x: auto; font-size: 11px; white-space: pre-wrap; word-break: break-all; max-height: 68vh; }
  .ai-panel { background: #161b22; border-top: 1px solid #30363d; display: flex; flex-direction: column; }
  .ai-log { max-height: 110px; overflow-y: auto; padding: 6px 10px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 11px; background: #0b0f14; border-bottom: 1px solid #21262d; display: none; }
  .ai-log.has-items { display: block; }
  .log-row { padding: 2px 0; border-bottom: 1px solid #161b22; }
  .log-row .badge { display: inline-block; padding: 1px 5px; border-radius: 4px; font-size: 10px; margin-right: 6px; background: #1f6feb44; color: #79c0ff; }
  .log-row.done .badge { background: #23863655; color: #56d364; }
  .log-row.handoff .badge { background: #d2992255; color: #e3b341; }
  .log-row.error .badge { background: #f8514944; color: #ff7b72; }
  .ai-bar { display: flex; align-items: center; gap: 6px; padding: 8px 10px; }
  .engine-pill { font-size: 11px; padding: 4px 8px; border-radius: 999px; background: #1f6feb22; border: 1px solid #388bfd66; color: #79c0ff; white-space: nowrap; }
  .challenge-banner { display: none; align-items: center; justify-content: space-between; gap: 10px; padding: 8px 12px; background: #3b2606; border-bottom: 1px solid #d29922; color: #f8d486; font-size: 12px; }
  .challenge-banner.visible { display: flex; }
  .challenge-banner .actions { display: flex; gap: 6px; flex-shrink: 0; }
  .challenge-banner button.resume { background: #d29922; color: #0d1117; border-color: #e3b341; font-weight: 600; }
  .status { padding: 3px 10px; background: #0d1117; border-top: 1px solid #21262d; font-size: 11px; color: #8b949e; display: flex; justify-content: space-between; }
</style>
</head>
<body>
  <div class="tabs" id="tabs"></div>
  <div class="toolbar">
    <button onclick="send({type:'back'})" title="Back">&#8592;</button>
    <button onclick="send({type:'forward'})" title="Forward">&#8594;</button>
    <button onclick="send({type:'reload'})" title="Reload">&#8635;</button>
    <input id="url" class="url" placeholder="Enter URL (e.g. https://example.com) and press Enter..." />
    <button class="primary" onclick="go()">Go</button>
    <button id="modeBtn" class="active-toggle" onclick="toggleStream()">Headed: ON</button>
    <button onclick="toggleDrawer('cookies')">Cookies</button>
    <button onclick="toggleDrawer('tree')">AI Tree</button>
    <button onclick="openConsole()" title="DevTools Console & JS Errors">Console</button>
    <button onclick="openNetwork()" title="DevTools Network Requests">Network</button>
    <button onclick="saveScript()" title="Save recorded actions to MoliScript">Save Script</button>
  </div>
  <div class="challenge-banner" id="challengeBanner">
    <span id="challengeText">Verification required — complete it in the browser below. MoliPanda will auto-resume once cleared.</span>
    <div class="actions">
      <button class="resume" onclick="resumeAgent()">Recheck page</button>
      <button onclick="saveCookiesQuick()">Save Cookies</button>
    </div>
  </div>
  <div class="main">
    <div class="stage">
      <img id="screen" tabindex="0" alt="Moli live viewport" />
    </div>
    <div class="drawer" id="drawer">
      <div style="display:flex;justify-content:space-between;align-items:center;">
        <strong id="drawerTitle">Inspector</strong>
        <button onclick="closeDrawer()">Close</button>
      </div>
      <pre id="drawerBody">Loading...</pre>
    </div>
  </div>
  <div class="ai-panel">
    <div class="ai-log" id="aiLog"></div>
    <div class="ai-bar">
      <span class="engine-pill" id="engineBadge">engine: loading...</span>
      <input id="promptInput" class="prompt" placeholder="Tell MoliPanda what to do in plain English (Drex / Jev / WebJev / LLM) or run /goto, /click @1, /fill @3 admin..." />
      <button id="runPromptBtn" class="primary" onclick="runPrompt()">Run AI</button>
      <button id="stopPromptBtn" class="danger" onclick="stopAgent()" style="display:none;">Stop</button>
    </div>
  </div>
  <div class="status">
    <span id="statusText">Connecting to MoliPanda...</span>
    <span>Click viewport to take manual control anytime | Drex / Jev / WebJev / LLM ready</span>
  </div>
<script>
const wsProto = location.protocol === 'https:' ? 'wss:' : 'ws:';
let ws;
let streaming = true;
const screenEl = document.getElementById('screen');
const urlEl = document.getElementById('url');
const tabsEl = document.getElementById('tabs');
const statusEl = document.getElementById('statusText');
const promptEl = document.getElementById('promptInput');
const aiLogEl = document.getElementById('aiLog');
const runBtn = document.getElementById('runPromptBtn');
const stopBtn = document.getElementById('stopPromptBtn');
const engineBadge = document.getElementById('engineBadge');

function appendLog(kind, label, detail) {
  aiLogEl.classList.add('has-items');
  const row = document.createElement('div');
  row.className = 'log-row ' + (kind || '');
  const safeDetail = String(detail || '').replace(/</g, '&lt;');
  const safeLabel = String(label || '').replace(/</g, '&lt;');
  row.innerHTML = `<span class="badge">${safeLabel}</span><span>${safeDetail}</span>`;
  aiLogEl.appendChild(row);
  aiLogEl.scrollTop = aiLogEl.scrollHeight;
}

function setRunning(running) {
  runBtn.style.display = running ? 'none' : 'inline-block';
  stopBtn.style.display = running ? 'inline-block' : 'none';
}

function connect() {
  ws = new WebSocket(`${wsProto}//${location.host}/ws/live`);
  ws.onopen = () => {
    statusEl.textContent = 'Connected (Moli live control active)';
    send({type:'info'});
    send({type:'tabs'});
    send({type:'frame'});
  };
  ws.onclose = () => { statusEl.textContent = 'Reconnecting...'; setTimeout(connect, 1000); };
  ws.onmessage = (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.type === 'info') {
      engineBadge.textContent = 'engine: ' + (msg.engine || 'manual');
    } else if (msg.type === 'frame' && msg.data) {
      const mime = msg.format === 'jpeg' ? 'image/jpeg' : 'image/png';
      screenEl.src = `data:${mime};base64,${msg.data}`;
    } else if (msg.type === 'tabs') {
      renderTabs(msg.tabs || [], msg.active);
    } else if (msg.type === 'cookies') {
      document.getElementById('drawerTitle').textContent = `Cookies (${(msg.cookies||[]).length})`;
      document.getElementById('drawerBody').textContent = JSON.stringify(msg.cookies || [], null, 2);
    } else if (msg.type === 'tree') {
      document.getElementById('drawerTitle').textContent = 'AI Interactive Tree';
      document.getElementById('drawerBody').textContent = msg.tree || '';
    } else if (msg.type === 'console') {
      document.getElementById('drawerTitle').textContent = `DevTools Console (${(msg.logs||[]).length})`;
      document.getElementById('drawerBody').textContent = JSON.stringify(msg.logs || [], null, 2);
    } else if (msg.type === 'network') {
      document.getElementById('drawerTitle').textContent = `DevTools Network (${(msg.requests||[]).length})`;
      document.getElementById('drawerBody').textContent = JSON.stringify(msg.requests || [], null, 2);
    } else if (msg.type === 'status') {
      statusEl.textContent = msg.text;
    } else if (msg.type === 'verification') {
      const banner = document.getElementById('challengeBanner');
      banner.classList.toggle('visible', !!msg.detail);
      if (msg.detail) {
        document.getElementById('challengeText').textContent = msg.detail;
        statusEl.textContent = 'Waiting for human verification';
        screenEl.focus();
      } else if (statusEl.textContent === 'Waiting for human verification') {
        statusEl.textContent = 'Verification wait ended — check the current page';
      }
    } else if (msg.type === 'agent_event') {
      const conf = (msg.confidence != null) ? ` (${(msg.confidence * 100).toFixed(1)}%)` : '';
      appendLog(msg.kind, `#${msg.step} ${msg.action}${conf}`, msg.detail);
      if (msg.kind === 'challenge_resumed') {
        statusEl.textContent = 'Verification screen gone — refreshing page';
      } else if (msg.kind === 'done' || msg.kind === 'handoff' || msg.kind === 'error' || msg.kind === 'stopped') {
        setRunning(false);
        statusEl.textContent = msg.kind === 'handoff' ? 'Paused for manual takeover' : 'Agent finished';
      }
    }
  };
}
function send(obj) { if (ws && ws.readyState === 1) ws.send(JSON.stringify(obj)); }
function go() { const u = urlEl.value.trim(); if (u) send({type:'goto', url: u}); }
urlEl.addEventListener('keydown', (e) => { if (e.key === 'Enter') go(); });

function runPrompt() {
  const text = promptEl.value.trim();
  if (!text) return;
  setRunning(true);
  appendLog('step', 'prompt', text);
  statusEl.textContent = 'Agent running...';
  send({type: 'prompt', text});
  promptEl.value = '';
}
function stopAgent() {
  send({type: 'stop_agent'});
  setRunning(false);
  document.getElementById('challengeBanner').classList.remove('visible');
  appendLog('handoff', 'stopped', 'Cancelled by user — manual control active');
}
function resumeAgent() {
  send({type: 'resume_agent'});
  statusEl.textContent = 'Waiting for human verification';
}
function saveCookiesQuick() {
  send({type: 'save_cookies_quick', path: 'molipanda_cookies.json'});
}
function saveScript() {
  send({type: 'save_script', path: 'session.ms.json'});
}
promptEl.addEventListener('keydown', (e) => { if (e.key === 'Enter') runPrompt(); });

function renderTabs(tabs, active) {
  tabsEl.innerHTML = '';
  tabs.forEach((t, idx) => {
    const div = document.createElement('div');
    div.className = 'tab' + (t.id === active ? ' active' : '');
    const label = t.title || t.url || ('Tab ' + idx);
    div.innerHTML = `<span>${label.replace(/</g,'&lt;')}</span><span class="x">&times;</span>`;
    div.onclick = (e) => {
      if (e.target.classList.contains('x')) { send({type:'close_tab', target: t.id}); }
      else { send({type:'switch_tab', target: t.id}); }
    };
    tabsEl.appendChild(div);
    if (t.id === active && document.activeElement !== urlEl) { urlEl.value = t.url || ''; }
  });
  const add = document.createElement('button');
  add.textContent = '+ New Tab';
  add.onclick = () => send({type:'new_tab', url: 'about:blank'});
  tabsEl.appendChild(add);
}

function toggleStream() {
  streaming = !streaming;
  const btn = document.getElementById('modeBtn');
  btn.textContent = streaming ? 'Headed: ON' : 'Headless: ON';
  btn.className = streaming ? 'active-toggle' : '';
  send({type: streaming ? 'start_stream' : 'stop_stream'});
}
function toggleDrawer(kind) {
  document.getElementById('drawer').classList.add('open');
  send({type: kind});
}
function openConsole() { document.getElementById('drawer').classList.add('open'); send({type:'console'}); }
function openNetwork() { document.getElementById('drawer').classList.add('open'); send({type:'network'}); }
function closeDrawer() { document.getElementById('drawer').classList.remove('open'); }

function toViewportCoords(e) {
  const rect = screenEl.getBoundingClientRect();
  const natW = screenEl.naturalWidth || rect.width || 1280;
  const natH = screenEl.naturalHeight || rect.height || 800;
  return {
    x: Math.round((e.clientX - rect.left) * (natW / rect.width)),
    y: Math.round((e.clientY - rect.top) * (natH / rect.height))
  };
}
screenEl.addEventListener('click', (e) => {
  screenEl.focus();
  const pt = toViewportCoords(e);
  send({type:'click_xy', x: pt.x, y: pt.y, button: 'left'});
});
screenEl.addEventListener('contextmenu', (e) => {
  e.preventDefault();
  const pt = toViewportCoords(e);
  send({type:'click_xy', x: pt.x, y: pt.y, button: 'right'});
});
screenEl.addEventListener('wheel', (e) => {
  e.preventDefault();
  const pt = toViewportCoords(e);
  send({type:'wheel', x: pt.x, y: pt.y, dx: e.deltaX, dy: e.deltaY});
}, { passive: false });
screenEl.addEventListener('keydown', (e) => {
  e.preventDefault();
  if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
    send({type:'type', text: e.key});
  } else {
    send({type:'key', key: e.key});
  }
});
connect();
</script>
</body>
</html>"##;

pub async fn start_headed_ui(
    session: Arc<AgentSession>,
    host: &str,
    port: u16,
) -> Result<(String, tokio::task::JoinHandle<()>)> {
    let app = Router::new()
        .route("/", get(|| async { Html(HEADED_UI_HTML) }))
        .route(
            "/api/health",
            get(|State(s): State<Arc<AgentSession>>| async move {
                Json(json!({
                    "ok": true,
                    "engine": "moli",
                    "ai_engine": s.active_engine_label()
                }))
            }),
        )
        .route("/ws/live", get(ws_handler))
        .with_state(session);

    let listener = TcpListener::bind(format!("{}:{}", host, port)).await?;
    let actual_port = listener.local_addr()?.port();
    let url = format!("http://{}:{}", host, actual_port);

    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    Ok((url, handle))
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    State(session): State<Arc<AgentSession>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_live_socket(socket, session))
}

async fn handle_live_socket(socket: WebSocket, session: Arc<AgentSession>) {
    let browser = session.browser.clone();
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();

    let writer = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if ws_tx.send(Message::Text(msg.into())).await.is_err() {
                break;
            }
        }
    });

    // CLI and MCP waits do not have the inline prompt's event channel.
    // Subscribe to the current state so opening the UI mid-wait works as well.
    let mut handoff = session.handoff.subscribe();
    let notify_ui = out_tx.clone();
    let banner = tokio::spawn(async move {
        loop {
            let detail = handoff.borrow_and_update().clone();
            let msg = json!({ "type": "verification", "detail": detail });
            if notify_ui.send(msg.to_string()).is_err() || handoff.changed().await.is_err() {
                break;
            }
        }
    });

    let streaming = Arc::new(AtomicBool::new(true));
    let streaming_bg = streaming.clone();
    let browser_bg = browser.clone();
    let out_bg = out_tx.clone();
    let poller = tokio::spawn(async move {
        let mut last_hash: u64 = 0;
        loop {
            tokio::time::sleep(Duration::from_millis(350)).await;
            if !streaming_bg.load(Ordering::Relaxed) {
                continue;
            }
            if let Ok(b64) = browser_bg.screenshot_base64(false).await {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                b64.hash(&mut h);
                let cur = h.finish();
                if cur != last_hash {
                    last_hash = cur;
                    let _ = out_bg.send(
                        json!({ "type": "frame", "format": "png", "data": b64 }).to_string(),
                    );
                }
            }
        }
    });

    let active_task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>> =
        Arc::new(Mutex::new(None));

    while let Some(Ok(msg)) = ws_rx.next().await {
        if let Message::Text(text) = msg {
            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match kind {
                    "info" => {
                        let _ = out_tx.send(
                            json!({ "type": "info", "engine": session.active_engine_label() })
                                .to_string(),
                        );
                    }
                    "prompt" => {
                        if let Some(prompt_text) = val.get("text").and_then(|v| v.as_str()) {
                            // Abort any previous running agent task
                            if let Some(prev) = active_task.lock().await.take() {
                                prev.abort();
                            }
                            let prompt_owned = prompt_text.to_string();
                            let sess = session.clone();
                            let out_ev = out_tx.clone();
                            let handle = tokio::spawn(async move {
                                let (ev_tx, mut ev_rx) = mpsc::unbounded_channel::<AgentEvent>();
                                let out_fwd = out_ev.clone();
                                let browser_fwd = sess.browser.clone();
                                let fwd = tokio::spawn(async move {
                                    while let Some(ev) = ev_rx.recv().await {
                                        let _ = out_fwd.send(
                                            json!({
                                                "type": "agent_event",
                                                "kind": ev.kind,
                                                "step": ev.step,
                                                "engine": ev.engine,
                                                "action": ev.action,
                                                "confidence": ev.confidence,
                                                "detail": ev.detail
                                            })
                                            .to_string(),
                                        );
                                        send_tabs_and_frame(&browser_fwd, &out_fwd).await;
                                    }
                                });

                                if let Err(e) = sess.run_prompt(&prompt_owned, 20, Some(ev_tx)).await {
                                    let _ = out_ev.send(
                                        json!({
                                            "type": "agent_event",
                                            "kind": "error",
                                            "step": 0,
                                            "engine": sess.active_engine_label(),
                                            "action": "error",
                                            "detail": e.to_string()
                                        })
                                        .to_string(),
                                    );
                                }
                                let _ = fwd.await;
                                send_tabs_and_frame(&sess.browser, &out_ev).await;
                            });
                            *active_task.lock().await = Some(handle);
                        }
                    }
                    "stop_agent" => {
                        if let Some(prev) = active_task.lock().await.take() {
                            prev.abort();
                        }
                        let _ = out_tx.send(
                            json!({ "type": "status", "text": "Agent stopped — manual control active" })
                                .to_string(),
                        );
                        let _ = out_tx.send(
                            json!({
                                "type": "agent_event",
                                "kind": "stopped",
                                "step": 0,
                                "engine": session.active_engine_label(),
                                "action": "stop",
                                "detail": "Agent stopped — manual control active"
                            })
                            .to_string(),
                        );
                    }
                    "resume_agent" => {
                        session.hitl_resume.notify_waiters();
                    }
                    "save_cookies_quick" => {
                        let path = val
                            .get("path")
                            .and_then(|v| v.as_str())
                            .unwrap_or("molipanda_cookies.json");
                        match session.browser.save_cookies_file(Path::new(path)).await {
                            Ok(n) => {
                                let _ = out_tx.send(
                                    json!({ "type": "status", "text": format!("Saved {} cookies to {}", n, path) })
                                        .to_string(),
                                );
                            }
                            Err(e) => {
                                let _ = out_tx.send(
                                    json!({ "type": "status", "text": format!("Cookie save failed: {}", e) })
                                        .to_string(),
                                );
                            }
                        }
                    }
                    "save_script" => {
                        let path = val
                            .get("path")
                            .and_then(|v| v.as_str())
                            .unwrap_or("session.ms.json");
                        let s = session.script.lock().await;
                        match s.save_to_file(Path::new(path)) {
                            Ok(()) => {
                                let _ = out_tx.send(
                                    json!({
                                        "type": "agent_event",
                                        "kind": "done",
                                        "step": s.steps.len(),
                                        "engine": "recorder",
                                        "action": "save_script",
                                        "detail": format!("Saved {} steps to {}", s.steps.len(), path)
                                    })
                                    .to_string(),
                                );
                            }
                            Err(e) => {
                                let _ = out_tx.send(
                                    json!({
                                        "type": "agent_event",
                                        "kind": "error",
                                        "step": 0,
                                        "engine": "recorder",
                                        "action": "save_script",
                                        "detail": e.to_string()
                                    })
                                    .to_string(),
                                );
                            }
                        }
                    }
                    "goto" => {
                        if let Some(u) = val.get("url").and_then(|v| v.as_str()) {
                            let _ = out_tx.send(
                                json!({ "type": "status", "text": format!("Loading {}...", u) })
                                    .to_string(),
                            );
                            let _ = browser.goto(u).await;
                            send_tabs_and_frame(&browser, &out_tx).await;
                        }
                    }
                    "back" => {
                        let _ = browser.back().await;
                        send_tabs_and_frame(&browser, &out_tx).await;
                    }
                    "forward" => {
                        let _ = browser.forward().await;
                        send_tabs_and_frame(&browser, &out_tx).await;
                    }
                    "reload" => {
                        let _ = browser.reload().await;
                        send_tabs_and_frame(&browser, &out_tx).await;
                    }
                    "tabs" => {
                        send_tabs(&browser, &out_tx).await;
                    }
                    "new_tab" => {
                        let u = val.get("url").and_then(|v| v.as_str());
                        let _ = browser.new_tab(u).await;
                        send_tabs_and_frame(&browser, &out_tx).await;
                    }
                    "switch_tab" => {
                        if let Some(t) = val.get("target").and_then(|v| v.as_str()) {
                            let _ = browser.switch_tab(t).await;
                            send_tabs_and_frame(&browser, &out_tx).await;
                        }
                    }
                    "close_tab" => {
                        let t = val.get("target").and_then(|v| v.as_str());
                        let _ = browser.close_tab(t).await;
                        send_tabs_and_frame(&browser, &out_tx).await;
                    }
                    "click_xy" => {
                        let x = val.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let y = val.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let btn = val.get("button").and_then(|v| v.as_str()).unwrap_or("left");
                        let _ = browser.mouse_click(x, y, btn).await;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                        send_tabs_and_frame(&browser, &out_tx).await;
                    }
                    "wheel" => {
                        let x = val.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let y = val.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let dx = val.get("dx").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let dy = val.get("dy").and_then(|v| v.as_f64()).unwrap_or(120.0);
                        let _ = browser.mouse_wheel(x, y, dx, dy).await;
                    }
                    "type" => {
                        if let Some(t) = val.get("text").and_then(|v| v.as_str()) {
                            let _ = browser.type_text(t).await;
                        }
                    }
                    "key" => {
                        if let Some(k) = val.get("key").and_then(|v| v.as_str()) {
                            let _ = browser.press_key(k).await;
                        }
                    }
                    "frame" => {
                        if let Ok(b64) = browser.screenshot_base64(false).await {
                            let _ = out_tx.send(
                                json!({ "type": "frame", "format": "png", "data": b64 })
                                    .to_string(),
                            );
                        }
                    }
                    "start_stream" => {
                        streaming.store(true, Ordering::Relaxed);
                        let _ = out_tx
                            .send(json!({ "type": "status", "text": "Headed live-view ON" }).to_string());
                    }
                    "stop_stream" => {
                        streaming.store(false, Ordering::Relaxed);
                        let _ = out_tx.send(
                            json!({ "type": "status", "text": "Headless mode (live-view paused)" })
                                .to_string(),
                        );
                    }
                    "console" => {
                        if let Ok(logs) = browser.console_logs(None, 80).await {
                            let _ = out_tx.send(json!({ "type": "console", "logs": logs }).to_string());
                        }
                    }
                    "network" => {
                        if let Ok(reqs) = browser.network_log(None, 80).await {
                            let _ = out_tx.send(json!({ "type": "network", "requests": reqs }).to_string());
                        }
                    }
                    "cookies" => {
                        let cookies = browser.get_cookies().await.unwrap_or_default();
                        let _ = out_tx
                            .send(json!({ "type": "cookies", "cookies": cookies }).to_string());
                    }
                    "tree" => {
                        let tree = browser.extract_tree().await.unwrap_or_default();
                        let _ = out_tx.send(json!({ "type": "tree", "tree": tree }).to_string());
                    }
                    _ => {}
                }
            }
        }
    }

    if let Some(prev) = active_task.lock().await.take() {
        prev.abort();
    }
    banner.abort();
    poller.abort();
    writer.abort();
}

async fn send_tabs(
    browser: &crate::cdp::BrowserController,
    out_tx: &mpsc::UnboundedSender<String>,
) {
    let tabs = browser.list_tabs().await.unwrap_or_default();
    let active = browser.active_tab_id().await.unwrap_or_default();
    let _ = out_tx.send(json!({ "type": "tabs", "tabs": tabs, "active": active }).to_string());
}

async fn send_tabs_and_frame(
    browser: &crate::cdp::BrowserController,
    out_tx: &mpsc::UnboundedSender<String>,
) {
    send_tabs(browser, out_tx).await;
    if let Ok(b64) = browser.screenshot_base64(false).await {
        let _ = out_tx.send(json!({ "type": "frame", "format": "png", "data": b64 }).to_string());
    }
}
