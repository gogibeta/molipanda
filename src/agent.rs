use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch, Mutex, Notify};
use tokio::time::{timeout_at, Instant};

use crate::cdp::BrowserController;
use crate::decision::DecisionClient;
use crate::llm::{ChatMessage, LlmClient};
use crate::script::{MoliScript, ScriptStep};

const AGENT_SYSTEM_PROMPT: &str = r#"You are MoliPanda, a fast autonomous web browser agent controlling the Moli browser engine.
Respond ONLY with a single valid JSON object (no markdown fences, no extra prose) choosing ONE of these actions:

{"action":"goto","url":"https://..."}
{"action":"new_tab","url":"https://..."}
{"action":"switch_tab","target":"0"}
{"action":"close_tab","target":"0"}
{"action":"tree"}
{"action":"markdown"}
{"action":"click","target":"@1"}
{"action":"fill","target":"@2","value":"hello"}
{"action":"press_key","key":"Enter"}
{"action":"scroll","dx":0,"dy":500}
{"action":"wait","ms":1000}
{"action":"eval","script":"document.title"}
{"action":"get_cookies"}
{"action":"set_cookie","name":"k","value":"v","domain":".example.com"}
{"action":"done","answer":"Your concise final answer for the user"}

Rules:
- Use `tree` first after navigating to see numbered interactive elements like [@1], [@2].
- Prefer clicking/filling by `@id` from the latest `tree` output.
- When the user's goal is complete, immediately return {"action":"done","answer":"..."}."#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentEvent {
    pub kind: String, // "step" | "handoff" | "done" | "error"
    pub step: usize,
    pub engine: String,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    pub detail: String,
}

// A shared banner also reaches clients that open the live view after a CLI/MCP
// task paused. Dropping a cancelled task must release it, too.
struct HandoffBanner<'a>(&'a watch::Sender<Option<String>>);

impl<'a> HandoffBanner<'a> {
    fn show(sender: &'a watch::Sender<Option<String>>, message: String) -> Result<Self> {
        if !sender.send_if_modified(|current| {
            if current.is_some() {
                return false;
            }
            *current = Some(message);
            true
        }) {
            return Err(anyhow!("A verification handoff is already active"));
        }
        Ok(Self(sender))
    }
}

impl Drop for HandoffBanner<'_> {
    fn drop(&mut self) {
        self.0.send_replace(None);
    }
}

#[derive(Debug, PartialEq)]
enum PageState {
    Waiting,
    OriginChanged,
    Ready,
}

struct PageGate {
    origin: Option<url::Origin>,
    candidate: Option<(String, Instant)>,
}

impl PageGate {
    const STABLE: Duration = Duration::from_millis(350);

    fn new(page: &Value) -> Self {
        Self {
            origin: Self::origin(page),
            candidate: None,
        }
    }

    fn origin(page: &Value) -> Option<url::Origin> {
        let url = url::Url::parse(page["url"].as_str()?).ok()?;
        matches!(url.scheme(), "http" | "https").then(|| url.origin())
    }

    fn interval(&self) -> Duration {
        if self.candidate.is_some() {
            Self::STABLE
        } else {
            Duration::from_secs(1)
        }
    }

    fn observe(&mut self, page: &Value, now: Instant) -> PageState {
        let previous = self.candidate.take();
        let Some(origin) = Self::origin(page) else {
            return PageState::Waiting;
        };
        if self.origin.as_ref() != Some(&origin) {
            return PageState::OriginChanged;
        }
        if page["requires_human"] != false || page["page_ready"] != true {
            return PageState::Waiting;
        }
        let url = page["url"].as_str().unwrap_or_default();
        if let Some((last, since)) = previous {
            if last == url {
                if now.duration_since(since) >= Self::STABLE {
                    return PageState::Ready;
                }
                self.candidate = Some((last, since));
                return PageState::Waiting;
            }
        }
        self.candidate = Some((url.into(), now));
        PageState::Waiting
    }
}

pub struct AgentSession {
    pub browser: Arc<BrowserController>,
    pub script: Mutex<MoliScript>,
    pub llm: Option<Arc<LlmClient>>,
    pub decision: Option<Arc<DecisionClient>>,
    pub headed_url: Option<String>,
    pub hitl_resume: Arc<Notify>,
    pub hitl_timeout_secs: u64,
    pub handoff: watch::Sender<Option<String>>,
    pub auto_solve: bool,
}

