use anyhow::Result;
use axum::{
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::agent::AgentSession;
use crate::engine::EngineRouter;
use crate::media_browser::GOOGLE_MEET_OPTIMIZE_JS;
use crate::script::MoliScript;
use crate::stream::StreamManager;

pub struct McpServer {
    pub session: Arc<AgentSession>,
    pub allowed_tools: Option<HashSet<String>>,
    pub headed_url: Option<String>,
    pub auth_token: Option<String>,
    pub router: Option<Arc<EngineRouter>>,
    pub streams: Arc<StreamManager>,
    /// Maps Mcp-Session-Id -> dedicated tab target_id for isolated multi-agent HTTP sessions
    sessions: Mutex<HashMap<String, String>>,
    call_lock: Mutex<()>,
}

impl McpServer {
    pub fn new(
        session: Arc<AgentSession>,
        allowed_tools: Option<Vec<String>>,
        headed_url: Option<String>,
    ) -> Self {
        let filter = allowed_tools.map(|v| v.into_iter().collect());
        Self {
            session,
            allowed_tools: filter,
            headed_url,
            auth_token: None,
            router: None,
            streams: StreamManager::new(),
            sessions: Mutex::new(HashMap::new()),
            call_lock: Mutex::new(()),
        }
    }

    pub fn with_auth_token(mut self, token: Option<String>) -> Self {
        self.auth_token = token.filter(|s| !s.trim().is_empty());
        self
    }

    pub fn with_router(mut self, router: Arc<EngineRouter>) -> Self {
        self.router = Some(router);
        self
    }

    pub fn tool_definitions(&self) -> Vec<Value> {
        let all = vec![
            tool_def("goto", "Navigate active tab to a URL", json!({"url": {"type": "string"}}), &["url"]),
            tool_def("new_tab", "Open a new browser tab and switch to it", json!({"url": {"type": "string"}}), &[]),
            tool_def("list_tabs", "List all open browser tabs", json!({}), &[]),
            tool_def("switch_tab", "Switch active tab by index or target ID", json!({"target": {"type": "string"}}), &["target"]),
            tool_def("close_tab", "Close a tab by index/ID or active tab", json!({"target": {"type": "string"}}), &[]),
            tool_def("back", "Navigate back in history", json!({}), &[]),
            tool_def("forward", "Navigate forward in history", json!({}), &[]),
            tool_def("reload", "Reload current page", json!({}), &[]),
            tool_def("tree", "Extract numbered [@id] interactive elements and page snippet", json!({}), &[]),
            tool_def("markdown", "Extract clean page Markdown", json!({}), &[]),
            tool_def("click", "Click an element by @id (from tree) or CSS selector", json!({"target": {"type": "string"}}), &["target"]),
            tool_def("fill", "Fill an input/textarea by @id or CSS selector", json!({"target": {"type": "string"}, "value": {"type": "string"}}), &["target", "value"]),
            tool_def("type", "Type raw text into focused element", json!({"text": {"type": "string"}}), &["text"]),
            tool_def("press_key", "Press a keyboard key (Enter, Tab, Escape, Backspace, etc.)", json!({"key": {"type": "string"}}), &["key"]),
            tool_def("scroll", "Scroll page by dx, dy pixels", json!({"dx": {"type": "number"}, "dy": {"type": "number"}}), &[]),
            tool_def("wait", "Wait for milliseconds or a CSS selector", json!({"ms": {"type": "integer"}, "selector": {"type": "string"}}), &[]),
            tool_def("eval", "Evaluate JavaScript in active tab", json!({"script": {"type": "string"}}), &["script"]),
            tool_def("screenshot", "Capture PNG screenshot (returns base64 or saves to path)", json!({"path": {"type": "string"}, "full_page": {"type": "boolean"}}), &[]),
            tool_def("get_cookies", "Get all browser cookies", json!({}), &[]),
            tool_def("set_cookie", "Set a browser cookie", json!({"name": {"type": "string"}, "value": {"type": "string"}, "domain": {"type": "string"}, "path": {"type": "string"}, "url": {"type": "string"}, "secure": {"type": "boolean"}, "http_only": {"type": "boolean"}}), &["name", "value"]),
            tool_def("clear_cookies", "Clear all browser cookies", json!({}), &[]),
            tool_def("save_cookies", "Save all cookies to a JSON file", json!({"path": {"type": "string"}}), &["path"]),
            tool_def("load_cookies", "Load cookies from a JSON file", json!({"path": {"type": "string"}}), &["path"]),
            tool_def("run_script", "Replay a deterministic MoliScript JSON file or inline steps", json!({"path": {"type": "string"}, "steps": {"type": "array"}}), &[]),
            tool_def("agent_task", "Run an autonomous plain-English browser task using configured Drex, Jev, WebJev, or LLM engine", json!({"task": {"type": "string"}, "max_steps": {"type": "integer"}}), &["task"]),
            tool_def("decide", "Ask configured Drex/Jev/WebJev System-1 decision model typed questions about current page or custom state", json!({"questions": {"type": "object"}, "state": {"type": "string"}, "with_screenshot": {"type": "boolean"}}), &["questions"]),
            tool_def("headed_info", "Get the interactive headed live-view URL and active AI engine", json!({}), &[]),
            tool_def(
                "console_logs",
                "Read captured DevTools console messages and uncaught JS exceptions (filter by level: all|error|warning|log)",
                json!({ "level": { "type": "string" }, "limit": { "type": "integer" } }),
                &[],
            ),
            tool_def(
                "network_log",
                "Inspect captured DevTools network requests (method, status, mimeType, URL, request_id; optional filter)",
                json!({ "filter": { "type": "string" }, "limit": { "type": "integer" } }),
                &[],
            ),
            tool_def(
                "network_body",
                "Read bounded response body (e.g. XHR/fetch/GraphQL JSON) for a captured network request_id",
                json!({ "request_id": { "type": "string" }, "max_chars": { "type": "integer" } }),
                &["request_id"],
            ),
            tool_def(
                "network_responses",
                "Capture background API/JSON/XHR/Fetch responses behind a webpage matching optional wildcard URL patterns (e.g. ['*/api/*']) directly as parsed JSON — no HTML parsing required",
                json!({
                    "urls": { "type": "array", "items": { "type": "string" } },
                    "limit": { "type": "integer" },
                    "max_body_chars": { "type": "integer" },
                    "parse_json": { "type": "boolean" }
                }),
                &[],
            ),
            tool_def(
                "clear_devtools",
                "Clear captured DevTools console and network buffers",
                json!({}),
                &[],
            ),
            tool_def(
                "performance_metrics",
                "Get browser navigation timing (DCL, Load, FP, FCP), DOM node count, resource count, and JS heap",
                json!({}),
                &[],
            ),
            tool_def(
                "scrape_structured",
                "Fast structured CSS scraper: extracts a clean JSON array in 1 roundtrip. Fields use 'css_selector' or 'css_selector@attr'",
                json!({
                    "item_selector": { "type": "string", "description": "CSS selector for each repeated item container" },
                    "fields": { "type": "object", "description": "Map of fieldName -> 'css_selector' or 'css_selector@attr'" },
                    "limit": { "type": "integer", "description": "Max items (default 50, max 200)" }
                }),
                &["item_selector", "fields"],
            ),
            tool_def(
                "detect_challenge",
                "Inspect page_ready, requires_human and provider hints. A provider hint alone is not a verification screen.",
                json!({}),
                &[],
            ),
            tool_def(
                "wait_for_challenge_clear",
                "Wait for human verification in the same tab. A recheck cannot force success. Inspect status and then verify the task outcome on the page; cleared is not server acceptance.",
                json!({ "timeout_secs": { "type": "integer", "description": "Max seconds to wait for human verification (default 120)" } }),
                &[],
            ),
            tool_def(
                "fast_page_data",
                "Fast single-call bounded page loader for AI agents: returns title, url, challenge status, interactive tree, and bounded visible text",
                json!({ "max_chars": { "type": "integer", "description": "Max text characters (default 4000)" } }),
                &[],
            ),
            tool_def("session_list", "List active HTTP MCP sessions", json!({}), &[]),
            tool_def(
                "solve_challenge",
                "Experimental browser diagnostic. blocked, test_token and none are not successful verification; token and clearance are not proof of server acceptance. Use wait_for_challenge_clear for human handoff.",
                json!({ "timeout_secs": { "type": "integer", "description": "Max seconds to keep trying (default 45)" } }),
                &[],
            ),
            tool_def(
                "engine_status",
                "Inspect active 3-tier hybrid engine status (Tier 1 Moli, Tier 2 Direct Stream tools, Tier 3 Hardened Chromium + Xvfb/audio sink, fallback history)",
                json!({}),
                &[],
            ),
            tool_def(
                "switch_engine",
                "Switch active browser backend live between 'moli' (Tier 1 ultra-low RAM) and 'media' (Tier 3 hardened Chromium for Meet/YouTube/WebRTC/heavy SPAs), migrating cookies",
                json!({
                    "engine": { "type": "string", "description": "Target engine: 'moli' or 'media'" },
                    "shutdown_previous": { "type": "boolean", "description": "When switching back to moli, also shut down Tier 3 Chromium to free RAM (default true)" }
                }),
                &["engine"],
            ),
            tool_def(
                "meet_optimize",
                "Optimize an active Google Meet tab for lowest CPU/RAM: mute mic/cam, dismiss banners, and inspect live decoded video tracks",
                json!({}),
                &[],
            ),
            tool_def(
                "stream_inspect",
                "Tier 2 zero-browser media inspector (~40-80 MB RAM): resolve YouTube/Twitch/Vimeo/HLS/MP4 metadata and direct stream URLs without launching any browser",
                json!({
                    "url": { "type": "string", "description": "Video or live stream URL" },
                    "quality": { "type": "string", "description": "best, 1080p, 720p, 480p, or audio (default best)" }
                }),
                &["url"],
            ),
            tool_def(
                "stream_start",
                "Tier 2 zero-browser direct media worker: 'record' (save to file with -c copy), 'relay' (push to RTMP/RTMPS like YouTube Live), or 'play' (local mpv)",
                json!({
                    "mode": { "type": "string", "description": "record, relay, or play" },
                    "url": { "type": "string", "description": "Source media URL (YouTube, HLS, MP4, etc.)" },
                    "destination": { "type": "string", "description": "Output file path (for record) or RTMP/RTMPS URL (for relay)" },
                    "quality": { "type": "string", "description": "best, 1080p, 720p, 480p, or audio (default best)" }
                }),
                &["mode", "url"],
            ),
            tool_def(
                "stream_stop",
                "Stop a running Tier 2 zero-browser stream worker by id, or stop all active streams if id is omitted",
                json!({ "id": { "type": "string", "description": "Optional stream id from stream_start / stream_status" } }),
                &[],
            ),
            tool_def(
                "stream_status",
                "List all active Tier 2 zero-browser media stream workers and installed stream tools (yt-dlp, ffmpeg, mpv)",
                json!({}),
                &[],
            ),
        ];

        match &self.allowed_tools {
            Some(filter) => all
                .into_iter()
                .filter(|t| {
                    t.get("name")
                        .and_then(|n| n.as_str())
                        .map(|n| filter.contains(n))
                        .unwrap_or(false)
                })
                .collect(),
            None => {
                let has_ai = self.session.llm.is_some() || self.session.decision.is_some();
                let has_dec = self.session.decision.is_some();
                all.into_iter()
                    .filter(|t| {
                        let name = t.get("name").and_then(|n| n.as_str()).unwrap_or("");
                        if name == "agent_task" && !has_ai {
                            return false;
                        }
                        if name == "decide" && !has_dec {
                            return false;
                        }
                        true
                    })
                    .collect()
            }
        }
    }

    pub async fn ensure_session_tab(&self, session_id: &str) -> Result<String> {
        let mut map = self.sessions.lock().await;
        if let Some(tab_id) = map.get(session_id) {
            let _ = self.session.browser.switch_tab(tab_id).await;
            return Ok(tab_id.clone());
        }
        let tab = self.session.browser.new_tab(Some("about:blank")).await?;
        map.insert(session_id.to_string(), tab.id.clone());
        Ok(tab.id)
    }

    pub async fn close_session(&self, session_id: &str) {
        let tab_id = self.sessions.lock().await.remove(session_id);
        if let Some(tid) = tab_id {
            let _ = self.session.browser.close_tab(Some(&tid)).await;
        }
    }

    pub async fn handle_rpc(&self, req: Value, session_id: Option<&str>) -> Option<Value> {
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        if method.starts_with("notifications/") {
            return None;
        }

        let result = match method {
            "initialize" => {
                let negotiated = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.is_empty())
                    .unwrap_or("2024-11-05");
                Ok(json!({
                    "protocolVersion": negotiated,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "molipanda", "version": env!("CARGO_PKG_VERSION") }
                }))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": self.tool_definitions() })),
            "tools/call" => {
                let _guard = self.call_lock.lock().await;
                if let Some(sid) = session_id {
                    let _ = self.ensure_session_tab(sid).await;
                }
                let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                match self.call_tool(name, args).await {
                    Ok(text) => Ok(json!({
                        "content": [{ "type": "text", "text": text }],
                        "isError": false
                    })),
                    Err(e) => Ok(json!({
                        "content": [{ "type": "text", "text": format!("Error: {}", e) }],
                        "isError": true
                    })),
                }
            }
            _ => Err(anyhow::anyhow!("Method not found: {}", method)),
        };

        let resp_id = id.unwrap_or(Value::Null);
        match result {
            Ok(res) => Some(json!({ "jsonrpc": "2.0", "id": resp_id, "result": res })),
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": resp_id,
                "error": { "code": -32601, "message": e.to_string() }
            })),
        }
    }

    async fn call_tool(&self, name: &str, args: Value) -> Result<String> {
        let browser = &self.session.browser;
        match name {
            "goto" => {
                let url = args["url"].as_str().unwrap_or("");
                let nav = if let Some(ref router) = self.router {
                    router.smart_goto(browser, url).await?
                } else {
                    browser.goto(url).await?
                };
                let title = browser
                    .eval("document.title")
                    .await
                    .ok()
                    .and_then(|v| v.as_str().map(|s| s.to_string()))
                    .unwrap_or_default();
                let mut out = json!({ "ok": true, "url": url, "title": title });
                if let Some(eng) = nav.get("engine") {
                    out["engine"] = eng.clone();
                }
                if let Some(fb) = nav.get("fallback") {
                    out["fallback"] = fb.clone();
                }
                Ok(out.to_string())
            }
            "engine_status" => {
                if let Some(ref router) = self.router {
                    Ok(router.status().await.to_string())
                } else {
                    Ok(json!({ "mode": "moli", "active_tier": "moli" }).to_string())
                }
            }
            "switch_engine" => {
                let target = args["engine"].as_str().unwrap_or("media");
                let shutdown_prev = args
                    .get("shutdown_previous")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if let Some(ref router) = self.router {
                    let res = router.switch_engine(browser, target, shutdown_prev).await?;
                    Ok(res.to_string())
                } else {
                    Err(anyhow::anyhow!("EngineRouter is not attached to this MCP server"))
                }
            }
            "meet_optimize" => {
                let res = browser.eval(GOOGLE_MEET_OPTIMIZE_JS).await?;
                Ok(res.to_string())
            }
            "stream_inspect" => {
                let url = args["url"].as_str().unwrap_or("");
                let quality = args.get("quality").and_then(|v| v.as_str()).unwrap_or("best");
                let info = StreamManager::inspect(url, quality).await?;
                Ok(serde_json::to_string(&info)?)
            }
            "stream_start" => {
                let mode = args["mode"].as_str().unwrap_or("record");
                let url = args["url"].as_str().unwrap_or("");
                let dest = args.get("destination").and_then(|v| v.as_str());
                let quality = args.get("quality").and_then(|v| v.as_str()).unwrap_or("best");
                let info = self.streams.start(mode, url, dest, quality).await?;
                Ok(serde_json::to_string(&info)?)
            }
            "stream_stop" => {
                let id = args.get("id").and_then(|v| v.as_str());
                Ok(self.streams.stop(id).await.to_string())
            }
            "stream_status" => {
                let active = self.streams.status().await;
                let tools = StreamManager::detect_tools();
                Ok(json!({ "tools": tools, "active_streams": active }).to_string())
            }
            "new_tab" => {
                let url = args.get("url").and_then(|v| v.as_str());
                if let (Some(u), Some(ref router)) = (url, &self.router) {
                    if !u.is_empty() && !u.starts_with("about:") {
                        let tab = browser.new_tab(Some("about:blank")).await?;
                        let nav = router.smart_goto(browser, u).await?;
                        return Ok(json!({ "tab": tab, "nav": nav }).to_string());
                    }
                }
                let tab = browser.new_tab(url).await?;
                Ok(serde_json::to_string(&tab)?)
            }
            "list_tabs" => {
                let tabs = browser.list_tabs().await?;
                let active = browser.active_tab_id().await;
                Ok(json!({ "active": active, "tabs": tabs }).to_string())
            }
            "switch_tab" => {
                let target = args["target"].as_str().unwrap_or("0");
                let tab = browser.switch_tab(target).await?;
                Ok(serde_json::to_string(&tab)?)
            }
            "close_tab" => {
                let target = args.get("target").and_then(|v| v.as_str());
                let closed = browser.close_tab(target).await?;
                Ok(json!({ "closed": closed }).to_string())
            }
            "back" => {
                browser.back().await?;
                Ok(json!({ "ok": true }).to_string())
            }
            "forward" => {
                browser.forward().await?;
                Ok(json!({ "ok": true }).to_string())
            }
            "reload" => {
                browser.reload().await?;
                Ok(json!({ "ok": true }).to_string())
            }
            "tree" => browser.extract_tree().await,
            "markdown" => browser.extract_markdown().await,
            "click" => {
                let target = args["target"].as_str().unwrap_or("");
                let r = browser.click(target).await?;
                Ok(r.to_string())
            }
            "fill" => {
                let target = args["target"].as_str().unwrap_or("");
                let value = args["value"].as_str().unwrap_or("");
                let r = browser.fill(target, value).await?;
                Ok(r.to_string())
            }
            "type" => {
                let text = args["text"].as_str().unwrap_or("");
                browser.type_text(text).await?;
                Ok(json!({ "ok": true }).to_string())
            }
            "press_key" => {
                let key = args["key"].as_str().unwrap_or("Enter");
                browser.press_key(key).await?;
                Ok(json!({ "ok": true, "key": key }).to_string())
            }
            "scroll" => {
                let dx = args.get("dx").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let dy = args.get("dy").and_then(|v| v.as_f64()).unwrap_or(500.0);
                browser.scroll(dx, dy).await?;
                Ok(json!({ "ok": true }).to_string())
            }
            "wait" => {
                let raw_ms = args
                    .get("ms")
                    .or_else(|| args.get("timeout_ms"))
                    .and_then(|v| v.as_u64());
                if let Some(sel) = args.get("selector").and_then(|v| v.as_str()) {
                    let ms = raw_ms.unwrap_or(10000);
                    let found = browser.wait_for_selector(sel, ms).await?;
                    Ok(json!({ "selector": sel, "found": found }).to_string())
                } else {
                    let ms = raw_ms.unwrap_or(1000);
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                    Ok(json!({ "waited_ms": ms }).to_string())
                }
            }
            "eval" => {
                let js = args["script"].as_str().unwrap_or("");
                let v = browser.eval(js).await?;
                Ok(serde_json::to_string_pretty(&v)?)
            }
            "screenshot" => {
                let full = args
                    .get("full_page")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
                    let bytes = browser.screenshot_to_file(Path::new(p), full).await?;
                    Ok(json!({ "saved": p, "bytes": bytes }).to_string())
                } else {
                    let b64 = browser.screenshot_base64(full).await?;
                    Ok(json!({ "format": "png", "base64_len": b64.len(), "base64": b64 }).to_string())
                }
            }
            "get_cookies" => {
                let c = browser.get_cookies().await?;
                Ok(serde_json::to_string_pretty(&c)?)
            }
            "set_cookie" => {
                let name = args["name"].as_str().unwrap_or("");
                let value = args["value"].as_str().unwrap_or("");
                let domain = args.get("domain").and_then(|v| v.as_str());
                let path = args.get("path").and_then(|v| v.as_str());
                let url = args.get("url").and_then(|v| v.as_str());
                let secure = args.get("secure").and_then(|v| v.as_bool());
                let http_only = args.get("http_only").and_then(|v| v.as_bool());
                browser
                    .set_cookie(name, value, domain, path, url, secure, http_only)
                    .await?;
                Ok(json!({ "ok": true, "name": name }).to_string())
            }
            "clear_cookies" => {
                browser.clear_cookies().await?;
                Ok(json!({ "ok": true }).to_string())
            }
            "save_cookies" => {
                let path = args["path"].as_str().unwrap_or("cookies.json");
                let count = browser.save_cookies_file(Path::new(path)).await?;
                Ok(json!({ "saved": path, "count": count }).to_string())
            }
            "load_cookies" => {
                let path = args["path"].as_str().unwrap_or("cookies.json");
                let count = browser.load_cookies_file(Path::new(path)).await?;
                Ok(json!({ "loaded": path, "count": count }).to_string())
            }
            "run_script" => {
                let script = if let Some(p) = args.get("path").and_then(|v| v.as_str()) {
                    MoliScript::load_from_file(Path::new(p))?
                } else {
                    let steps = serde_json::from_value(
                        args.get("steps").cloned().unwrap_or_else(|| json!([])),
                    )?;
                    MoliScript {
                        version: 1,
                        description: None,
                        steps,
                    }
                };
                let outs = browser.replay_script(&script).await?;
                Ok(serde_json::to_string_pretty(&outs)?)
            }
            "agent_task" => {
                if self.session.llm.is_none() && self.session.decision.is_none() {
                    return Ok(json!({
                        "ok": false,
                        "mode": "direct-zero-key",
                        "message": "MoliPanda is running in direct zero-key MCP mode. Drive the browser directly using goto, fast_page_data, tree, click, fill, scrape_structured, console_logs, network_log, etc. (or set NACE_API_KEY / JEV_API_KEY / GEMINI_API_KEY / OPENROUTER_API_KEY in env or ~/.config/molipanda/.env to enable MoliPanda's built-in sub-agent)."
                    }).to_string());
                }
                let task = args
                    .get("task")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("Missing 'task'"))?;
                let max_steps = args.get("max_steps").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
                self.session.run_prompt(task, max_steps, None).await
            }
            "decide" => {
                let dec = self.session.decision.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("No Drex/Jev/WebJev provider configured inside MoliPanda (running in direct zero-key mode). Drive the browser directly with goto/tree/click/fill, or configure NACE_API_KEY / JEV_API_KEY / WEBJEV_API_KEY in env or ~/.config/molipanda/.env.")
                })?;
                let state = match args.get("state").and_then(|v| v.as_str()) {
                    Some(s) => s.to_string(),
                    None => browser.extract_tree().await?,
                };
                let questions = if let Some(q) = args.get("questions") {
                    q.clone()
                } else if let Some(choices) = args.get("choices") {
                    let q_text = args.get("question").and_then(|v| v.as_str()).unwrap_or("Choose the best option");
                    json!({
                        "decision": {
                            "type": "choice",
                            "instructions": q_text,
                            "criteria": choices
                        }
                    })
                } else {
                    json!({})
                };
                let with_ss = args
                    .get("with_screenshot")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let images = if with_ss {
                    browser
                        .screenshot_base64(false)
                        .await
                        .ok()
                        .map(|b| vec![format!("data:image/png;base64,{}", b)])
                } else {
                    None
                };
                let out = dec.decide_raw(&state, questions, images).await?;
                Ok(serde_json::to_string_pretty(&out)?)
            }
            "headed_info" => Ok(json!({
                "headed_url": self.headed_url,
                "ai_engine": self.session.active_engine_label()
            })
            .to_string()),
            "console_logs" => {
                let level = args.get("level").and_then(|v| v.as_str());
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                let logs = browser.console_logs(level, limit).await?;
                Ok(serde_json::to_string_pretty(&logs)?)
            }
            "network_log" => {
                let filter = args.get("filter").and_then(|v| v.as_str());
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                let reqs = browser.network_log(filter, limit).await?;
                Ok(serde_json::to_string_pretty(&reqs)?)
            }
            "network_body" => {
                let rid = args["request_id"].as_str().unwrap_or("");
                let max_chars = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(8000) as usize;
                let body = browser.network_body(rid, max_chars).await?;
                Ok(serde_json::to_string_pretty(&body)?)
            }
            "network_responses" => {
                let patterns: Vec<String> = args
                    .get("urls")
                    .and_then(|v| v.as_array())
                    .map(|arr| arr.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect())
                    .unwrap_or_default();
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
                let max_body_chars = args.get("max_body_chars").and_then(|v| v.as_u64()).unwrap_or(32000) as usize;
                let parse_json = args.get("parse_json").and_then(|v| v.as_bool()).unwrap_or(true);
                let out = browser.network_responses(&patterns, limit, max_body_chars, parse_json).await?;
                Ok(serde_json::to_string_pretty(&out)?)
            }
            "clear_devtools" => {
                browser.clear_devtools().await?;
                Ok(json!({ "ok": true }).to_string())
            }
            "performance_metrics" => {
                let perf = browser.performance_metrics().await?;
                Ok(serde_json::to_string_pretty(&perf)?)
            }
            "scrape_structured" => {
                let item_sel = args["item_selector"].as_str().unwrap_or("");
                let fields = args.get("fields").and_then(|v| v.as_object()).cloned().unwrap_or_default();
                let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
                let data = browser.scrape_structured(item_sel, &fields, limit).await?;
                Ok(serde_json::to_string_pretty(&data)?)
            }
            "detect_challenge" => {
                let v = browser.detect_challenge().await?;
                Ok(serde_json::to_string_pretty(&v)?)
            }
            "solve_challenge" => {
                let timeout_secs = args.get("timeout_secs").and_then(|v| v.as_u64()).unwrap_or(45);
                let include_token = args
                    .get("include_token")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let opts = crate::solver::SolveOptions {
                    timeout: std::time::Duration::from_secs(timeout_secs.max(5)),
                    ..Default::default()
                };
                let res = crate::solver::solve_if_needed(browser, &opts).await;
                let mut solve_val = serde_json::to_value(&res).unwrap_or(Value::Null);
                if !include_token {
                    if let Some(obj) = solve_val.as_object_mut() {
                        let tok_len = obj
                            .get("token")
                            .and_then(|v| v.as_str())
                            .map(|s| s.len())
                            .unwrap_or(0);
                        obj.insert("token_present".into(), json!(tok_len > 0));
                        obj.insert("token_len".into(), json!(tok_len));
                        if tok_len > 0 {
                            obj.insert("token".into(), json!("[redacted; pass include_token:true for raw token]"));
                        }
                    }
                }
                let ch = browser.detect_challenge().await.ok();
                Ok(json!({ "solve": solve_val, "challenge": ch }).to_string())
            }
            "wait_for_challenge_clear" => {
                let timeout_secs = args.get("timeout_secs").and_then(|v| v.as_u64()).unwrap_or(120);
                let v = self.session.wait_for_challenge_clear(timeout_secs).await?;
                Ok(serde_json::to_string_pretty(&v)?)
            }
            "fast_page_data" => {
                let max_chars = args.get("max_chars").and_then(|v| v.as_u64()).unwrap_or(4000) as usize;
                let v = browser.fast_page_data(max_chars).await?;
                Ok(serde_json::to_string_pretty(&v)?)
            }
            "session_list" => {
                let map = self.sessions.lock().await;
                Ok(serde_json::to_string_pretty(&*map)?)
            }
            other => Err(anyhow::anyhow!("Unknown tool: {}", other)),
        }
    }

    pub async fn serve_stdio(self: Arc<Self>) -> Result<()> {
        let stdin = BufReader::new(tokio::io::stdin());
        let mut lines = stdin.lines();
        let mut stdout = tokio::io::stdout();

        #[cfg(unix)]
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();

        loop {
            let next = tokio::select! {
                res = lines.next_line() => res?,
                _ = tokio::signal::ctrl_c() => None,
                _ = async {
                    #[cfg(unix)]
                    if let Some(ref mut s) = sigterm {
                        s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                    #[cfg(not(unix))]
                    std::future::pending::<()>().await;
                } => None,
            };
            let Some(line) = next else { break; };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(req) = serde_json::from_str::<Value>(trimmed) {
                let rpc_res = tokio::select! {
                    r = self.handle_rpc(req, None) => Some(r),
                    _ = tokio::signal::ctrl_c() => None,
                    _ = async {
                        #[cfg(unix)]
                        if let Some(ref mut s) = sigterm {
                            s.recv().await;
                        } else {
                            std::future::pending::<()>().await;
                        }
                        #[cfg(not(unix))]
                        std::future::pending::<()>().await;
                    } => None,
                };
                let Some(maybe_resp) = rpc_res else { break; };
                if let Some(resp) = maybe_resp {
                    let mut out = serde_json::to_string(&resp)?;
                    out.push('\n');
                    stdout.write_all(out.as_bytes()).await?;
                    stdout.flush().await?;
                }
            }
        }
        Ok(())
    }

    pub async fn serve_http(self: Arc<Self>, host: &str, port: u16) -> Result<()> {
        let app = Router::new()
            .route("/health", get(http_health))
            .route(
                "/mcp",
                post(http_mcp_post)
                    .get(http_mcp_get)
                    .delete(http_mcp_delete)
                    .options(http_mcp_options),
            )
            .with_state(self);

        let listener = TcpListener::bind(format!("{}:{}", host, port)).await?;
        eprintln!(
            "MoliPanda Streamable HTTP MCP listening on http://{}:{}/mcp (health: /health)",
            host, port
        );
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let ctrl_c = async {
                    let _ = tokio::signal::ctrl_c().await;
                };
                #[cfg(unix)]
                let terminate = async {
                    if let Ok(mut sig) = tokio::signal::unix::signal(
                        tokio::signal::unix::SignalKind::terminate(),
                    ) {
                        sig.recv().await;
                    }
                };
                #[cfg(not(unix))]
                let terminate = std::future::pending::<()>();
                tokio::select! {
                    _ = ctrl_c => {},
                    _ = terminate => {},
                }
            })
            .await?;
        Ok(())
    }
}

