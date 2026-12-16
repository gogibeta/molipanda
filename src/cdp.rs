use anyhow::{anyhow, Context, Result};
use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::script::{MoliScript, ScriptStep};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteractiveElement {
    pub id: u32,
    pub tag: String,
    #[serde(default)]
    pub input_type: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub href: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageSnapshot {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub elements: Vec<InteractiveElement>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabInfo {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(rename = "type", default)]
    pub target_type: String,
    #[serde(rename = "webSocketDebuggerUrl", default)]
    pub ws_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CookieEntry {
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub domain: String,
    #[serde(default = "default_path")]
    pub path: String,
    #[serde(default)]
    pub expires: f64,
    #[serde(default)]
    pub secure: bool,
    #[serde(rename = "httpOnly", default)]
    pub http_only: bool,
    #[serde(rename = "sameSite", default)]
    pub same_site: Option<String>,
}

fn default_path() -> String {
    "/".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsoleEntry {
    pub level: String,
    pub source: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkEntry {
    pub request_id: String,
    pub method: String,
    pub url: String,
    pub resource_type: String,
    pub status: u16,
    pub mime_type: String,
    pub failed: bool,
    pub error_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
}

pub struct CdpSession {
    tx: mpsc::UnboundedSender<String>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>,
    next_id: AtomicU64,
    events_tx: broadcast::Sender<CdpEvent>,
    pub console_buf: Arc<Mutex<VecDeque<ConsoleEntry>>>,
    pub network_buf: Arc<Mutex<VecDeque<NetworkEntry>>>,
    pub target_id: String,
    _reader_handle: tokio::task::JoinHandle<()>,
    _writer_handle: tokio::task::JoinHandle<()>,
}

impl CdpSession {
    pub async fn connect(ws_url: &str, target_id: String) -> Result<Self> {
        let (ws_stream, _) = connect_async(ws_url)
            .await
            .with_context(|| format!("Failed to connect CDP WebSocket: {}", ws_url))?;
        let (mut write, mut read) = ws_stream.split();

        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (events_tx, _) = broadcast::channel::<CdpEvent>(128);

        let writer_handle = tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if write.send(Message::Text(msg.into())).await.is_err() {
                    break;
                }
            }
        });

        let console_buf: Arc<Mutex<VecDeque<ConsoleEntry>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(200)));
        let network_buf: Arc<Mutex<VecDeque<NetworkEntry>>> =
            Arc::new(Mutex::new(VecDeque::with_capacity(300)));

        let pending_clone = pending.clone();
        let events_clone = events_tx.clone();
        let console_clone = console_buf.clone();
        let network_clone = network_buf.clone();
        let tx_dialog = tx.clone();
        let reader_handle = tokio::spawn(async move {
            while let Some(Ok(msg)) = read.next().await {
                if let Message::Text(text) = msg {
                    if let Ok(val) = serde_json::from_str::<Value>(&text) {
                        if let Some(id) = val.get("id").and_then(|v| v.as_u64()) {
                            let mut map = pending_clone.lock().await;
                            if let Some(ch) = map.remove(&id) {
                                if let Some(err) = val.get("error") {
                                    let _ = ch.send(Err(anyhow!("CDP error: {}", err)));
                                } else {
                                    let res = val.get("result").cloned().unwrap_or(json!({}));
                                    let _ = ch.send(Ok(res));
                                }
                            }
                        } else if let Some(method) = val.get("method").and_then(|v| v.as_str()) {
                            let params = val.get("params").cloned().unwrap_or(json!({}));
                            match method {
                                "Page.javascriptDialogOpening" => {
                                    let dtype = params.get("type").and_then(|v| v.as_str()).unwrap_or("alert");
                                    let dmsg = params.get("message").and_then(|v| v.as_str()).unwrap_or("");
                                    let dismiss = json!({
                                        "id": 999999999u64,
                                        "method": "Page.handleJavaScriptDialog",
                                        "params": { "accept": false }
                                    });
                                    let _ = tx_dialog.send(dismiss.to_string());
                                    let mut cb = console_clone.lock().await;
                                    if cb.len() >= 200 { cb.pop_front(); }
                                    cb.push_back(ConsoleEntry {
                                        level: "warning".to_string(),
                                        source: "dialog".to_string(),
                                        text: format!("[dialog:{}] {}", dtype, dmsg).chars().take(500).collect(),
                                    });
                                }
                                "Runtime.consoleAPICalled" => {
                                    let level = params.get("type").and_then(|v| v.as_str()).unwrap_or("log").to_string();
                                    let text = params
                                        .get("args")
                                        .and_then(|v| v.as_array())
                                        .map(|arr| {
                                            arr.iter()
                                                .map(|a| {
                                                    a.get("value")
                                                        .map(|v| match v {
                                                            Value::String(s) => s.clone(),
                                                            other => other.to_string(),
                                                        })
                                                        .or_else(|| a.get("description").and_then(|v| v.as_str()).map(|s| s.to_string()))
                                                        .unwrap_or_default()
                                                })
                                                .filter(|s| !s.is_empty())
                                                .collect::<Vec<_>>()
                                                .join(" ")
                                        })
                                        .unwrap_or_default();
                                    let mut cb = console_clone.lock().await;
                                    if cb.len() >= 200 { cb.pop_front(); }
                                    cb.push_back(ConsoleEntry {
                                        level,
                                        source: "console".to_string(),
                                        text: text.chars().take(500).collect(),
                                    });
                                }
                                "Runtime.exceptionThrown" => {
                                    let details = &params["exceptionDetails"];
                                    let desc = details["exception"]["description"]
                                        .as_str()
                                        .or_else(|| details["text"].as_str())
                                        .unwrap_or("Uncaught exception");
                                    let mut cb = console_clone.lock().await;
                                    if cb.len() >= 200 { cb.pop_front(); }
                                    cb.push_back(ConsoleEntry {
                                        level: "error".to_string(),
                                        source: "exception".to_string(),
                                        text: desc.chars().take(500).collect(),
                                    });
                                }
                                "Log.entryAdded" => {
                                    let entry = &params["entry"];
                                    let level = entry["level"].as_str().unwrap_or("info").to_string();
                                    let text = entry["text"].as_str().unwrap_or("").to_string();
                                    if !text.is_empty() {
                                        let mut cb = console_clone.lock().await;
                                        if cb.len() >= 200 { cb.pop_front(); }
                                        cb.push_back(ConsoleEntry {
                                            level,
                                            source: "log".to_string(),
                                            text: text.chars().take(500).collect(),
                                        });
                                    }
                                }
                                "Network.requestWillBeSent" => {
                                    let rid = params["requestId"].as_str().unwrap_or("").to_string();
                                    let req = &params["request"];
                                    let url = req["url"].as_str().unwrap_or("").to_string();
                                    if !rid.is_empty() && !url.starts_with("data:") {
                                        let mut nb = network_clone.lock().await;
                                        if nb.len() >= 300 { nb.pop_front(); }
                                        nb.push_back(NetworkEntry {
                                            request_id: rid,
                                            method: req["method"].as_str().unwrap_or("GET").to_string(),
                                            url: url.chars().take(300).collect(),
                                            resource_type: params["type"].as_str().unwrap_or("Other").to_string(),
                                            status: 0,
                                            mime_type: String::new(),
                                            failed: false,
                                            error_text: String::new(),
                                        });
                                    }
                                }
                                "Network.responseReceived" => {
                                    let rid = params["requestId"].as_str().unwrap_or("");
                                    let resp = &params["response"];
                                    let status = resp["status"].as_u64().unwrap_or(0) as u16;
                                    let mime = resp["mimeType"].as_str().unwrap_or("").to_string();
                                    let mut nb = network_clone.lock().await;
                                    if let Some(entry) = nb.iter_mut().rev().find(|e| e.request_id == rid) {
                                        entry.status = status;
                                        entry.mime_type = mime;
                                    }
                                }
                                "Network.loadingFailed" => {
                                    let rid = params["requestId"].as_str().unwrap_or("");
                                    let err_txt = params["errorText"].as_str().unwrap_or("failed").to_string();
                                    let mut nb = network_clone.lock().await;
                                    if let Some(entry) = nb.iter_mut().rev().find(|e| e.request_id == rid) {
                                        entry.failed = true;
                                        entry.error_text = err_txt;
                                    }
                                }
                                _ => {}
                            }
                            let _ = events_clone.send(CdpEvent {
                                method: method.to_string(),
                                params,
                            });
                        }
                    }
                }
            }
            // Fail any pending calls on disconnect
            let mut map = pending_clone.lock().await;
            for (_, ch) in map.drain() {
                let _ = ch.send(Err(anyhow!("CDP WebSocket disconnected")));
            }
        });

        let session = Self {
            tx,
            pending,
            next_id: AtomicU64::new(1),
            events_tx,
            console_buf,
            network_buf,
            target_id,
            _reader_handle: reader_handle,
            _writer_handle: writer_handle,
        };

        // Enable core CDP domains including DevTools Console, Log, and Network
        let _ = session.send("Page.enable", json!({})).await;
        // v0.7.0: Skip Runtime.enable when MOLIPANDA_SKIP_RUNTIME_ENABLE=1 (rebrowser/patchright anti-detection mode)
        let skip_rt = std::env::var("MOLIPANDA_SKIP_RUNTIME_ENABLE")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if !skip_rt {
            let _ = session.send("Runtime.enable", json!({})).await;
        }
        let _ = session.send("Log.enable", json!({})).await;
        let _ = session
            .send(
                "Network.enable",
                json!({
                    "maxTotalBufferSize": 33554432,
                    "maxResourceBufferSize": 4194304,
                    "maxPostDataSize": 1048576
                }),
            )
            .await;
        let _ = session.send("DOM.enable", json!({})).await;

        // v0.6.0: Optional timezone override (fixes datacenter UTC leak on US/EU IPs)
        if let Ok(tz) = std::env::var("MOLIPANDA_TIMEZONE") {
            let tz = tz.trim();
            if !tz.is_empty() {
                let _ = session
                    .send("Emulation.setTimezoneOverride", json!({ "timezoneId": tz }))
                    .await;
            }
        }

        // v0.6.0: Optional tracker/analytics blocking for faster loads and lower RAM
        if std::env::var("MOLIPANDA_BLOCK_TRACKERS")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
        {
            let _ = session
                .send(
                    "Network.setBlockedURLs",
                    json!({
                        "urls": [
                            "*googletagmanager.com*",
                            "*google-analytics.com*",
                            "*doubleclick.net*",
                            "*googlesyndication.com*",
                            "*connect.facebook.net*",
                            "*hotjar.com*",
                            "*segment.io*",
                            "*mixpanel.com*",
                            "*clarity.ms*",
                            "*ads-twitter.com*",
                            "*amazon-adsystem.com*"
                        ]
                    }),
                )
                .await;
        }

        Ok(session)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CdpEvent> {
        self.events_tx.subscribe()
    }

    pub async fn send(&self, method: &str, params: Value) -> Result<Value> {
        self.send_timeout(method, params, Duration::from_secs(30)).await
    }

    pub async fn send_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (otx, orx) = oneshot::channel();
        {
            let mut map = self.pending.lock().await;
            map.insert(id, otx);
        }
        let payload = json!({
            "id": id,
            "method": method,
            "params": params,
        });
        self.tx
            .send(payload.to_string())
            .map_err(|_| anyhow!("CDP session channel closed"))?;

        match tokio::time::timeout(timeout, orx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(anyhow!("CDP response channel dropped for {}", method)),
            Err(_) => {
                let mut map = self.pending.lock().await;
                map.remove(&id);
                Err(anyhow!("CDP timeout after {:?} on {}", timeout, method))
            }
        }
    }
}