impl AgentSession {
    pub fn new(
        browser: Arc<BrowserController>,
        llm: Option<Arc<LlmClient>>,
        decision: Option<Arc<DecisionClient>>,
        headed_url: Option<String>,
    ) -> Self {
        let hitl_timeout_secs = std::env::var("MOLIPANDA_HITL_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(180);
        Self {
            browser,
            script: Mutex::new(MoliScript::new(Some(
                "Recorded by molipanda agent".to_string(),
            ))),
            llm,
            decision,
            headed_url,
            hitl_resume: Arc::new(Notify::new()),
            hitl_timeout_secs,
            handoff: watch::channel(None).0,
            auto_solve: std::env::var("MOLIPANDA_AGENT_AUTO_SOLVE")
                .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
                .unwrap_or(true),
        }
    }

    /// Called before each autonomous decision. Only a fresh observation can resume it.
    pub async fn wait_for_human_if_challenged(
        &self,
        step: usize,
        engine: &str,
        events: &Option<mpsc::UnboundedSender<AgentEvent>>,
    ) -> Result<bool> {
        let report = self
            .wait_for_page(self.hitl_timeout_secs, |kind, detail| {
                eprintln!("[{kind}] {detail}");
                emit(
                    events,
                    AgentEvent {
                        kind: kind.into(),
                        step,
                        engine: engine.into(),
                        action: "verification".into(),
                        confidence: None,
                        detail,
                    },
                );
            })
            .await?;
        // A new tab has no page to inspect before the first navigation.
        if report["status"] == "not_ready" && report["url"] == "about:blank" {
            return Ok(false);
        }
        if report["cleared"] != true {
            return Err(anyhow!(
                "Manual takeover required: {}",
                report["status"].as_str().unwrap_or("page unavailable")
            ));
        }
        Ok(report["was_challenged"] == true)
    }

    pub async fn wait_for_challenge_clear(&self, timeout_secs: u64) -> Result<Value> {
        self.wait_for_page(timeout_secs, |_, _| {}).await
    }

    async fn wait_for_page(
        &self,
        timeout_secs: u64,
        event: impl Fn(&str, String),
    ) -> Result<Value> {
        let timeout_secs = timeout_secs.max(1);
        let started = Instant::now();
        let deadline = started
            .checked_add(Duration::from_secs(timeout_secs))
            .ok_or_else(|| anyhow!("Verification timeout is too large"))?;
        let tab = self
            .browser
            .active_tab_id()
            .await
            .ok_or_else(|| anyhow!("No active tab"))?;
        // An action may briefly leave an empty document while the next page loads.
        // Give it a short settling window without adding a delay to ready pages.
        let settle = (started + Duration::from_secs(3)).min(deadline);
        let initial = loop {
            let page = timeout_at(deadline, self.browser.detect_challenge())
                .await
                .map_err(|_| anyhow!("Initial verification check timed out"))??;
            if self.browser.active_tab_id().await.as_ref() != Some(&tab) {
                return Err(anyhow!("Tab changed during verification check"));
            }
            let blocked = page["requires_human"]
                .as_bool()
                .ok_or_else(|| anyhow!("Verification state unavailable"))?;
            if blocked {
                break page;
            }
            let ready = page["page_ready"] == true;
            let blank = page["url"] == "about:blank";
            if ready || blank || Instant::now() >= settle {
                return Ok(json!({
                    "status": if ready { "no_challenge" } else { "not_ready" },
                    "cleared": ready, "was_challenged": false,
                    "waited_ms": started.elapsed().as_millis() as u64,
                    "url": page["url"], "title": page["title"],
                }));
            }
            tokio::time::sleep_until((Instant::now() + Duration::from_millis(150)).min(settle))
                .await;
        };

        // Try the installed solvers before asking the human. A free token keeps
        // the agent autonomous; a failure costs one bounded attempt.
        if self.auto_solve {
            let secs = std::env::var("MOLIPANDA_AGENT_SOLVE_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(30);
            let opts = crate::solver::SolveOptions {
                timeout: Duration::from_secs(secs.max(5)),
                ..crate::solver::SolveOptions::from_env()
            };
            if let Ok(result) = timeout_at(
                (Instant::now() + Duration::from_secs(secs + 20)).min(deadline),
                crate::solver::solve_current(&self.browser, &opts),
            )
            .await
            {
                if result.solved {
                    event("challenge_solved", format!("Auto-solved by {} ({})", result.result, secs));
                    let _ = self.browser.reload().await;
                    if let Ok(page) = timeout_at(deadline, self.browser.detect_challenge()).await.unwrap_or(Ok(Value::Null)) {
                        if page["requires_human"] == false {
                            return Ok(json!({
                                "status": "page_ready", "cleared": true, "was_challenged": true,
                                "solved_by": result.result,
                                "waited_ms": started.elapsed().as_millis() as u64,
                                "url": page["url"], "title": page["title"],
                            }));
                        }
                    }
                } else {
                    event("challenge_solver_failed", result.error.clone().unwrap_or_else(|| result.result.clone()));
                }
            }
        }
        let kind = initial["challenge_type"].as_str().unwrap_or("verification");
        let message = format!(
            "Human verification required ({kind}). Complete the check in this tab and continue to the next page. Waiting up to {timeout_secs}s. {}",
            self.headed_url.as_deref().unwrap_or("")
        );
        let _banner = HandoffBanner::show(&self.handoff, message.clone())?;
        event("challenge_pause", message);

        let mut gate = PageGate::new(&initial);
        let status = loop {
            if Instant::now() >= deadline {
                break "timeout";
            }
            // A button press only requests a fresh sample. It never proves clearance.
            tokio::select! {
                _ = self.hitl_resume.notified() => {},
                _ = tokio::time::sleep_until((Instant::now() + gate.interval()).min(deadline)) => {},
            }
            if Instant::now() >= deadline {
                break "timeout";
            }
            if self.browser.active_tab_id().await.as_ref() != Some(&tab) {
                break "tab_changed";
            }
            let page = match timeout_at(deadline, self.browser.detect_challenge()).await {
                Ok(Ok(page)) => page,
                Ok(Err(_)) => Value::Null, // e.g. execution context lost during navigation
                Err(_) => break "timeout",
            };
            if self.browser.active_tab_id().await.as_ref() != Some(&tab) {
                break "tab_changed";
            }
            match gate.observe(&page, Instant::now()) {
                PageState::Waiting => continue,
                PageState::OriginChanged => break "origin_changed",
                PageState::Ready => {
                    let ms = started.elapsed().as_millis() as u64;
                    event(
                        "challenge_resumed",
                        format!("Verification screen gone after {ms}ms; refreshing page context."),
                    );
                    return Ok(json!({
                        "status": "page_ready", "cleared": true, "was_challenged": true,
                        "resumed_manually": false, "waited_ms": ms,
                        "url": page["url"], "title": page["title"],
                    }));
                }
            }
        };
        event(
            "handoff",
            format!("Verification not confirmed ({status}); manual takeover required."),
        );
        Ok(json!({
            "status": status, "cleared": false, "was_challenged": true,
            "waited_ms": started.elapsed().as_millis() as u64,
            "challenge_type": kind, "headed_url": self.headed_url,
        }))
    }

    pub fn active_engine_label(&self) -> String {
        if let Some(ref d) = self.decision {
            if let Some(ref l) = self.llm {
                return format!("{}:{} + {}", d.cfg.provider.as_str(), d.cfg.model, l.cfg.model);
            }
            return format!("{}:{}", d.cfg.provider.as_str(), d.cfg.model);
        }
        if let Some(ref l) = self.llm {
            return format!("llm:{}", l.cfg.model);
        }
        "manual/slash".to_string()
    }

    pub async fn run_prompt(
        &self,
        input: &str,
        max_steps: usize,
        events: Option<mpsc::UnboundedSender<AgentEvent>>,
    ) -> Result<String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok(String::new());
        }
        if trimmed.starts_with('/') {
            let out = self.run_slash_command(trimmed).await?;
            emit(
                &events,
                AgentEvent {
                    kind: "done".to_string(),
                    step: 1,
                    engine: "slash".to_string(),
                    action: trimmed.to_string(),
                    confidence: None,
                    detail: out.clone(),
                },
            );
            return Ok(out);
        }
        if self.decision.is_some() {
            return self.run_decision_task(trimmed, max_steps, events).await;
        }
        if self.llm.is_some() {
            return self.run_llm_task(trimmed, max_steps, events).await;
        }
        Err(anyhow!(
            "No AI provider configured. Set NACE_API_KEY/DREX_API_BASE (Drex), JEV_API_KEY/WEBJEV_API_BASE (Jev/WebJev), GEMINI_API_KEY, OPENAI_API_KEY, OPENROUTER_API_KEY, or ANTHROPIC_API_KEY — or use /slash commands (/help)."
        ))
    }