fn add_cors_headers(headers: &mut HeaderMap) {
    headers.insert("access-control-allow-origin", HeaderValue::from_static("*"));
    headers.insert(
        "access-control-allow-methods",
        HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
    );
    headers.insert(
        "access-control-allow-headers",
        HeaderValue::from_static("Content-Type, Authorization, Mcp-Session-Id, Accept"),
    );
    headers.insert(
        "access-control-expose-headers",
        HeaderValue::from_static("Mcp-Session-Id"),
    );
}

fn check_auth(mcp: &McpServer, headers: &HeaderMap) -> bool {
    let Some(ref expected) = mcp.auth_token else {
        return true;
    };
    let provided = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
        .unwrap_or("");
    provided == expected
}

async fn http_health(State(mcp): State<Arc<McpServer>>) -> impl IntoResponse {
    let has_ai = mcp.session.llm.is_some() || mcp.session.decision.is_some();
    let sessions_cnt = mcp.sessions.lock().await.len();
    let tools_cnt = mcp.tool_definitions().len();
    let mut resp_headers = HeaderMap::new();
    add_cors_headers(&mut resp_headers);
    (
        StatusCode::OK,
        resp_headers,
        Json(json!({
            "ok": true,
            "name": "molipanda",
            "version": env!("CARGO_PKG_VERSION"),
            "mode": if has_ai { "ai-enabled" } else { "direct-zero-key" },
            "engine": mcp.session.active_engine_label(),
            "tools": tools_cnt,
            "sessions": sessions_cnt,
            "headed_url": mcp.headed_url,
        })),
    )
}