impl Drop for CdpSession {
    fn drop(&mut self) {
        self._reader_handle.abort();
        self._writer_handle.abort();
    }
}

pub struct BrowserController {
    http_base: tokio::sync::RwLock<String>,
    http: reqwest::Client,
    active_session: Mutex<Option<Arc<CdpSession>>>,
    sessions: Mutex<HashMap<String, Arc<CdpSession>>>,
    screencast_active: Mutex<bool>,
}

impl BrowserController {
    pub async fn connect(http_base: String) -> Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()?;
        let ctrl = Self {
            http_base: tokio::sync::RwLock::new(http_base.trim_end_matches('/').to_string()),
            http,
            active_session: Mutex::new(None),
            sessions: Mutex::new(HashMap::new()),
            screencast_active: Mutex::new(false),
        };
        // Attach to initial page tab
        let tabs = ctrl.list_tabs().await?;
        if let Some(first) = tabs.first() {
            ctrl.attach_tab(&first.id).await?;
        } else {
            ctrl.new_tab(Some("about:blank")).await?;
        }
        Ok(ctrl)
    }

    pub async fn http_base(&self) -> String {
        self.http_base.read().await.clone()
    }

    /// Seamlessly swap the underlying CDP backend (e.g. Tier 1 Moli <-> Tier 3 Chromium)
    /// without restarting the MCP server or dropping BrowserController references.
    pub async fn switch_backend(&self, new_http_base: String) -> Result<()> {
        let cleaned = new_http_base.trim_end_matches('/').to_string();
        *self.http_base.write().await = cleaned;
        self.sessions.lock().await.clear();
        *self.active_session.lock().await = None;
        *self.screencast_active.lock().await = false;
        let tabs = self.list_tabs().await?;
        if let Some(first) = tabs.first() {
            self.attach_tab(&first.id).await?;
        } else {
            self.new_tab(Some("about:blank")).await?;
        }
        Ok(())
    }

    pub async fn list_tabs(&self) -> Result<Vec<TabInfo>> {
        let base = self.http_base().await;
        let url = format!("{}/json/list", base);
        let tabs: Vec<TabInfo> = self
            .http
            .get(&url)
            .send()
            .await
            .context("Failed to fetch /json/list from Moli")?
            .json()
            .await
            .context("Failed to parse /json/list JSON")?;
        Ok(tabs
            .into_iter()
            .filter(|t| t.target_type == "page" || t.target_type.is_empty())
            .collect())
    }

    pub async fn active_tab_id(&self) -> Option<String> {
        self.active_session
            .lock()
            .await
            .as_ref()
            .map(|s| s.target_id.clone())
    }

    pub async fn attach_tab(&self, target_id: &str) -> Result<Arc<CdpSession>> {
        if let Some(cached) = self.sessions.lock().await.get(target_id).cloned() {
            if !cached.tx.is_closed() {
                *self.active_session.lock().await = Some(cached.clone());
                return Ok(cached);
            }
        }
        let tabs = self.list_tabs().await?;
        let tab = tabs
            .iter()
            .find(|t| t.id == target_id)
            .ok_or_else(|| anyhow!("Tab not found: {}", target_id))?;
        let ws_url = if tab.ws_url.is_empty() {
            format!(
                "{}/devtools/page/{}",
                self.http_base().await.replace("http://", "ws://"),
                tab.id
            )
        } else {
            tab.ws_url.clone()
        };
        let session = Arc::new(CdpSession::connect(&ws_url, tab.id.clone()).await?);
        self.sessions.lock().await.insert(tab.id.clone(), session.clone());
        *self.active_session.lock().await = Some(session.clone());
        Ok(session)
    }

    pub async fn active_session(&self) -> Result<Arc<CdpSession>> {
        if let Some(s) = self.active_session.lock().await.clone() {
            return Ok(s);
        }
        let tabs = self.list_tabs().await?;
        if let Some(first) = tabs.first() {
            return self.attach_tab(&first.id).await;
        }
        let endpoint = format!("{}/json/new?about%3Ablank", self.http_base().await);
        let resp = match self.http.put(&endpoint).send().await {
            Ok(r) if r.status().is_success() => r,
            _ => self.http.get(&endpoint).send().await?,
        };
        let tab: TabInfo = resp.json().await.context("Failed to parse /json/new response")?;
        self.attach_tab(&tab.id).await
    }

    pub async fn new_tab(&self, url: Option<&str>) -> Result<TabInfo> {
        let target_url = url.unwrap_or("about:blank");
        let endpoint = format!(
            "{}/json/new?{}",
            self.http_base().await,
            urlencoding::encode(target_url)
        );
        let resp = self.http.put(&endpoint).send().await;
        let resp = match resp {
            Ok(r) if r.status().is_success() => r,
            _ => self.http.get(&endpoint).send().await?,
        };
        let tab: TabInfo = resp
            .json()
            .await
            .context("Failed to parse /json/new response")?;
        self.attach_tab(&tab.id).await?;
        if target_url != "about:blank" {
            // Give initial page a moment to settle
            let _ = self.wait_document_ready(8000).await;
            if crate::solver::auto_solve_enabled() {
                let opts = crate::solver::SolveOptions::from_env();
                let _ = crate::solver::solve_if_needed(self, &opts).await;
            }
        }
        Ok(tab)
    }

    pub async fn switch_tab(&self, id_or_index: &str) -> Result<TabInfo> {
        let tabs = self.list_tabs().await?;
        let tab = if let Ok(idx) = id_or_index.parse::<usize>() {
            tabs.get(idx)
                .ok_or_else(|| anyhow!("Tab index {} out of range ({} tabs)", idx, tabs.len()))?
        } else {
            tabs.iter()
                .find(|t| !id_or_index.trim().is_empty() && (t.id == id_or_index || t.id.starts_with(id_or_index)))
                .ok_or_else(|| anyhow!("Tab '{}' not found", id_or_index))?
        };
        self.attach_tab(&tab.id).await?;
        Ok(tab.clone())
    }

    pub async fn close_tab(&self, id_or_index: Option<&str>) -> Result<String> {
        let tabs = self.list_tabs().await?;
        let target_id = match id_or_index {
            Some(spec) => {
                if let Ok(idx) = spec.parse::<usize>() {
                    tabs.get(idx)
                        .map(|t| t.id.clone())
                        .ok_or_else(|| anyhow!("Tab index {} out of range", idx))?
                } else {
                    tabs.iter()
                        .find(|t| !spec.trim().is_empty() && (t.id == spec || t.id.starts_with(spec)))
                        .map(|t| t.id.clone())
                        .ok_or_else(|| anyhow!("Tab '{}' not found", spec))?
                }
            }
            None => self
                .active_tab_id()
                .await
                .ok_or_else(|| anyhow!("No active tab to close"))?,
        };

        // v0.6.4: Use CDP Target.closeTarget first (works reliably on Chromium 156+ where
        // HTTP GET /json/close can be ignored), then fall back to HTTP PUT/GET.
        let mut closed_via_cdp = false;
        if let Ok(sess) = self.active_session().await {
            if sess
                .send("Target.closeTarget", json!({ "targetId": target_id }))
                .await
                .is_ok()
            {
                closed_via_cdp = true;
            }
        }
        self.sessions.lock().await.remove(&target_id);
        if !closed_via_cdp {
            let endpoint = format!("{}/json/close/{}", self.http_base().await, target_id);
            let put_ok = self.http.put(&endpoint).send().await.map(|r| r.status().is_success()).unwrap_or(false);
            if !put_ok {
                let _ = self.http.get(&endpoint).send().await;
            }
        }

        // If we closed the active tab, switch to another remaining tab or open a blank one
        if self.active_tab_id().await.as_deref() == Some(target_id.as_str()) {
            *self.active_session.lock().await = None;
            let remaining = self.list_tabs().await.unwrap_or_default();
            if let Some(next) = remaining.iter().find(|t| t.id != target_id) {
                let _ = self.attach_tab(&next.id).await;
            } else {
                let _ = self.new_tab(Some("about:blank")).await;
            }
        }
        Ok(target_id)
    }

    /// v0.7.0: Atomically tear down the previous origin's Tier 3 Chromium renderer,
    /// ServiceWorkers, and V8 heap by creating a fresh isolated BrowserContext via the
    /// browser-level CDP WebSocket (`/json/version`), opening a blank target in it, and
    /// disposing all prior BrowserContexts + closing all prior page targets.
    pub async fn recycle_browser_context(&self) -> Result<()> {
        let base = self.http_base().await;
        let ver: Value = self
            .http
            .get(format!("{}/json/version", base))
            .send()
            .await?
            .json()
            .await?;
        let browser_ws = ver
            .get("webSocketDebuggerUrl")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("No webSocketDebuggerUrl in /json/version"))?;

        let browser_sess = CdpSession::connect(browser_ws, "__browser__".to_string()).await?;
        let old_ctxs: Vec<String> = browser_sess
            .send("Target.getBrowserContexts", json!({}))
            .await
            .ok()
            .and_then(|v| v.get("browserContextIds").cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let old_tabs = self.list_tabs().await.unwrap_or_default();

        // Create a fresh isolated BrowserContext and a clean blank page inside it
        let created = browser_sess
            .send("Target.createBrowserContext", json!({ "disposeOnDetach": false }))
            .await?;
        let new_ctx_id = created
            .get("browserContextId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Missing browserContextId"))?
            .to_string();

        let new_tgt = browser_sess
            .send(
                "Target.createTarget",
                json!({ "url": "about:blank", "browserContextId": new_ctx_id }),
            )
            .await?;
        let new_target_id = new_tgt
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow!("Missing targetId"))?
            .to_string();

        // Attach to the fresh blank tab first so active_session is valid
        self.sessions.lock().await.clear();
        *self.active_session.lock().await = None;
        self.attach_tab(&new_target_id).await?;

        // Dispose all previous isolated contexts (atomically kills their renderers + SWs)
        for ctx in old_ctxs {
            if ctx != new_ctx_id {
                let _ = browser_sess
                    .send("Target.disposeBrowserContext", json!({ "browserContextId": ctx }))
                    .await;
            }
        }
        // Close any lingering default-context page / worker targets
        for tab in old_tabs {
            if tab.id != new_target_id {
                let _ = browser_sess
                    .send("Target.closeTarget", json!({ "targetId": tab.id }))
                    .await;
            }
        }
        if let Ok(tgts) = browser_sess.send("Target.getTargets", json!({})).await {
            if let Some(infos) = tgts.get("targetInfos").and_then(|v| v.as_array()) {
                for info in infos {
                    let tid = info.get("targetId").and_then(|v| v.as_str()).unwrap_or("");
                    let ttype = info.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    let tctx = info.get("browserContextId").and_then(|v| v.as_str()).unwrap_or("");
                    if !tid.is_empty()
                        && tid != new_target_id
                        && tctx != new_ctx_id
                        && matches!(ttype, "page" | "service_worker" | "shared_worker")
                    {
                        let _ = browser_sess
                            .send("Target.closeTarget", json!({ "targetId": tid }))
                            .await;
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn goto(&self, url: &str) -> Result<Value> {
        let normalized = if url.contains("://") || url.starts_with("about:") || url.starts_with("data:") {
            url.to_string()
        } else {
            format!("https://{}", url)
        };
        let session = self.active_session().await?;
        let mut rx = session.subscribe();
        let res = session
            .send("Page.navigate", json!({ "url": normalized }))
            .await?;

        // v0.6.0: Configurable wait_until (default: domcontentloaded, matching Playwright/CloakBrowser)
        let wait_until = std::env::var("MOLIPANDA_WAIT_UNTIL")
            .unwrap_or_else(|_| "domcontentloaded".to_string())
            .trim()
            .to_lowercase();

        if wait_until != "commit" {
            let is_dcl = wait_until == "domcontentloaded" || wait_until == "dcl";
            let timeout_secs = if is_dcl { 8 } else { 12 };
            let poll_ms = if is_dcl { 50 } else { 100 };
            let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
            loop {
                let rem = deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem.is_zero() {
                    break;
                }
                match tokio::time::timeout(rem.min(Duration::from_millis(poll_ms)), rx.recv()).await {
                    Ok(Ok(ev))
                        if ev.method == "Page.loadEventFired"
                            || (is_dcl && ev.method == "Page.domContentEventFired") =>
                    {
                        break;
                    }
                    Ok(Ok(_)) => continue,
                    _ => {
                        if let Ok(state) = self.eval("document.readyState").await {
                            let s = state.as_str().unwrap_or("");
                            if s == "complete" || (is_dcl && s == "interactive") {
                                break;
                            }
                        }
                    }
                }
            }
            if wait_until == "networkidle" {
                tokio::time::sleep(Duration::from_millis(400)).await;
            } else if !is_dcl {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        // A challenge is only worth answering when a page was actually opened.
        // This is a no-op on ordinary pages (one cheap probe).
        if crate::solver::auto_solve_enabled() {
            let opts = crate::solver::SolveOptions::from_env();
            let _ = crate::solver::solve_if_needed(self, &opts).await;
        }
        Ok(res)
    }

    pub async fn wait_document_ready(&self, timeout_ms: u64) -> Result<()> {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        while tokio::time::Instant::now() < deadline {
            if let Ok(state) = self.eval("document.readyState").await {
                if state.as_str() == Some("complete") || state.as_str() == Some("interactive") {
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        Ok(())
    }

    pub async fn back(&self) -> Result<()> {
        let _ = self.eval("window.history.back()").await?;
        tokio::time::sleep(Duration::from_millis(400)).await;
        Ok(())
    }

    pub async fn forward(&self) -> Result<()> {
        let _ = self.eval("window.history.forward()").await?;
        tokio::time::sleep(Duration::from_millis(400)).await;
        Ok(())
    }

    /// Reload without invoking the solver. Used by solver backends that are
    /// themselves called from the navigation solve path.
    /// Present the same User-Agent the solver's `cf_clearance` was issued to.
    /// Cloudflare binds clearance cookies to the browser identity.
    pub async fn set_user_agent_override(&self, ua: &str, platform: &str) -> Result<()> {
        let session = self.active_session().await?;
        let _ = session
            .send(
                "Network.setUserAgentOverride",
                json!({"userAgent": ua, "platform": platform, "acceptLanguage": "en-US,en;q=0.9"}),
            )
            .await?;
        Ok(())
    }

    pub async fn reload_plain(&self, ignore_cache: bool) -> Result<()> {
        let session = self.active_session().await?;
        let _ = session
            .send("Page.reload", json!({ "ignoreCache": ignore_cache }))
            .await?;
        let _ = self.wait_document_ready(8000).await;
        Ok(())
    }

    pub async fn reload(&self) -> Result<()> {
        let session = self.active_session().await?;
        let _ = session.send("Page.reload", json!({})).await?;
        let _ = self.wait_document_ready(8000).await;
        if crate::solver::auto_solve_enabled() {
            let opts = crate::solver::SolveOptions::from_env();
            let _ = crate::solver::solve_if_needed(self, &opts).await;
        }
        Ok(())
    }

    pub async fn eval(&self, expression: &str) -> Result<Value> {
        let session = self.active_session().await?;
        let res = session
            .send(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
            )
            .await?;
        if let Some(exc) = res.get("exceptionDetails") {
            return Err(anyhow!("JS exception: {}", exc));
        }
        Ok(res
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// Resolve `@12` or `[12]` semantic ref into `[data-mp-id="12"]`, or keep CSS selector as-is.
    fn parse_mp_ref_id(target: &str) -> Option<&str> {
        let mut t = target.trim();
        if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
            t = &t[1..t.len() - 1];
        }
        if let Some(rest) = t.strip_prefix('@') {
            let digits = rest.strip_prefix('e').or_else(|| rest.strip_prefix('E')).unwrap_or(rest);
            if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                return Some(digits);
            }
        }
        if let Some(rest) = t.strip_prefix('e').or_else(|| t.strip_prefix('E')) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                return Some(rest);
            }
        }
        // Bare numeric inside brackets like [1]
        if target.trim().starts_with('[')
            && target.trim().ends_with(']')
            && !t.is_empty()
            && t.chars().all(|c| c.is_ascii_digit())
        {
            return Some(t);
        }
        None
    }

    fn resolve_selector(target: &str) -> String {
        if let Some(id) = Self::parse_mp_ref_id(target) {
            return format!(r#"[data-mp-id="{}"]"#, id);
        }
        target.trim().to_string()
    }

    fn is_mp_ref(target: &str) -> bool {
        Self::parse_mp_ref_id(target).is_some()
    }

    async fn ensure_mp_ids_if_needed(&self, target: &str) {
        if Self::is_mp_ref(target) {
            let has_any = self
                .eval("Boolean(document.querySelector('[data-mp-id]'))")
                .await
                .ok()
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if !has_any {
                let _ = self.extract_tree().await;
            }
        }
    }

    pub async fn click(&self, target: &str) -> Result<Value> {
        self.ensure_mp_ids_if_needed(target).await;
        let sel = Self::resolve_selector(target);
        let sel_json = serde_json::to_string(&sel)?;
        let js = format!(
            r#"(() => {{
                function queryDeep(root, s) {{
                    const direct = root.querySelector(s);
                    if (direct) return direct;
                    const all = root.querySelectorAll('*');
                    for (const node of all) {{
                        if (node.shadowRoot) {{
                            const f = queryDeep(node.shadowRoot, s);
                            if (f) return f;
                        }}
                        if (node.tagName === 'IFRAME') {{
                            try {{
                                if (node.contentDocument) {{
                                    const f = queryDeep(node.contentDocument, s);
                                    if (f) return f;
                                }}
                            }} catch (_) {{}}
                        }}
                    }}
                    return null;
                }}
                const el = queryDeep(document, {sel});
                if (!el) return {{ ok: false, error: "Element not found: " + {sel} }};
                try {{ el.scrollIntoView({{ block: 'center', inline: 'center' }}); }} catch (_) {{}}
                const rect = el.getBoundingClientRect ? el.getBoundingClientRect() : null;
                const x = rect ? rect.left + rect.width / 2 : 0;
                const y = rect ? rect.top + rect.height / 2 : 0;
                const visible = Boolean(rect && rect.width > 0 && rect.height > 0 && x > 0 && y > 0 && x < window.innerWidth && y < window.innerHeight);
                if (!visible) {{
                    try {{ el.focus(); }} catch (_) {{}}
                    el.click();
                }}
                return {{
                    ok: true,
                    trusted_pending: visible,
                    tag: el.tagName,
                    text: (el.innerText || el.value || '').trim().slice(0, 80),
                    x,
                    y
                }};
            }})()"#,
            sel = sel_json
        );
        let mut val = self.eval(&js).await?;
        if val.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Err(anyhow!(
                "{}",
                val.get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Click failed")
            ));
        }
        // Dispatch native CDP Input.dispatchMouseEvent (isTrusted: true) when element has valid viewport box
        if val.get("trusted_pending").and_then(|v| v.as_bool()) == Some(true) {
            let x = val.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let y = val.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0);
            if self.mouse_click(x, y, "left").await.is_ok() {
                if let Some(obj) = val.as_object_mut() {
                    obj.insert("trusted".to_string(), json!(true));
                    obj.remove("trusted_pending");
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        Ok(val)
    }

    pub async fn fill(&self, target: &str, value: &str) -> Result<Value> {
        self.ensure_mp_ids_if_needed(target).await;
        let sel = Self::resolve_selector(target);
        let sel_json = serde_json::to_string(&sel)?;
        let val_json = serde_json::to_string(value)?;
        let js = format!(
            r#"(() => {{
                const el = document.querySelector({sel});
                if (!el) return {{ ok: false, error: "Element not found: " + {sel} }};
                try {{ el.scrollIntoView({{ block: 'center' }}); }} catch (_) {{}}
                try {{ el.focus(); }} catch (_) {{}}
                const proto = el.tagName === 'TEXTAREA'
                    ? window.HTMLTextAreaElement.prototype
                    : window.HTMLInputElement.prototype;
                const desc = Object.getOwnPropertyDescriptor(proto, 'value');
                if (desc && desc.set) {{
                    desc.set.call(el, {val});
                }} else if (el.isContentEditable) {{
                    el.innerText = {val};
                }} else {{
                    el.value = {val};
                }}
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                return {{ ok: true, tag: el.tagName, name: el.name || el.id || '' }};
            }})()"#,
            sel = sel_json,
            val = val_json
        );
        let res = self.eval(&js).await?;
        if res.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            return Err(anyhow!(
                "{}",
                res.get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Fill failed")
            ));
        }
        Ok(res)
    }

    pub async fn type_text(&self, text: &str) -> Result<()> {
        let session = self.active_session().await?;
        if session
            .send("Input.insertText", json!({ "text": text }))
            .await
            .is_ok()
        {
            return Ok(());
        }
        // Fast JS fallback for long strings (> 64 chars) to avoid thousands of CDP roundtrips
        if text.chars().count() > 64 {
            let escaped = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
            let js = format!(r#"(() => {{
                const el = document.activeElement;
                const txt = {};
                if (!el) return false;
                if (typeof el.value === 'string') {{
                    const s = el.selectionStart ?? el.value.length;
                    const e = el.selectionEnd ?? el.value.length;
                    el.value = el.value.slice(0, s) + txt + el.value.slice(e);
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                    return true;
                }}
                if (el.isContentEditable) {{
                    document.execCommand('insertText', false, txt);
                    return true;
                }}
                return false;
            }})()"#, escaped);
            let _ = self.eval(&js).await;
            return Ok(());
        }
        // Fallback: dispatch char events for short strings
        for ch in text.chars() {
            let s = ch.to_string();
            let _ = session
                .send(
                    "Input.dispatchKeyEvent",
                    json!({ "type": "keyDown", "text": s, "key": s }),
                )
                .await;
            let _ = session
                .send(
                    "Input.dispatchKeyEvent",
                    json!({ "type": "keyUp", "key": s }),
                )
                .await;
        }
        Ok(())
    }

    pub async fn press_key(&self, key: &str) -> Result<()> {
        let session = self.active_session().await?;
        let (k, code, vk, text) = match key.to_lowercase().as_str() {
            "enter" | "return" => ("Enter", "Enter", 13, Some("\r")),
            "tab" => ("Tab", "Tab", 9, None),
            "escape" | "esc" => ("Escape", "Escape", 27, None),
            "backspace" => ("Backspace", "Backspace", 8, None),
            "delete" => ("Delete", "Delete", 46, None),
            "arrowup" | "up" => ("ArrowUp", "ArrowUp", 38, None),
            "arrowdown" | "down" => ("ArrowDown", "ArrowDown", 40, None),
            "arrowleft" | "left" => ("ArrowLeft", "ArrowLeft", 37, None),
            "arrowright" | "right" => ("ArrowRight", "ArrowRight", 39, None),
            "space" | " " => (" ", "Space", 32, Some(" ")),
            _ => (key, key, 0, if key.len() == 1 { Some(key) } else { None }),
        };
        let mut down = json!({
            "type": "keyDown",
            "key": k,
            "code": code,
            "windowsVirtualKeyCode": vk,
            "nativeVirtualKeyCode": vk,
        });
        if let Some(t) = text {
            down["text"] = json!(t);
        }
        let _ = session.send("Input.dispatchKeyEvent", down).await;
        let _ = session
            .send(
                "Input.dispatchKeyEvent",
                json!({
                    "type": "keyUp",
                    "key": k,
                    "code": code,
                    "windowsVirtualKeyCode": vk,
                    "nativeVirtualKeyCode": vk,
                }),
            )
            .await;

        // If Enter was pressed on a form input, also ensure form submit fires if needed
        if k == "Enter" {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        Ok(())
    }

    pub async fn mouse_click(&self, x: f64, y: f64, button: &str) -> Result<()> {
        let session = self.active_session().await?;
        // Moli's CDP input endpoints take integer viewport pixels.
        let x = x.round();
        let y = y.round();
        let btn = match button {
            "right" => "right",
            "middle" => "middle",
            _ => "left",
        };
        let _ = session
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": x, "y": y }),
            )
            .await;
        let _ = session
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mousePressed", "x": x, "y": y, "button": btn, "clickCount": 1 }),
            )
            .await;
        let _ = session
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseReleased", "x": x, "y": y, "button": btn, "clickCount": 1 }),
            )
            .await;
        Ok(())
    }

    pub async fn mouse_wheel(&self, x: f64, y: f64, dx: f64, dy: f64) -> Result<()> {
        let session = self.active_session().await?;
        let res = session
            .send(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy }),
            )
            .await;
        if res.is_err() {
            let _ = self
                .eval(&format!("window.scrollBy({}, {})", dx, dy))
                .await;
        }
        Ok(())
    }

    pub async fn scroll(&self, dx: f64, dy: f64) -> Result<()> {
        let _ = self
            .eval(&format!("window.scrollBy({}, {})", dx, dy))
            .await?;
        Ok(())
    }

    pub async fn wait_for_selector(&self, selector: &str, timeout_ms: u64) -> Result<bool> {
        let sel = Self::resolve_selector(selector);
        let sel_json = serde_json::to_string(&sel)?;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        while tokio::time::Instant::now() < deadline {
            let found = self
                .eval(&format!("Boolean(document.querySelector({}))", sel_json))
                .await
                .unwrap_or(Value::Bool(false));
            if found.as_bool() == Some(true) {
                return Ok(true);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        Ok(false)
    }

    /// Labels interactive elements with `data-mp-id="1..N"` and returns a compact AI-ready tree.
    pub async fn extract_tree(&self) -> Result<String> {
        let js = r#"(() => {
            const title = document.title || '';
            const url = location.href || '';
            // Clear previous labels
            document.querySelectorAll('[data-mp-id]').forEach(el => el.removeAttribute('data-mp-id'));
            const selectors = 'a[href], button, input, textarea, select, [role="button"], [role="link"], [role="textbox"], [onclick], [contenteditable="true"]';
            const els = [];
            function walkRoot(root) {
                if (!root) return;
                try {
                    root.querySelectorAll(selectors).forEach(e => els.push(e));
                    root.querySelectorAll('*').forEach(node => {
                        if (node.shadowRoot) walkRoot(node.shadowRoot);
                        if (node.tagName === 'IFRAME') {
                            try { if (node.contentDocument) walkRoot(node.contentDocument); } catch (_) {}
                        }
                    });
                } catch (_) {}
            }
            walkRoot(document);
            const items = [];
            let id = 1;
            for (const el of els) {
                if (id > 150) break;
                const style = window.getComputedStyle ? window.getComputedStyle(el) : null;
                if (style && (style.display === 'none' || style.visibility === 'hidden')) continue;
                el.setAttribute('data-mp-id', String(id));
                const tag = el.tagName.toLowerCase();
                const type = el.getAttribute('type') || '';
                const name = el.getAttribute('name') || '';
                const placeholder = el.getAttribute('placeholder') || '';
                const aria = el.getAttribute('aria-label') || '';
                const href = tag === 'a' ? (el.getAttribute('href') || '').slice(0, 80) : '';
                const val = (tag === 'input' || tag === 'textarea' || tag === 'select')
                    ? (type === 'password' ? (el.value ? '***' : '') : String(el.value || '').slice(0, 40))
                    : '';
                const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 70);
                let desc = `[@${id}] <${tag}`;
                if (type) desc += ` type=${type}`;
                if (name) desc += ` name=${name}`;
                if (placeholder) desc += ` placeholder="${placeholder}"`;
                if (aria) desc += ` aria="${aria}"`;
                desc += '>';
                if (text) desc += ` "${text}"`;
                if (val) desc += ` value="${val}"`;
                if (href) desc += ` -> ${href}`;
                items.push(`${desc} [e${id}]`);
                id++;
            }
            const bodyText = (document.body ? (document.body.innerText || document.body.textContent || '') : '')
                .replace(/\s+/g, ' ')
                .trim()
                .slice(0, 2000);
            return `Title: ${title}\nURL: ${url}\n\nInteractive Elements (${items.length}):\n${items.join('\n')}\n\nPage Text Snippet:\n${bodyText}`;
        })()"#;
        let val = self.eval(js).await?;
        Ok(val.as_str().unwrap_or("").to_string())
    }

    pub async fn extract_snapshot(&self) -> Result<PageSnapshot> {
        let js = r#"(() => {
            const title = document.title || '';
            const url = location.href || '';
            document.querySelectorAll('[data-mp-id]').forEach(el => el.removeAttribute('data-mp-id'));
            const selectors = 'a[href], button, input, textarea, select, [role="button"], [role="link"], [role="textbox"], [onclick], [contenteditable="true"]';
            const els = [];
            function walkRoot(root) {
                if (!root) return;
                try {
                    root.querySelectorAll(selectors).forEach(e => els.push(e));
                    root.querySelectorAll('*').forEach(node => {
                        if (node.shadowRoot) walkRoot(node.shadowRoot);
                        if (node.tagName === 'IFRAME') {
                            try { if (node.contentDocument) walkRoot(node.contentDocument); } catch (_) {}
                        }
                    });
                } catch (_) {}
            }
            walkRoot(document);
            const elements = [];
            let id = 1;
            for (const el of els) {
                if (id > 60) break;
                const style = window.getComputedStyle ? window.getComputedStyle(el) : null;
                if (style && (style.display === 'none' || style.visibility === 'hidden')) continue;
                el.setAttribute('data-mp-id', String(id));
                const tag = el.tagName.toLowerCase();
                const input_type = el.getAttribute('type') || '';
                const name = el.getAttribute('name') || el.getAttribute('id') || '';
                const placeholder = el.getAttribute('placeholder') || el.getAttribute('aria-label') || '';
                const href = tag === 'a' ? (el.getAttribute('href') || '').slice(0, 80) : '';
                const value = (tag === 'input' || tag === 'textarea' || tag === 'select')
                    ? (input_type === 'password' ? (el.value ? '***' : '') : String(el.value || '').slice(0, 40))
                    : '';
                const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 70);
                elements.push({ id, tag, input_type, name, placeholder, text, href, value });
                id++;
            }
            const snippet = (document.body ? (document.body.innerText || document.body.textContent || '') : '')
                .replace(/\s+/g, ' ')
                .trim()
                .slice(0, 1800);
            return { title, url, snippet, elements };
        })()"#;
        let val = self.eval(js).await?;
        let snap: PageSnapshot = serde_json::from_value(val)
            .context("Failed to parse PageSnapshot JSON")?;
        Ok(snap)
    }

    pub async fn detect_challenge(&self) -> Result<Value> {
        let js = r#"(() => {
            const title = (document.title || '').trim();
            const url = location.href || '';
            const body = (document.body ? (document.body.innerText || document.body.textContent || '') : '').slice(0, 4000);
            const lowTitle = title.toLowerCase();
            const lowBody = body.toLowerCase();
            const wall = /just a moment|attention required|checking your browser|security check/.test(lowTitle)
                || /verify you are human|checking your browser|performing security verification|enable javascript and cookies to continue/.test(lowBody);
            // Script tags, hidden inputs and background badges can outlive a challenge.
            // They are useful diagnostics but should not pause an ordinary page.
            const visible = (selector) => Array.from(document.querySelectorAll(selector)).some(el => {
                const rect = el.getBoundingClientRect();
                const style = window.getComputedStyle ? window.getComputedStyle(el) : el.style;
                return rect.width > 0 && rect.height > 0 && style.visibility !== 'hidden'
                    && style.display !== 'none' && style.opacity !== '0' && !(el.closest && el.closest('[hidden]'));
            });
            const tsInput = document.querySelector('input[name="cf-turnstile-response"], textarea[name="cf-turnstile-response"]');
            const tsToken = tsInput ? String(tsInput.value || '') : '';
            const ts = '.cf-turnstile, iframe[src*="challenges.cloudflare.com"]';
            const recaptcha = '.g-recaptcha:not([data-size="invisible"]), iframe[src*="/recaptcha/"]:not([src*="size=invisible"])';
            const hcaptcha = '.h-captcha:not([data-size="invisible"]), iframe[src*="hcaptcha.com"]';
            const hasTsWidget = Boolean(tsInput || document.querySelector(ts));
            // A completed widget keeps rendering. A long response token means the
            // challenge is answered, so it is not a reason to pause the agent.
            const solvedInput = Array.from(document.querySelectorAll(
                'input[name="h-captcha-response"], textarea[name="h-captcha-response"], ' +
                'textarea[name="g-recaptcha-response"], input[name="g-recaptcha-response"]'
            )).map(el => String(el.value || '')).find(v => v.length >= 40 && !v.includes('DUMMY'));
            const answered = !wall && (
                (tsToken.length >= 40 && !tsToken.includes('DUMMY')) || !!solvedInput
            );
            const ready = document.readyState === 'complete' && !!document.body
                && (body.trim().length > 0 || !!document.querySelector('main, input:not([type=hidden]), button, a[href], canvas, img'));

            let vendor = null;
            let challenge_type = null;
            let requires_human = true;
            if (url.includes('/sorry/') || lowBody.includes('unusual traffic from your computer network')) {
                vendor = 'google';
                challenge_type = 'google_sorry';
            } else if (visible('iframe[src*="captcha-delivery.com"]')) {
                vendor = 'datadome';
                challenge_type = 'interstitial';
            } else if (lowBody.includes('press & hold') || visible('#px-captcha')) {
                vendor = 'perimeterx';
                challenge_type = 'press_and_hold';
            } else if (lowTitle.startsWith('access denied') || lowBody.trim().startsWith('access denied')) {
                vendor = (lowBody.includes('akamai') || document.querySelector('script[src*="akamai"]')) ? 'akamai' : 'unknown';
                challenge_type = 'waf_block';
            } else if (visible(hcaptcha)) {
                vendor = 'hcaptcha';
                challenge_type = 'hcaptcha';
            } else if (visible(recaptcha)) {
                vendor = 'google';
                challenge_type = 'recaptcha';
            } else if (wall || visible(ts)) {
                vendor = 'cloudflare';
                challenge_type = wall ? 'interstitial' : 'turnstile';
            } else {
                requires_human = false;
                if (hasTsWidget || document.querySelector('script[src*="challenges.cloudflare.com/turnstile"]')) {
                    vendor = 'cloudflare';
                    challenge_type = 'turnstile';
                } else if (document.querySelector('script[src*="hcaptcha.com"]')) {
                    vendor = 'hcaptcha';
                    challenge_type = 'hcaptcha';
                } else if (document.querySelector('script[src*="recaptcha/api.js"]')) {
                    vendor = 'google';
                    challenge_type = 'recaptcha';
                }
            }

            if (answered) requires_human = false;
            return {
                detected: vendor !== null,
                requires_human,
                page_ready: ready,
                vendor,
                challenge_type,
                turnstile_widget: hasTsWidget,
                turnstile_token_present: tsToken.length > 0,
                turnstile_token_len: tsToken.length,
                title,
                url,
                snippet: body.replace(/\s+/g, ' ').trim().slice(0, 300)
            };
        })()"#;
        self.eval(js).await
    }

    pub async fn fast_page_data(&self, max_chars: usize) -> Result<Value> {
        let cap = max_chars.clamp(500, 32000);
        let js = format!(r#"(() => {{
            const title = document.title || '';
            const url = location.href || '';
            document.querySelectorAll('[data-mp-id]').forEach(el => el.removeAttribute('data-mp-id'));
            const selectors = 'a[href], button, input, textarea, select, [role="button"], [role="link"], [role="textbox"]';
            const els = [];
            function walkRoot(root) {{
                if (!root) return;
                try {{
                    root.querySelectorAll(selectors).forEach(e => els.push(e));
                    root.querySelectorAll('*').forEach(node => {{
                        if (node.shadowRoot) walkRoot(node.shadowRoot);
                        if (node.tagName === 'IFRAME') {{
                            try {{ if (node.contentDocument) walkRoot(node.contentDocument); }} catch (_) {{}}
                        }}
                    }});
                }} catch (_) {{}}
            }}
            walkRoot(document);
            const items = [];
            let id = 1;
            for (const el of els) {{
                if (id > 50) break;
                const st = window.getComputedStyle ? window.getComputedStyle(el) : null;
                if (st && (st.display === 'none' || st.visibility === 'hidden')) continue;
                el.setAttribute('data-mp-id', String(id));
                const tag = el.tagName.toLowerCase();
                const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 60);
                const href = tag === 'a' ? (el.getAttribute('href') || '').slice(0, 80) : '';
                const name = el.getAttribute('name') || el.getAttribute('placeholder') || '';
                items.push(`[@${{id}}] <${{tag}}${{name ? ' ' + name : ''}}>${{text ? ' "' + text + '"' : ''}}${{href ? ' -> ' + href : ''}}`);
                id++;
            }}
            const fullText = (document.body ? (document.body.innerText || document.body.textContent || '') : '')
                .replace(/\s+/g, ' ').trim();
            const low = (title + ' ' + fullText.slice(0, 1200)).toLowerCase();
            const challenge = low.includes('just a moment') || low.includes('unusual traffic') || low.includes('verify you are human') || Boolean(document.querySelector('.cf-turnstile, .g-recaptcha, .h-captcha'));
            return {{
                title,
                url,
                challenge_detected: challenge,
                visible_text_len: fullText.length,
                bounded_text: fullText.slice(0, {cap}),
                elements_count: items.length,
                interactive_tree: items.join('\n')
            }};
        }})()"#, cap = cap);
        self.eval(&js).await
    }

    pub async fn console_logs(&self, level_filter: Option<&str>, limit: usize) -> Result<Vec<ConsoleEntry>> {
        let session = self.active_session().await?;
        let buf = session.console_buf.lock().await;
        let filt = level_filter.map(|s| s.to_lowercase());
        let mut out: Vec<ConsoleEntry> = buf
            .iter()
            .filter(|e| match filt.as_deref() {
                None | Some("all") | Some("") => true,
                Some(f) => e.level.to_lowercase() == f,
            })
            .cloned()
            .collect();
        if out.len() > limit {
            out = out.split_off(out.len() - limit);
        }
        Ok(out)
    }

    pub async fn network_log(&self, url_or_type_filter: Option<&str>, limit: usize) -> Result<Vec<NetworkEntry>> {
        let session = self.active_session().await?;
        let mut combined: Vec<NetworkEntry> = session.network_buf.lock().await.iter().cloned().collect();
        // Merge invisible Symbol-keyed fetch/XHR observer + PerformanceResourceTiming entries
        if let Ok(val) = self.eval(r#"(() => {
            const out = [];
            const seen = new Set();
            const sym = window[Symbol.for('__mp_net')];
            if (Array.isArray(sym)) {
                for (const e of sym) {
                    const absUrl = (() => { try { return new URL(e.url, location.href).href; } catch (_) { return e.url; } })();
                    seen.add(absUrl);
                    out.push({
                        request_id: String(e.request_id || ''),
                        method: String(e.method || 'GET'),
                        url: absUrl.slice(0, 300),
                        resource_type: String(e.resource_type || 'Fetch'),
                        status: Number(e.status || 0),
                        mime_type: String(e.mime_type || ''),
                        failed: Boolean(e.failed),
                        error_text: String(e.error_text || '')
                    });
                }
            }
            if (performance && performance.getEntriesByType) {
                let idx = 1;
                for (const r of performance.getEntriesByType('resource')) {
                    const u = String(r.name || '');
                    if (!u || seen.has(u) || u.startsWith('data:')) continue;
                    out.push({
                        request_id: 'res_' + (idx++),
                        method: 'GET',
                        url: u.slice(0, 300),
                        resource_type: String(r.initiatorType || 'resource'),
                        status: Number(r.responseStatus || 200),
                        mime_type: '',
                        failed: false,
                        error_text: ''
                    });
                }
            }
            return out;
        })()"#).await {
            if let Ok(extra) = serde_json::from_value::<Vec<NetworkEntry>>(val) {
                // v0.7.0: Only emit PerformanceResourceTiming res_* fallback entries when CDP
                // Network has captured nothing; avoids un-fetchable res_* noise on real pages.
                let has_cdp = !combined.is_empty();
                let mut seen_urls: std::collections::HashSet<String> =
                    combined.iter().map(|e| e.url.clone()).collect();
                for entry in extra {
                    if entry.request_id.starts_with("res_") && (has_cdp || seen_urls.contains(&entry.url)) {
                        continue;
                    }
                    seen_urls.insert(entry.url.clone());
                    combined.push(entry);
                }
            }
        }
        let filt = url_or_type_filter.map(|s| s.to_lowercase());
        let mut out: Vec<NetworkEntry> = combined
            .into_iter()
            .filter(|e| match filt.as_deref() {
                None | Some("") | Some("all") => true,
                Some("api") => {
                    let rt = e.resource_type.to_lowercase();
                    rt == "fetch" || rt == "xhr" || rt == "xmlhttprequest" || e.request_id.starts_with("mp_")
                }
                Some("error") | Some("errors") | Some("failed") => e.failed || e.status >= 400,
                Some(f) => {
                    e.url.to_lowercase().contains(f)
                        || e.resource_type.to_lowercase().contains(f)
                        || e.mime_type.to_lowercase().contains(f)
                        || e.status.to_string() == f
                }
            })
            .collect();
        if out.len() > limit {
            out = out.split_off(out.len() - limit);
        }
        Ok(out)
    }

    pub async fn network_body(&self, request_id: &str, max_chars: usize) -> Result<Value> {
        let cap = max_chars.clamp(256, 64000);
        // v0.6.4: ResourceTiming-only res_* entries have no CDP response buffer
        if request_id.starts_with("res_") {
            return Ok(json!({
                "request_id": request_id,
                "unavailable": true,
                "base64Encoded": false,
                "total_len": 0,
                "truncated": false,
                "body": "",
                "reason": "ResourceTiming-only entry has no buffered CDP response body; use a CDP request_id or enable MOLIPANDA_NET_TAP=1"
            }));
        }
        // Check Symbol-keyed fetch/XHR buffer first for mp_* request IDs
        if request_id.starts_with("mp_") {
            let rid_json = serde_json::to_string(request_id)?;
            let js = format!(
                r#"(() => {{
                    const sym = window[Symbol.for('__mp_net')];
                    if (!Array.isArray(sym)) return null;
                    const found = sym.find(e => e.request_id === {rid});
                    return found ? String(found.body || '') : null;
                }})()"#,
                rid = rid_json
            );
            if let Ok(Value::String(body)) = self.eval(&js).await {
                let truncated = body.len() > cap;
                return Ok(json!({
                    "request_id": request_id,
                    "base64Encoded": false,
                    "total_len": body.len(),
                    "truncated": truncated,
                    "body": body.chars().take(cap).collect::<String>()
                }));
            }
        }
        let session = self.active_session().await?;
        match session
            .send("Network.getResponseBody", json!({ "requestId": request_id }))
            .await
        {
            Ok(res) => {
                let body = res.get("body").and_then(|v| v.as_str()).unwrap_or("");
                let is_b64 = res.get("base64Encoded").and_then(|v| v.as_bool()).unwrap_or(false);
                let truncated = body.len() > cap;
                Ok(json!({
                    "request_id": request_id,
                    "base64Encoded": is_b64,
                    "total_len": body.len(),
                    "truncated": truncated,
                    "body": body.chars().take(cap).collect::<String>()
                }))
            }
            Err(cdp_err) => {
                // Fallback: look up matching URL in JS Symbol.for('__mp_net') ring buffer
                let target_url = {
                    let nb = session.network_buf.lock().await;
                    nb.iter()
                        .rev()
                        .find(|e| e.request_id == request_id)
                        .map(|e| e.url.clone())
                };
                if let Some(url) = target_url {
                    let url_json = serde_json::to_string(&url)?;
                    let js = format!(
                        r#"(() => {{
                            const sym = window[Symbol.for('__mp_net')];
                            if (!Array.isArray(sym)) return null;
                            const found = [...sym].reverse().find(e => e.url === {u} || (e.url && {u}.includes(e.url)));
                            return found ? String(found.body || '') : null;
                        }})()"#,
                        u = url_json
                    );
                    if let Ok(Value::String(body)) = self.eval(&js).await {
                        let truncated = body.len() > cap;
                        return Ok(json!({
                            "request_id": request_id,
                            "base64Encoded": false,
                            "source": "js_ring_buffer_fallback",
                            "total_len": body.len(),
                            "truncated": truncated,
                            "body": body.chars().take(cap).collect::<String>()
                        }));
                    }
                }
                let err_s = cdp_err.to_string();
                if err_s.contains("-32000") || err_s.contains("No resource with given identifier") || err_s.contains("No data found") {
                    Ok(json!({
                        "request_id": request_id,
                        "unavailable": true,
                        "base64Encoded": false,
                        "total_len": 0,
                        "truncated": false,
                        "body": "",
                        "reason": "Response body evicted or not buffered by CDP (blob/redirect/stale request)"
                    }))
                } else {
                    Err(cdp_err)
                }
            }
        }
    }

    /// v0.7.1: Context.dev-style Network Responses API capture.
    /// Captures background JSON/XHR/Fetch API responses matching optional `*` wildcard URL patterns
    /// (or all JSON/API responses if `url_patterns` is empty) and returns them with parsed JSON.
    pub async fn network_responses(
        &self,
        url_patterns: &[String],
        limit: usize,
        max_body_chars: usize,
        parse_json: bool,
    ) -> Result<Value> {
        let cap_limit = limit.clamp(1, 50);
        let entries = self.network_log(None, 200).await?;
        let mut matched: Vec<NetworkEntry> = Vec::new();
        for e in entries {
            if e.failed || e.status == 0 {
                continue;
            }
            let is_match = if url_patterns.is_empty() {
                let mime = e.mime_type.to_lowercase();
                let rt = e.resource_type.to_lowercase();
                mime.contains("json")
                    || mime.contains("graphql")
                    || rt == "fetch"
                    || rt == "xhr"
                    || rt == "xmlhttprequest"
                    || e.request_id.starts_with("mp_")
            } else {
                url_patterns.iter().any(|pat| wildcard_match(pat, &e.url))
            };
            if is_match {
                matched.push(e);
            }
        }
        if matched.len() > cap_limit {
            matched = matched.split_off(matched.len() - cap_limit);
        }

        let mut responses = Vec::with_capacity(matched.len());
        for e in matched {
            let body_res = self.network_body(&e.request_id, max_body_chars).await;
            let (body_str, is_b64, truncated, unavailable) = match body_res {
                Ok(v) => (
                    v.get("body").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    v.get("base64Encoded").and_then(|x| x.as_bool()).unwrap_or(false),
                    v.get("truncated").and_then(|x| x.as_bool()).unwrap_or(false),
                    v.get("unavailable").and_then(|x| x.as_bool()).unwrap_or(false),
                ),
                Err(_) => (String::new(), false, false, true),
            };
            let parsed_json: Value = if parse_json && !is_b64 && !body_str.trim().is_empty() {
                serde_json::from_str::<Value>(&body_str).unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            responses.push(json!({
                "request_id": e.request_id,
                "url": e.url,
                "method": e.method,
                "status": e.status,
                "content_type": e.mime_type,
                "resource_type": e.resource_type,
                "encoding": if is_b64 { "base64" } else { "utf-8" },
                "truncated": truncated,
                "unavailable": unavailable,
                "body": body_str,
                "json": parsed_json
            }));
        }
        Ok(json!({
            "count": responses.len(),
            "responses": responses
        }))
    }

    pub async fn clear_devtools(&self) -> Result<()> {
        let session = self.active_session().await?;
        session.console_buf.lock().await.clear();
        session.network_buf.lock().await.clear();
        let _ = self
            .eval("(() => { const s = window[Symbol.for('__mp_net')]; if (Array.isArray(s)) s.length = 0; })()")
            .await;
        Ok(())
    }

    pub async fn performance_metrics(&self) -> Result<Value> {
        let js = r#"(() => {
            const nav = performance.getEntriesByType ? performance.getEntriesByType('navigation')[0] : null;
            const paints = performance.getEntriesByType ? performance.getEntriesByType('paint') : [];
            const fcp = paints.find(p => p.name === 'first-contentful-paint');
            const fp = paints.find(p => p.name === 'first-paint');
            const resources = performance.getEntriesByType ? performance.getEntriesByType('resource').length : 0;
            const mem = performance.memory ? {
                used_js_heap_mb: Math.round(performance.memory.usedJSHeapSize / 1048576 * 10) / 10,
                total_js_heap_mb: Math.round(performance.memory.totalJSHeapSize / 1048576 * 10) / 10
            } : null;
            return {
                url: location.href,
                title: document.title || '',
                dom_nodes: document.querySelectorAll('*').length,
                resources_count: resources,
                dcl_ms: nav ? Math.round(nav.domContentLoadedEventEnd) : null,
                load_ms: nav ? Math.round(nav.loadEventEnd) : null,
                fp_ms: fp ? Math.round(fp.startTime) : null,
                fcp_ms: fcp ? Math.round(fcp.startTime) : null,
                memory: mem
            };
        })()"#;
        self.eval(js).await
    }

    pub async fn scrape_structured(
        &self,
        item_selector: &str,
        fields: &serde_json::Map<String, Value>,
        limit: usize,
    ) -> Result<Value> {
        let item_sel_json = serde_json::to_string(item_selector)?;
        let fields_json = serde_json::to_string(fields)?;
        let cap = limit.clamp(1, 200);
        let js = format!(
            r#"(() => {{
                const itemSel = {item_sel};
                const fields = {fields};
                const nodes = Array.from(document.querySelectorAll(itemSel)).slice(0, {cap});
                const items = nodes.map(node => {{
                    const row = {{}};
                    for (const [k, rawSpec] of Object.entries(fields)) {{
                        const spec = String(rawSpec || '');
                        const [sel, attr] = spec.split('@');
                        const target = sel.trim() ? node.querySelector(sel.trim()) : node;
                        if (!target) {{
                            row[k] = null;
                        }} else if (attr && attr.trim()) {{
                            row[k] = target.getAttribute(attr.trim());
                        }} else {{
                            row[k] = (target.innerText || target.textContent || '').replace(/\s+/g, ' ').trim();
                        }}
                    }}
                    return row;
                }});
                return {{ url: location.href, count: items.length, items }};
            }})()"#,
            item_sel = item_sel_json,
            fields = fields_json,
            cap = cap
        );
        self.eval(&js).await
    }

    pub async fn extract_markdown(&self) -> Result<String> {
        let js = r#"(() => {
            const title = document.title || '';
            const url = location.href || '';
            const skip = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'SVG', 'IFRAME']);
            function walk(node) {
                if (!node) return '';
                if (node.nodeType === 3) {
                    return (node.nodeValue || '').replace(/\s+/g, ' ');
                }
                if (node.nodeType !== 1) return '';
                const tag = node.tagName;
                if (skip.has(tag) || node.hidden || (node.getAttribute && node.getAttribute('aria-hidden') === 'true')) return '';
                const children = Array.from(node.childNodes).map(walk).join('');
                switch (tag) {
                    case 'H1': return `\n# ${children.trim()}\n`;
                    case 'H2': return `\n## ${children.trim()}\n`;
                    case 'H3': return `\n### ${children.trim()}\n`;
                    case 'H4': return `\n#### ${children.trim()}\n`;
                    case 'P': case 'DIV': case 'SECTION': case 'ARTICLE':
                        return children.trim() ? `\n${children.trim()}\n` : '';
                    case 'BR': return '\n';
                    case 'LI': return `\n- ${children.trim()}`;
                    case 'A': {
                        const href = node.getAttribute('href') || '';
                        const txt = children.trim();
                        return txt && href ? `[${txt}](${href})` : txt;
                    }
                    case 'CODE': return `\`${children.trim()}\``;
                    case 'PRE': return `\n\`\`\`\n${node.textContent || ''}\n\`\`\`\n`;
                    case 'STRONG': case 'B': return children.trim() ? `**${children.trim()}**` : '';
                    default: return children;
                }
            }
            const rawLines = walk(document.body || document.documentElement)
                .replace(/\n{3,}/g, '\n\n')
                .trim()
                .split('\n');
            const dedup = [];
            for (const ln of rawLines) {
                const t = ln.trim();
                if (t && dedup.length > 0 && dedup[dedup.length - 1].trim() === t) continue;
                dedup.push(ln);
            }
            const md = dedup.join('\n').replace(/\n{3,}/g, '\n\n').trim();
            return `# ${title}\nSource: ${url}\n\n${md}`.slice(0, 12000);
        })()"#;
        let val = self.eval(js).await?;
        Ok(val.as_str().unwrap_or("").to_string())
    }

    pub async fn screenshot_base64(&self, full_page: bool) -> Result<String> {
        let session = self.active_session().await?;
        let mut params = json!({ "format": "png" });
        if full_page {
            params["captureBeyondViewport"] = json!(true);
        }
        let res = session.send("Page.captureScreenshot", params).await?;
        res.get("data")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| anyhow!("No screenshot data returned by Moli"))
    }

    pub async fn screenshot_to_file(&self, path: &Path, full_page: bool) -> Result<usize> {
        let b64 = self.screenshot_base64(full_page).await?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.as_bytes())
            .context("Failed to decode PNG base64")?;
        std::fs::write(path, &bytes)
            .with_context(|| format!("Failed to write screenshot to {}", path.display()))?;
        Ok(bytes.len())
    }

    pub async fn start_screencast(&self) -> Result<()> {
        let session = self.active_session().await?;
        let _ = session
            .send(
                "Page.startScreencast",
                json!({ "format": "jpeg", "quality": 75, "maxWidth": 1280, "maxHeight": 800 }),
            )
            .await;
        *self.screencast_active.lock().await = true;
        Ok(())
    }

    pub async fn stop_screencast(&self) -> Result<()> {
        let session = self.active_session().await?;
        let _ = session.send("Page.stopScreencast", json!({})).await;
        *self.screencast_active.lock().await = false;
        Ok(())
    }

    #[allow(dead_code)]
    pub async fn ack_screencast(&self, session_id: u64) -> Result<()> {
        let session = self.active_session().await?;
        let _ = session
            .send("Page.screencastFrameAck", json!({ "sessionId": session_id }))
            .await;
        Ok(())
    }

    pub async fn get_cookies(&self) -> Result<Vec<CookieEntry>> {
        let session = self.active_session().await?;
        let res = match session.send("Network.getAllCookies", json!({})).await {
            Ok(v) => v,
            Err(_) => match session.send("Storage.getCookies", json!({})).await {
                Ok(v) => v,
                Err(_) => session.send("Network.getCookies", json!({})).await?,
            },
        };
        let cookies = res
            .get("cookies")
            .cloned()
            .unwrap_or_else(|| Value::Array(vec![]));
        let parsed: Vec<CookieEntry> = serde_json::from_value(cookies).unwrap_or_default();
        Ok(parsed)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn set_cookie(
        &self,
        name: &str,
        value: &str,
        domain: Option<&str>,
        path: Option<&str>,
        url: Option<&str>,
        secure: Option<bool>,
        http_only: Option<bool>,
    ) -> Result<()> {
        let session = self.active_session().await?;
        let mut params = json!({
            "name": name,
            "value": value,
            "path": path.unwrap_or("/"),
        });
        if let Some(d) = domain {
            if !d.is_empty() {
                params["domain"] = json!(d);
            }
        }
        if let Some(u) = url {
            if !u.is_empty() {
                params["url"] = json!(u);
            }
        } else if domain.is_none() {
            // Default to current page URL if neither url nor domain was specified
            if let Ok(cur) = self.eval("location.href").await {
                if let Some(s) = cur.as_str() {
                    if s.starts_with("http") {
                        params["url"] = json!(s);
                    }
                }
            }
        }
        if let Some(s) = secure {
            params["secure"] = json!(s);
        }
        if let Some(h) = http_only {
            params["httpOnly"] = json!(h);
        }
        let _ = session.send("Network.setCookie", params).await?;
        Ok(())
    }

    pub async fn delete_cookie(&self, name: &str, domain: Option<&str>) -> Result<()> {
        let session = self.active_session().await?;
        let mut params = json!({ "name": name });
        if let Some(d) = domain {
            if !d.is_empty() {
                params["domain"] = json!(d);
            }
        }
        let _ = session.send("Network.deleteCookies", params).await;
        Ok(())
    }

    pub async fn clear_cookies(&self) -> Result<()> {
        let session = self.active_session().await?;
        let _ = session.send("Network.clearBrowserCookies", json!({})).await;
        Ok(())
    }

    pub async fn save_cookies_file(&self, path: &Path) -> Result<usize> {
        let cookies = self.get_cookies().await?;
        let count = cookies.len();
        let json = serde_json::to_string_pretty(&cookies)?;
        std::fs::write(path, json)
            .with_context(|| format!("Failed to save cookies to {}", path.display()))?;
        Ok(count)
    }

    pub async fn load_cookies_file(&self, path: &Path) -> Result<usize> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read cookies from {}", path.display()))?;
        let cookies: Vec<CookieEntry> = serde_json::from_str(&raw)
            .with_context(|| format!("Failed to parse cookies JSON from {}", path.display()))?;
        let mut loaded = 0usize;
        for c in &cookies {
            let domain = if c.domain.is_empty() {
                None
            } else {
                Some(c.domain.as_str())
            };
            if self
                .set_cookie(
                    &c.name,
                    &c.value,
                    domain,
                    Some(&c.path),
                    None,
                    Some(c.secure),
                    Some(c.http_only),
                )
                .await
                .is_ok()
            {
                loaded += 1;
            }
        }
        Ok(loaded)
    }

    pub async fn replay_script(&self, script: &MoliScript) -> Result<Vec<Value>> {
        let mut outputs = Vec::new();
        for (idx, step) in script.steps.iter().enumerate() {
            let out = match step {
                ScriptStep::Goto { url } => {
                    self.goto(url).await?;
                    json!({ "step": idx, "op": "goto", "url": url, "ok": true })
                }
                ScriptStep::NewTab { url } => {
                    let tab = self.new_tab(url.as_deref()).await?;
                    json!({ "step": idx, "op": "new_tab", "tab": tab })
                }
                ScriptStep::SwitchTab { target } => {
                    let tab = self.switch_tab(target).await?;
                    json!({ "step": idx, "op": "switch_tab", "tab": tab })
                }
                ScriptStep::CloseTab { target } => {
                    let closed = self.close_tab(target.as_deref()).await?;
                    json!({ "step": idx, "op": "close_tab", "closed": closed })
                }
                ScriptStep::Back => {
                    self.back().await?;
                    json!({ "step": idx, "op": "back", "ok": true })
                }
                ScriptStep::Forward => {
                    self.forward().await?;
                    json!({ "step": idx, "op": "forward", "ok": true })
                }
                ScriptStep::Reload => {
                    self.reload().await?;
                    json!({ "step": idx, "op": "reload", "ok": true })
                }
                ScriptStep::Click { target } => {
                    let r = self.click(target).await?;
                    json!({ "step": idx, "op": "click", "target": target, "result": r })
                }
                ScriptStep::Fill { target, value } => {
                    let r = self.fill(target, value).await?;
                    json!({ "step": idx, "op": "fill", "target": target, "result": r })
                }
                ScriptStep::Type { text } => {
                    self.type_text(text).await?;
                    json!({ "step": idx, "op": "type", "ok": true })
                }
                ScriptStep::PressKey { key } => {
                    self.press_key(key).await?;
                    json!({ "step": idx, "op": "press_key", "key": key, "ok": true })
                }
                ScriptStep::Scroll { dx, dy } => {
                    self.scroll(*dx, *dy).await?;
                    json!({ "step": idx, "op": "scroll", "ok": true })
                }
                ScriptStep::Wait { ms } => {
                    tokio::time::sleep(Duration::from_millis(*ms)).await;
                    json!({ "step": idx, "op": "wait", "ms": ms })
                }
                ScriptStep::WaitSelector {
                    selector,
                    timeout_ms,
                } => {
                    let found = self
                        .wait_for_selector(selector, timeout_ms.unwrap_or(10000))
                        .await?;
                    json!({ "step": idx, "op": "wait_selector", "selector": selector, "found": found })
                }
                ScriptStep::Eval { script: js } => {
                    let v = self.eval(js).await?;
                    json!({ "step": idx, "op": "eval", "value": v })
                }
                ScriptStep::ExtractMarkdown => {
                    let md = self.extract_markdown().await?;
                    json!({ "step": idx, "op": "extract_markdown", "markdown": md })
                }
                ScriptStep::ExtractTree => {
                    let tree = self.extract_tree().await?;
                    json!({ "step": idx, "op": "extract_tree", "tree": tree })
                }
                ScriptStep::Screenshot { path } => {
                    let bytes = self.screenshot_to_file(Path::new(path), false).await?;
                    json!({ "step": idx, "op": "screenshot", "path": path, "bytes": bytes })
                }
                ScriptStep::SetCookie {
                    name,
                    value,
                    domain,
                    path,
                    url,
                    secure,
                    http_only,
                } => {
                    self.set_cookie(
                        name,
                        value,
                        domain.as_deref(),
                        path.as_deref(),
                        url.as_deref(),
                        *secure,
                        *http_only,
                    )
                    .await?;
                    json!({ "step": idx, "op": "set_cookie", "name": name, "ok": true })
                }
                ScriptStep::SaveCookies { path } => {
                    let n = self.save_cookies_file(Path::new(path)).await?;
                    json!({ "step": idx, "op": "save_cookies", "path": path, "count": n })
                }
                ScriptStep::LoadCookies { path } => {
                    let n = self.load_cookies_file(Path::new(path)).await?;
                    json!({ "step": idx, "op": "load_cookies", "path": path, "loaded": n })
                }
            };
            outputs.push(out);
        }
        Ok(outputs)
    }

    pub async fn auto_load_profile_cookies(&self, profile_dir: Option<&Path>) {
        if let Some(dir) = profile_dir {
            let p = dir.join("molipanda_cookies.json");
            if p.exists() {
                let _ = self.load_cookies_file(&p).await;
            }
        }
    }

    pub async fn auto_save_profile_cookies(&self, profile_dir: Option<&Path>) {
        if let Some(dir) = profile_dir {
            let _ = std::fs::create_dir_all(dir);
            let p = dir.join("molipanda_cookies.json");
            let _ = self.save_cookies_file(&p).await;
        }
    }

    pub async fn graceful_close(&self) {
        if let Ok(session) = self.active_session().await {
            let _ = session
                .send_timeout("Browser.close", json!({}), Duration::from_millis(800))
                .await;
        }
    }
}

/// Case-insensitive `*` wildcard glob matcher for Context.dev-style URL pattern filtering.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod ref_tests {
    use super::*;

    #[test]
    fn resolves_all_element_ref_formats() {
        for raw in ["@1", "[1]", "[@1]", "e1", "@e1", "[e1]", "E12", "[e12]"] {
            assert!(BrowserController::is_mp_ref(raw), "expected mp ref for {}", raw);
        }
        assert_eq!(BrowserController::resolve_selector("@5"), r#"[data-mp-id="5"]"#);
        assert_eq!(BrowserController::resolve_selector("e5"), r#"[data-mp-id="5"]"#);
        assert_eq!(BrowserController::resolve_selector("[e5]"), r#"[data-mp-id="5"]"#);
        assert_eq!(BrowserController::resolve_selector("[@5]"), r#"[data-mp-id="5"]"#);
        assert_eq!(BrowserController::resolve_selector("button.submit"), "button.submit");
        assert!(!BrowserController::is_mp_ref("button.submit"));
        assert!(!BrowserController::is_mp_ref("email"));
    }
}