    pub async fn run_slash_command(&self, line: &str) -> Result<String> {
        let trimmed = line.trim();
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let rest = parts.next().unwrap_or("").trim();

        match cmd {
            "/help" | "/?" => Ok(concat!(
                "Commands:\n",
                "  /goto <url>                  Navigate active tab\n",
                "  /back | /forward | /reload   History & reload\n",
                "  /tree                        Show numbered [@id] interactive elements\n",
                "  /md                          Extract page Markdown\n",
                "  /click <@id|selector>        Click element\n",
                "  /fill <@id|selector> <val>   Fill input/textarea\n",
                "  /type <text>                 Type raw text\n",
                "  /key <Enter|Tab|Escape|...>  Press key\n",
                "  /scroll <dy>                 Scroll vertically\n",
                "  /eval <js>                   Evaluate JavaScript\n",
                "  /tabs                        List open tabs\n",
                "  /newtab [url]                Open new tab\n",
                "  /switch <index|id>           Switch active tab\n",
                "  /closetab [index|id]         Close tab\n",
                "  /cookies                     List all cookies\n",
                "  /setcookie <k=v> [domain]    Set a cookie\n",
                "  /clearcookies                Clear all cookies\n",
                "  /savecookies <file.json>     Export cookies to JSON\n",
                "  /loadcookies <file.json>     Restore cookies from JSON\n",
                "  /screenshot <file.png>       Save PNG screenshot\n",
                "  /headed                      Start screencast & show headed UI URL\n",
                "  /headless                    Stop screencast\n",
                "  /save <script.ms.json>       Save recorded steps for token-free replay\n",
                "  /history                     Show recorded steps\n",
                "  /engine                      Show active AI/Decision engine\n",
                "  /challenge                   Show detected CAPTCHA/challenge state\n",
                "  /solve [timeout_secs]        Auto-solve a Cloudflare/Turnstile challenge now\n",
                "  /quit                        Exit REPL"
            )
            .to_string()),
            "/engine" => Ok(format!("Active engine: {}", self.active_engine_label())),
            "/console" => {
                let filt = if rest.is_empty() { None } else { Some(rest) };
                let logs = self.browser.console_logs(filt, 40).await?;
                Ok(serde_json::to_string_pretty(&logs)?)
            }
            "/network" => {
                let filt = if rest.is_empty() { None } else { Some(rest) };
                let reqs = self.browser.network_log(filt, 40).await?;
                Ok(serde_json::to_string_pretty(&reqs)?)
            }
            "/perf" => {
                let perf = self.browser.performance_metrics().await?;
                Ok(serde_json::to_string_pretty(&perf)?)
            }
            "/challenge" => {
                let ch = self.browser.detect_challenge().await?;
                Ok(serde_json::to_string_pretty(&ch)?)
            }
            "/solve" | "/cf-solve" => {
                let timeout = rest.parse::<u64>().unwrap_or(45);
                let opts = crate::solver::SolveOptions {
                    timeout: std::time::Duration::from_secs(timeout.max(5)),
                    ..Default::default()
                };
                let res = crate::solver::solve_current(&self.browser, &opts).await;
                Ok(serde_json::to_string_pretty(&res)?)
            }
            "/goto" => {
                if rest.is_empty() {
                    return Err(anyhow!("Usage: /goto <url>"));
                }
                self.browser.goto(rest).await?;
                self.script.lock().await.push(ScriptStep::Goto {
                    url: rest.to_string(),
                });
                let title = self
                    .browser
                    .eval("document.title")
                    .await
                    .ok()
                    .and_then(|v| v.as_str().map(|s| s.to_string()))
                    .unwrap_or_default();
                Ok(format!("Navigated to {} (title: \"{}\")", rest, title))
            }
            "/back" => {
                self.browser.back().await?;
                self.script.lock().await.push(ScriptStep::Back);
                Ok("Navigated back".to_string())
            }
            "/forward" => {
                self.browser.forward().await?;
                self.script.lock().await.push(ScriptStep::Forward);
                Ok("Navigated forward".to_string())
            }
            "/reload" => {
                self.browser.reload().await?;
                self.script.lock().await.push(ScriptStep::Reload);
                Ok("Reloaded page".to_string())
            }
            "/tree" => self.browser.extract_tree().await,
            "/md" | "/markdown" => self.browser.extract_markdown().await,
            "/click" => {
                if rest.is_empty() {
                    return Err(anyhow!("Usage: /click <@id|css-selector>"));
                }
                let res = self.browser.click(rest).await?;
                self.script.lock().await.push(ScriptStep::Click {
                    target: rest.to_string(),
                });
                Ok(format!("Clicked {}: {}", rest, res))
            }
            "/fill" => {
                let mut sp = rest.splitn(2, char::is_whitespace);
                let target = sp.next().unwrap_or("").trim();
                let value = sp.next().unwrap_or("").trim();
                if target.is_empty() {
                    return Err(anyhow!("Usage: /fill <@id|selector> <value>"));
                }
                let res = self.browser.fill(target, value).await?;
                self.script.lock().await.push(ScriptStep::Fill {
                    target: target.to_string(),
                    value: value.to_string(),
                });
                Ok(format!("Filled {}: {}", target, res))
            }
            "/type" => {
                self.browser.type_text(rest).await?;
                self.script.lock().await.push(ScriptStep::Type {
                    text: rest.to_string(),
                });
                Ok(format!("Typed {} chars", rest.len()))
            }
            "/key" => {
                if rest.is_empty() {
                    return Err(anyhow!("Usage: /key <Enter|Tab|Escape|...>"));
                }
                self.browser.press_key(rest).await?;
                self.script.lock().await.push(ScriptStep::PressKey {
                    key: rest.to_string(),
                });
                Ok(format!("Pressed key {}", rest))
            }
            "/scroll" => {
                let dy: f64 = rest.parse().unwrap_or(500.0);
                self.browser.scroll(0.0, dy).await?;
                self.script
                    .lock()
                    .await
                    .push(ScriptStep::Scroll { dx: 0.0, dy });
                Ok(format!("Scrolled by dy={}", dy))
            }
            "/eval" => {
                let v = self.browser.eval(rest).await?;
                self.script.lock().await.push(ScriptStep::Eval {
                    script: rest.to_string(),
                });
                Ok(serde_json::to_string_pretty(&v)?)
            }
            "/tabs" => {
                let tabs = self.browser.list_tabs().await?;
                let active = self.browser.active_tab_id().await.unwrap_or_default();
                let mut out = String::new();
                for (i, t) in tabs.iter().enumerate() {
                    let mark = if t.id == active { "*" } else { " " };
                    out.push_str(&format!(
                        "{} [{}] {} | {} ({})\n",
                        mark,
                        i,
                        &t.id[..t.id.len().min(8)],
                        t.url,
                        t.title
                    ));
                }
                Ok(out)
            }
            "/newtab" => {
                let url = if rest.is_empty() { None } else { Some(rest) };
                let tab = self.browser.new_tab(url).await?;
                self.script.lock().await.push(ScriptStep::NewTab {
                    url: url.map(|s| s.to_string()),
                });
                Ok(format!("Opened tab {} ({})", tab.id, tab.url))
            }
            "/switch" => {
                if rest.is_empty() {
                    return Err(anyhow!("Usage: /switch <index|tab_id>"));
                }
                let tab = self.browser.switch_tab(rest).await?;
                self.script.lock().await.push(ScriptStep::SwitchTab {
                    target: rest.to_string(),
                });
                Ok(format!("Switched to tab {} ({})", tab.id, tab.url))
            }
            "/closetab" => {
                let target = if rest.is_empty() { None } else { Some(rest) };
                let closed = self.browser.close_tab(target).await?;
                self.script.lock().await.push(ScriptStep::CloseTab {
                    target: target.map(|s| s.to_string()),
                });
                Ok(format!("Closed tab {}", closed))
            }
            "/cookies" => {
                let cookies = self.browser.get_cookies().await?;
                Ok(serde_json::to_string_pretty(&cookies)?)
            }
            "/setcookie" => {
                let mut sp = rest.split_whitespace();
                let kv = sp.next().unwrap_or("");
                let domain = sp.next();
                let (k, v) = kv
                    .split_once('=')
                    .ok_or_else(|| anyhow!("Usage: /setcookie name=value [domain]"))?;
                self.browser
                    .set_cookie(k, v, domain, Some("/"), None, None, None)
                    .await?;
                self.script.lock().await.push(ScriptStep::SetCookie {
                    name: k.to_string(),
                    value: v.to_string(),
                    domain: domain.map(|s| s.to_string()),
                    path: Some("/".to_string()),
                    url: None,
                    secure: None,
                    http_only: None,
                });
                Ok(format!("Set cookie {}={}", k, v))
            }
            "/clearcookies" => {
                self.browser.clear_cookies().await?;
                Ok("Cleared all browser cookies".to_string())
            }
            "/savecookies" => {
                let path = if rest.is_empty() {
                    "cookies.json"
                } else {
                    rest
                };
                let n = self.browser.save_cookies_file(Path::new(path)).await?;
                self.script.lock().await.push(ScriptStep::SaveCookies {
                    path: path.to_string(),
                });
                Ok(format!("Saved {} cookies to {}", n, path))
            }
            "/loadcookies" => {
                if rest.is_empty() {
                    return Err(anyhow!("Usage: /loadcookies <cookies.json>"));
                }
                let n = self.browser.load_cookies_file(Path::new(rest)).await?;
                self.script.lock().await.push(ScriptStep::LoadCookies {
                    path: rest.to_string(),
                });
                Ok(format!("Loaded {} cookies from {}", n, rest))
            }
            "/screenshot" => {
                let path = if rest.is_empty() {
                    "screenshot.png"
                } else {
                    rest
                };
                let bytes = self
                    .browser
                    .screenshot_to_file(Path::new(path), false)
                    .await?;
                self.script.lock().await.push(ScriptStep::Screenshot {
                    path: path.to_string(),
                });
                Ok(format!("Saved screenshot to {} ({} bytes)", path, bytes))
            }
            "/headed" => {
                let _ = self.browser.start_screencast().await;
                if let Some(ref url) = self.headed_url {
                    Ok(format!("Headed live-view active at: {}", url))
                } else {
                    Ok("Screencast enabled (pass --headed to start the interactive UI server)"
                        .to_string())
                }
            }
            "/headless" => {
                let _ = self.browser.stop_screencast().await;
                Ok("Screencast paused (pure headless mode)".to_string())
            }
            "/save" => {
                let path = if rest.is_empty() {
                    "session.ms.json"
                } else {
                    rest
                };
                let s = self.script.lock().await;
                s.save_to_file(Path::new(path))?;
                Ok(format!(
                    "Saved {} recorded steps to {} (replay with: molipanda run {})",
                    s.steps.len(),
                    path,
                    path
                ))
            }
            "/history" => {
                let s = self.script.lock().await;
                Ok(serde_json::to_string_pretty(&s.steps)?)
            }
            _ => Err(anyhow!(
                "Unknown command '{}'. Type /help for available commands.",
                cmd
            )),
        }
    }