async fn http_mcp_options() -> impl IntoResponse {
    let mut resp_headers = HeaderMap::new();
    add_cors_headers(&mut resp_headers);
    (StatusCode::NO_CONTENT, resp_headers)
}

async fn http_mcp_get(State(mcp): State<Arc<McpServer>>, headers: HeaderMap) -> Response {
    let mut resp_headers = HeaderMap::new();
    add_cors_headers(&mut resp_headers);
    if !check_auth(&mcp, &headers) {
        return (StatusCode::UNAUTHORIZED, resp_headers, "Unauthorized").into_response();
    }
    resp_headers.insert("allow", HeaderValue::from_static("POST, DELETE"));
    (StatusCode::METHOD_NOT_ALLOWED, resp_headers).into_response()
}

async fn http_mcp_post(
    State(mcp): State<Arc<McpServer>>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Response {
    let mut resp_headers = HeaderMap::new();
    add_cors_headers(&mut resp_headers);
    if !check_auth(&mcp, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            resp_headers,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }

    let incoming_sid = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let sid = match incoming_sid {
        Some(s) if !s.is_empty() => s,
        _ => Uuid::new_v4().to_string(),
    };

    if let Ok(hv) = HeaderValue::from_str(&sid) {
        resp_headers.insert("mcp-session-id", hv);
    }

    match mcp.handle_rpc(payload, Some(&sid)).await {
        Some(resp_body) => (StatusCode::OK, resp_headers, Json(resp_body)).into_response(),
        // MCP Streamable HTTP spec: notifications return 202 Accepted with no body
        None => (StatusCode::ACCEPTED, resp_headers).into_response(),
    }
}

async fn http_mcp_delete(
    State(mcp): State<Arc<McpServer>>,
    headers: HeaderMap,
) -> Response {
    let mut resp_headers = HeaderMap::new();
    add_cors_headers(&mut resp_headers);
    if !check_auth(&mcp, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            resp_headers,
            Json(json!({ "error": "Unauthorized" })),
        )
            .into_response();
    }
    if let Some(sid) = headers.get("mcp-session-id").and_then(|v| v.to_str().ok()) {
        mcp.close_session(sid).await;
    }
    (StatusCode::OK, resp_headers, Json(json!({ "closed": true }))).into_response()
}

fn tool_def(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required
        }
    })
}