    /// System-1 decision loop powered by Drex (`drex-latest`/`drex-max-v1.2`/`drex-v2.0`),
    /// TypeSafe Jev, or Lexmount WebJev over `POST /v1/systemone`.
    pub async fn run_decision_task(
        &self,
        task: &str,
        max_steps: usize,
        events: Option<mpsc::UnboundedSender<AgentEvent>>,
    ) -> Result<String> {
        let dec = self
            .decision
            .as_ref()
            .ok_or_else(|| anyhow!("No System-1 decision provider (Drex/Jev/WebJev) configured"))?;
        let engine = format!("{}:{}", dec.cfg.provider.as_str(), dec.cfg.model);

        // If the task contains an explicit URL and we're currently on about:blank, navigate there first
        if let Some(url) = extract_first_url(task) {
            let cur_url = self
                .browser
                .eval("location.href")
                .await
                .ok()
                .and_then(|v| v.as_str().map(|s| s.to_string()))
                .unwrap_or_default();
            if cur_url.is_empty() || cur_url == "about:blank" || !cur_url.contains(&url) {
                emit(
                    &events,
                    AgentEvent {
                        kind: "step".to_string(),
                        step: 0,
                        engine: engine.clone(),
                        action: format!("goto {}", url),
                        confidence: Some(1.0),
                        detail: format!("Opening target URL {}", url),
                    },
                );
                self.browser.goto(&url).await?;
                self.script
                    .lock()
                    .await
                    .push(ScriptStep::Goto { url: url.clone() });
            }
        }

        let mut history: Vec<String> = Vec::new();
        let mut prev_url = String::new();
        let mut prev_elem_set: std::collections::HashSet<String> = std::collections::HashSet::new();
        for step in 1..=max_steps {
            if self.wait_for_human_if_challenged(step, &engine, &events).await? {
                prev_elem_set.clear();
                history.push("Human handoff finished. Reassess the current page before acting.".into());
            }
            let snap = self.browser.extract_snapshot().await?;
            let mut criteria = Map::new();
            criteria.insert(
                "done".to_string(),
                json!("The task is already complete on this page"),
            );
            criteria.insert(
                "scroll_down".to_string(),
                json!("Scroll down to reveal more content or controls"),
            );
            criteria.insert("back".to_string(), json!("Go back to the previous page"));

            let mut elem_lines = Vec::new();
            for el in &snap.elements {
                let mut desc = format!("<{}", el.tag);
                if !el.input_type.is_empty() {
                    desc.push_str(&format!(" type={}", el.input_type));
                }
                if !el.name.is_empty() {
                    desc.push_str(&format!(" name={}", el.name));
                }
                if !el.placeholder.is_empty() {
                    desc.push_str(&format!(" placeholder=\"{}\"", el.placeholder));
                }
                if !el.value.is_empty() {
                    desc.push_str(&format!(" value=\"{}\"", el.value));
                }
                desc.push('>');
                if !el.text.is_empty() {
                    desc.push_str(&format!(" \"{}\"", el.text));
                }
                if !el.href.is_empty() {
                    desc.push_str(&format!(" -> {}", el.href));
                }
                criteria.insert(format!("el_{}", el.id), json!(desc));
                elem_lines.push(format!("[@{}] {}", el.id, desc));
            }

            // Token-saving DOM delta diffing when staying on the same URL
            let (elem_section, snippet_section) = if snap.url == prev_url && !prev_elem_set.is_empty() {
                let changed: Vec<String> = elem_lines
                    .iter()
                    .filter(|l| !prev_elem_set.contains(*l))
                    .cloned()
                    .collect();
                let unchanged_cnt = elem_lines.len().saturating_sub(changed.len());
                let el_txt = if changed.is_empty() {
                    format!("({} unchanged elements; same page)", unchanged_cnt)
                } else {
                    format!(
                        "({} unchanged; {} changed/new):\n{}",
                        unchanged_cnt,
                        changed.len(),
                        changed.join("\n")
                    )
                };
                (el_txt, snap.snippet.chars().take(450).collect::<String>())
            } else {
                (elem_lines.join("\n"), snap.snippet.clone())
            };
            prev_url = snap.url.clone();
            prev_elem_set = elem_lines.iter().cloned().collect();

            let state = format!(
                "Task: {}\nTitle: {}\nURL: {}\nPrevious steps: {}\n\nInteractive Elements:\n{}\n\nPage Text:\n{}",
                task,
                snap.title,
                snap.url,
                if history.is_empty() {
                    "none".to_string()
                } else {
                    history.join(" -> ")
                },
                elem_section,
                snippet_section
            );

            let screenshot_uri = if dec.cfg.multimodal {
                self.browser
                    .screenshot_base64(false)
                    .await
                    .ok()
                    .map(|b64| format!("data:image/png;base64,{}", b64))
            } else {
                None
            };

            let res = dec
                .decide_browser_step(&state, criteria, screenshot_uri)
                .await?;
            let choice = res.next_action.choice.clone();
            let conf = res.next_action.confidence;

            eprintln!(
                "[{} step {}] choice={} conf={:.1}% is_done={:.1}%",
                engine,
                step,
                choice,
                conf * 100.0,
                res.is_done_prob * 100.0
            );

            if res.is_done_prob >= 0.75 || choice == "done" {
                let summary = format!(
                    "Task complete on {} (\"{}\") after {} steps. Snippet: {}",
                    snap.url,
                    snap.title,
                    step,
                    snap.snippet.chars().take(400).collect::<String>()
                );
                emit(
                    &events,
                    AgentEvent {
                        kind: "done".to_string(),
                        step,
                        engine: engine.clone(),
                        action: "done".to_string(),
                        confidence: Some(conf.max(res.is_done_prob)),
                        detail: summary.clone(),
                    },
                );
                return Ok(summary);
            }

            if conf < dec.cfg.confidence_threshold {
                if self.llm.is_some() {
                    emit(
                        &events,
                        AgentEvent {
                            kind: "step".to_string(),
                            step,
                            engine: engine.clone(),
                            action: "escalate_system2".to_string(),
                            confidence: Some(conf),
                            detail: format!(
                                "System-1 confidence {:.1}% < {:.0}%; escalating remaining steps to System-2 LLM",
                                conf * 100.0,
                                dec.cfg.confidence_threshold * 100.0
                            ),
                        },
                    );
                    return self.run_llm_task(task, max_steps.saturating_sub(step).max(3), events).await;
                }
                let msg = format!(
                    "Low confidence ({:.1}% < {:.0}%) for choice '{}'. Paused for human takeover in Headed UI.",
                    conf * 100.0,
                    dec.cfg.confidence_threshold * 100.0,
                    choice
                );
                emit(
                    &events,
                    AgentEvent {
                        kind: "handoff".to_string(),
                        step,
                        engine: engine.clone(),
                        action: choice.clone(),
                        confidence: Some(conf),
                        detail: msg.clone(),
                    },
                );
                return Ok(msg);
            }

            if choice == "scroll_down" {
                self.browser.scroll(0.0, 600.0).await?;
                self.script
                    .lock()
                    .await
                    .push(ScriptStep::Scroll { dx: 0.0, dy: 600.0 });
                history.push("scroll_down".to_string());
                emit(
                    &events,
                    AgentEvent {
                        kind: "step".to_string(),
                        step,
                        engine: engine.clone(),
                        action: "scroll_down".to_string(),
                        confidence: Some(conf),
                        detail: "Scrolled down 600px".to_string(),
                    },
                );
            } else if choice == "back" {
                self.browser.back().await?;
                self.script.lock().await.push(ScriptStep::Back);
                history.push("back".to_string());
                emit(
                    &events,
                    AgentEvent {
                        kind: "step".to_string(),
                        step,
                        engine: engine.clone(),
                        action: "back".to_string(),
                        confidence: Some(conf),
                        detail: "Navigated back".to_string(),
                    },
                );
            } else if let Some(id_str) = choice.strip_prefix("el_") {
                let ref_str = format!("@{}", id_str);
                let el_info = snap
                    .elements
                    .iter()
                    .find(|e| e.id.to_string() == id_str)
                    .cloned();
                let is_text_input = el_info
                    .as_ref()
                    .map(|e| {
                        (e.tag == "input"
                            && !matches!(
                                e.input_type.as_str(),
                                "submit" | "button" | "checkbox" | "radio" | "reset"
                            ))
                            || e.tag == "textarea"
                    })
                    .unwrap_or(false);

                if is_text_input {
                    let field_hint = el_info
                        .as_ref()
                        .map(|e| format!("{} {} {}", e.name, e.placeholder, e.input_type))
                        .unwrap_or_default();
                    let val = self.derive_input_value(task, &field_hint).await;
                    let r = self.browser.fill(&ref_str, &val).await?;
                    self.script.lock().await.push(ScriptStep::Fill {
                        target: ref_str.clone(),
                        value: val.clone(),
                    });
                    history.push(format!("fill({}={})", ref_str, val));
                    emit(
                        &events,
                        AgentEvent {
                            kind: "step".to_string(),
                            step,
                            engine: engine.clone(),
                            action: format!("fill {} \"{}\"", ref_str, val),
                            confidence: Some(conf),
                            detail: r.to_string(),
                        },
                    );
                } else {
                    let r = self.browser.click(&ref_str).await?;
                    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                    self.script.lock().await.push(ScriptStep::Click {
                        target: ref_str.clone(),
                    });
                    history.push(format!("click({})", ref_str));
                    emit(
                        &events,
                        AgentEvent {
                            kind: "step".to_string(),
                            step,
                            engine: engine.clone(),
                            action: format!("click {}", ref_str),
                            confidence: Some(conf),
                            detail: r.to_string(),
                        },
                    );
                }
            }
        }

        Err(anyhow!(
            "Decision loop reached max steps ({}) without completing task",
            max_steps
        ))
    }

    async fn derive_input_value(&self, task: &str, field_hint: &str) -> String {
        // Use text-helper LLM if available (WebJev/Drex hybrid pattern)
        if let Some(ref llm) = self.llm {
            let prompt = format!(
                "Task: {}\nTarget input field: {}\nReturn ONLY the exact text string to type into this field, with no quotes or explanation.",
                task, field_hint
            );
            if let Ok(ans) = llm
                .complete(
                    "Extract only the exact string value to fill into the requested web form field.",
                    &[ChatMessage {
                        role: "user".to_string(),
                        content: prompt,
                    }],
                )
                .await
            {
                let trimmed = ans.trim().trim_matches('"').trim_matches('\'').to_string();
                if !trimmed.is_empty() {
                    return trimmed;
                }
            }
        }
        // Fallback heuristic: look for key=value or "quoted" token matching field hint
        let lower_hint = field_hint.to_lowercase();
        for tok in task.split_whitespace() {
            if let Some((k, v)) = tok.split_once('=') {
                if lower_hint.contains(&k.to_lowercase()) {
                    return v.trim_matches(|c| c == '"' || c == '\'' || c == ',').to_string();
                }
            }
            if let Some((k, v)) = tok.split_once(':') {
                if !tok.starts_with("http") && lower_hint.contains(&k.to_lowercase()) {
                    return v.trim_matches(|c| c == '"' || c == '\'' || c == ',').to_string();
                }
            }
        }
        if let (Some(a), Some(b)) = (task.find('"'), task.rfind('"')) {
            if b > a + 1 {
                return task[a + 1..b].to_string();
            }
        }
        "admin".to_string()
    }

    pub async fn run_llm_task(
        &self,
        task: &str,
        max_steps: usize,
        events: Option<mpsc::UnboundedSender<AgentEvent>>,
    ) -> Result<String> {
        let llm = self.llm.as_ref().ok_or_else(|| {
            anyhow!("No LLM API key configured. Set GEMINI_API_KEY, OPENAI_API_KEY, OPENROUTER_API_KEY, ANTHROPIC_API_KEY, or use slash commands (/help).")
        })?;
        let engine = format!("llm:{}", llm.cfg.model);

        let mut messages = vec![ChatMessage {
            role: "user".to_string(),
            content: format!("Task: {}", task),
        }];

        for step in 1..=max_steps {
            if self.wait_for_human_if_challenged(step, &engine, &events).await? {
                let tree = self.browser.extract_tree().await?;
                messages.push(ChatMessage {
                    role: "user".into(),
                    content: format!(
                        "Human handoff finished. Check the current page before acting; do not repeat completed steps.\nObservation:\n{}",
                        tree.chars().take(6000).collect::<String>()
                    ),
                });
            }
            let reply = llm.complete(AGENT_SYSTEM_PROMPT, &messages).await?;
            let cleaned = match extract_json_object(&reply) {
                Ok(c) => c,
                Err(_) if !reply.trim().is_empty() => {
                    let ans = reply.trim().to_string();
                    emit(
                        &events,
                        AgentEvent {
                            kind: "done".to_string(),
                            step,
                            engine: engine.clone(),
                            action: "done".to_string(),
                            confidence: None,
                            detail: ans.clone(),
                        },
                    );
                    return Ok(ans);
                }
                Err(e) => return Err(e),
            };
            let action_val: Value = serde_json::from_str(&cleaned)
                .map_err(|e| anyhow!("Model did not return valid JSON ({}): {}", e, reply))?;

            let action = action_val
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            eprintln!("[step {}] action={}", step, cleaned);

            let obs = match action {
                "done" => {
                    let ans = action_val
                        .get("answer")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Done")
                        .to_string();
                    emit(
                        &events,
                        AgentEvent {
                            kind: "done".to_string(),
                            step,
                            engine: engine.clone(),
                            action: "done".to_string(),
                            confidence: None,
                            detail: ans.clone(),
                        },
                    );
                    return Ok(ans);
                }
                "goto" => {
                    let url = action_val["url"].as_str().unwrap_or("");
                    self.browser.goto(url).await?;
                    self.script.lock().await.push(ScriptStep::Goto {
                        url: url.to_string(),
                    });
                    emit(
                        &events,
                        AgentEvent {
                            kind: "step".to_string(),
                            step,
                            engine: engine.clone(),
                            action: format!("goto {}", url),
                            confidence: None,
                            detail: format!("Navigated to {}", url),
                        },
                    );
                    self.browser.extract_tree().await?
                }
                "new_tab" => {
                    let url = action_val.get("url").and_then(|v| v.as_str());
                    let tab = self.browser.new_tab(url).await?;
                    self.script.lock().await.push(ScriptStep::NewTab {
                        url: url.map(|s| s.to_string()),
                    });
                    emit(
                        &events,
                        AgentEvent {
                            kind: "step".to_string(),
                            step,
                            engine: engine.clone(),
                            action: format!("new_tab {}", tab.url),
                            confidence: None,
                            detail: format!("Opened tab {}", tab.id),
                        },
                    );
                    json!({ "opened_tab": tab }).to_string()
                }
                "switch_tab" => {
                    let target = action_val["target"].as_str().unwrap_or("0");
                    let tab = self.browser.switch_tab(target).await?;
                    self.script.lock().await.push(ScriptStep::SwitchTab {
                        target: target.to_string(),
                    });
                    json!({ "active_tab": tab }).to_string()
                }
                "close_tab" => {
                    let target = action_val.get("target").and_then(|v| v.as_str());
                    let closed = self.browser.close_tab(target).await?;
                    self.script.lock().await.push(ScriptStep::CloseTab {
                        target: target.map(|s| s.to_string()),
                    });
                    json!({ "closed": closed }).to_string()
                }
                "tree" => self.browser.extract_tree().await?,
                "markdown" => self.browser.extract_markdown().await?,
                "click" => {
                    let target = action_val["target"].as_str().unwrap_or("");
                    let r = self.browser.click(target).await?;
                    self.script.lock().await.push(ScriptStep::Click {
                        target: target.to_string(),
                    });
                    emit(
                        &events,
                        AgentEvent {
                            kind: "step".to_string(),
                            step,
                            engine: engine.clone(),
                            action: format!("click {}", target),
                            confidence: None,
                            detail: r.to_string(),
                        },
                    );
                    format!(
                        "Click ok: {}\n{}",
                        r,
                        self.browser.extract_tree().await.unwrap_or_default()
                    )
                }
                "fill" => {
                    let target = action_val["target"].as_str().unwrap_or("");
                    let value = action_val["value"].as_str().unwrap_or("");
                    let r = self.browser.fill(target, value).await?;
                    self.script.lock().await.push(ScriptStep::Fill {
                        target: target.to_string(),
                        value: value.to_string(),
                    });
                    emit(
                        &events,
                        AgentEvent {
                            kind: "step".to_string(),
                            step,
                            engine: engine.clone(),
                            action: format!("fill {}", target),
                            confidence: None,
                            detail: r.to_string(),
                        },
                    );
                    format!("Fill ok: {}", r)
                }
                "press_key" => {
                    let key = action_val["key"].as_str().unwrap_or("Enter");
                    self.browser.press_key(key).await?;
                    self.script.lock().await.push(ScriptStep::PressKey {
                        key: key.to_string(),
                    });
                    format!("Pressed {}", key)
                }
                "scroll" => {
                    let dx = action_val.get("dx").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let dy = action_val
                        .get("dy")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(500.0);
                    self.browser.scroll(dx, dy).await?;
                    self.script.lock().await.push(ScriptStep::Scroll { dx, dy });
                    "Scrolled".to_string()
                }
                "wait" => {
                    let ms = action_val
                        .get("ms")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(1000);
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                    self.script.lock().await.push(ScriptStep::Wait { ms });
                    format!("Waited {}ms", ms)
                }
                "eval" => {
                    let js = action_val["script"].as_str().unwrap_or("");
                    let v = self.browser.eval(js).await?;
                    self.script.lock().await.push(ScriptStep::Eval {
                        script: js.to_string(),
                    });
                    v.to_string()
                }
                "get_cookies" => {
                    let c = self.browser.get_cookies().await?;
                    serde_json::to_string(&c)?
                }
                "set_cookie" => {
                    let name = action_val["name"].as_str().unwrap_or("");
                    let value = action_val["value"].as_str().unwrap_or("");
                    let domain = action_val.get("domain").and_then(|v| v.as_str());
                    self.browser
                        .set_cookie(name, value, domain, Some("/"), None, None, None)
                        .await?;
                    "Cookie set".to_string()
                }
                other => format!(
                    "Unknown action '{}'. Use one of the documented JSON actions.",
                    other
                ),
            };

            messages.push(ChatMessage {
                role: "assistant".to_string(),
                content: cleaned,
            });
            messages.push(ChatMessage {
                role: "user".to_string(),
                content: format!(
                    "Observation:\n{}",
                    obs.chars().take(6000).collect::<String>()
                ),
            });
        }

        Err(anyhow!(
            "Reached max steps ({}) without finishing task",
            max_steps
        ))
    }

    pub async fn run_repl(&self) -> Result<()> {
        println!(
            "MoliPanda REPL ready [engine: {}]. Type /help for commands, or enter a plain-English task.",
            self.active_engine_label()
        );
        if let Some(ref url) = self.headed_url {
            println!("Headed interactive UI: {}", url);
        }
        let stdin = io::stdin();
        let mut line = String::new();
        loop {
            print!("molipanda> ");
            let _ = io::stdout().flush();
            line.clear();
            let n = stdin.read_line(&mut line)?;
            if n == 0 {
                break;
            }
            let input = line.trim();
            if input.is_empty() {
                continue;
            }
            if input == "/quit" || input == "/exit" {
                break;
            }
            match self.run_prompt(input, 20, None).await {
                Ok(out) => println!("{}", out),
                Err(e) => eprintln!("Error: {}", e),
            }
        }
        Ok(())
    }
}

fn emit(tx: &Option<mpsc::UnboundedSender<AgentEvent>>, ev: AgentEvent) {
    if let Some(ref ch) = tx {
        let _ = ch.send(ev);
    }
}

fn extract_json_object(s: &str) -> Result<String> {
    let trimmed = s.trim();
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if end >= start {
            return Ok(trimmed[start..=end].to_string());
        }
    }
    Err(anyhow!("No JSON object found in model output"))
}

fn extract_first_url(s: &str) -> Option<String> {
    for tok in s.split_whitespace() {
        let clean = tok.trim_matches(|c: char| matches!(c, ',' | '.' | ')' | '(' | '"' | '\'' | ';'));
        if clean.starts_with("http://") || clean.starts_with("https://") {
            return Some(clean.to_string());
        }
    }
    None
}

#[cfg(test)]
mod handoff_tests {
    use super::*;
    use axum::{extract::ws::WebSocketUpgrade, routing::get, Json, Router};

    fn sample(blocked: bool) -> Value {
        json!({
            "url": "https://example.invalid/form", "title": "Form",
            "challenge_type": "turnstile", "requires_human": blocked, "page_ready": true
        })
    }

    #[test]
    fn interrupted_or_unrelated_observations_do_not_resume() {
        let start = Instant::now();
        let clear = sample(false);
        let mut gate = PageGate::new(&sample(true));
        for interruption in [
            Value::Null,
            sample(true),
            json!({"url": "about:blank", "requires_human": false, "page_ready": true}),
            json!({"url": clear["url"], "requires_human": false, "page_ready": false}),
            json!({"url": clear["url"], "page_ready": true}),
        ] {
            assert_eq!(gate.observe(&clear, start), PageState::Waiting);
            assert_eq!(
                gate.observe(&interruption, start + PageGate::STABLE),
                PageState::Waiting
            );
        }
        let mut other = clear.clone();
        other["url"] = json!("https://other.invalid/");
        assert_eq!(gate.observe(&other, start), PageState::OriginChanged);
        assert_eq!(gate.observe(&clear, start), PageState::Waiting);
        assert_eq!(gate.observe(&clear, start), PageState::Waiting);
        let mut next = clear.clone();
        next["url"] = json!("https://example.invalid/next");
        assert_eq!(
            gate.observe(&next, start + PageGate::STABLE),
            PageState::Waiting
        );
        assert_eq!(
            gate.observe(&next, start + PageGate::STABLE * 2),
            PageState::Ready
        );
    }

    // Exercise real CDP requests over loopback, with no engine, provider, or credentials.
    async fn session(page: watch::Receiver<Value>) -> AgentSession {
        use crate::llm::{LlmConfig, LlmProvider};

        let app = Router::new()
            .route(
                "/chat/completions",
                axum::routing::post(|Json(body): Json<Value>| async move {
                    // Echo the actual observation received by the model, not the page fixture.
                    let messages = body["messages"].as_array().unwrap();
                    let answer = &messages.last().unwrap()["content"];
                    let reply = json!({"action":"done", "answer":answer}).to_string();
                    Json(json!({"choices":[{"message":{"content":reply}}]}))
                }),
            )
            .route(
                "/json/list",
                get(|| async { Json(json!([{"id":"a"}, {"id":"b"}])) }),
            )
            .route(
                "/devtools/page/{id}",
                get(move |ws: WebSocketUpgrade| async move {
                    ws.on_upgrade(move |mut socket| async move {
                        use axum::extract::ws::Message;
                        while let Some(Ok(Message::Text(text))) = socket.recv().await {
                            let req: Value = serde_json::from_str(&text).unwrap();
                            let result = if req["method"] == "Runtime.evaluate" {
                                let expression = req["params"]["expression"].as_str().unwrap();
                                let value = if expression.contains("requires_human") {
                                    page.borrow().clone()
                                } else if page.borrow()["requires_human"] == false {
                                    json!("Fresh page: order confirmed")
                                } else {
                                    json!("Stale verification screen")
                                };
                                json!({"result": {"value": value}})
                            } else {
                                json!({})
                            };
                            let reply = json!({"id": req["id"], "result": result});
                            if socket
                                .send(Message::Text(reply.to_string().into()))
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let browser = BrowserController::connect(format!("http://{addr}"))
            .await
            .unwrap();
        let llm = LlmClient::new(LlmConfig {
            provider: LlmProvider::OpenAiCompat,
            base_url: format!("http://{addr}"),
            api_key: "local-fixture".into(),
            model: "fixture".into(),
        })
        .unwrap();
        let mut session = AgentSession::new(Arc::new(browser), Some(Arc::new(llm)), None, None);
        // The fixture models only the human wait; solver attempts are covered elsewhere.
        session.auto_solve = false;
        session
    }

    #[tokio::test]
    async fn recheck_cannot_resume_the_agent_until_the_page_clears() {
        let (page, rx) = watch::channel(sample(true));
        let sess = session(rx).await;
        let (tx, mut events) = mpsc::unbounded_channel();
        let wait = sess.run_llm_task("Read the order status", 1, Some(tx));
        tokio::pin!(wait);
        tokio::select! {
            event = events.recv() => assert_eq!(event.unwrap().kind, "challenge_pause"),
            result = &mut wait => panic!("unexpected early return: {result:?}"),
        }
        assert!(sess.handoff.subscribe().borrow().is_some());
        sess.hitl_resume.notify_waiters();
        assert!(tokio::time::timeout(Duration::from_millis(100), &mut wait)
            .await
            .is_err());
        assert!(events.try_recv().is_err());
        page.send_replace(sample(false));
        sess.hitl_resume.notify_waiters();
        let answer = tokio::time::timeout(Duration::from_secs(3), wait)
            .await
            .unwrap()
            .unwrap();
        assert!(answer.contains("Fresh page: order confirmed"));
        assert!(!answer.contains("Stale verification screen"));
        assert_eq!(events.recv().await.unwrap().kind, "challenge_resumed");
        assert!(sess.handoff.borrow().is_none());
        let ordinary = sess.wait_for_challenge_clear(1).await.unwrap();
        assert_eq!(ordinary["status"], "no_challenge");
        assert_eq!(ordinary["was_challenged"], false);

        page.send_replace(
            json!({"url":"about:blank", "page_ready": false, "requires_human": false}),
        );
        let blank = sess.wait_for_challenge_clear(1).await.unwrap();
        assert_eq!(blank["status"], "not_ready");
        assert_eq!(blank["cleared"], false);
        page.send_replace(Value::Null);
        assert!(sess.wait_for_challenge_clear(1).await.is_err());
    }

    #[tokio::test]
    async fn mcp_timeout_tab_change_and_cancellation_release_banner() {
        let (page, rx) = watch::channel(sample(true));
        let sess = session(rx).await;
        let timed_out = sess.wait_for_challenge_clear(1).await.unwrap();
        assert_eq!(timed_out["status"], "timeout");
        assert_eq!(timed_out["cleared"], false);
        assert!(sess.handoff.borrow().is_none());
        assert!(
            tokio::time::timeout(Duration::from_millis(100), sess.wait_for_challenge_clear(5))
                .await
                .is_err()
        );
        assert!(sess.handoff.borrow().is_none());

        let mut banner = sess.handoff.subscribe();
        let change_tab = async {
            banner.changed().await.unwrap();
            sess.browser.attach_tab("b").await.unwrap();
            page.send_replace(sample(false));
            sess.hitl_resume.notify_waiters();
        };
        let (result, ()) = tokio::join!(sess.wait_for_challenge_clear(3), change_tab);
        let result = result.unwrap();
        assert_eq!(result["status"], "tab_changed");
        assert_eq!(result["cleared"], false);
        assert!(sess.handoff.borrow().is_none());
    }
}
