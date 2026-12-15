mod agent;
mod cdp;
mod captcha_api;
mod cfsolve;
mod decision;
mod engine;
mod env_loader;
mod integrate;
mod media_browser;
mod stream;
mod headed_ui;
mod llm;
mod mcp;
mod moli;
mod script;
mod setup;
mod sidecar;
mod solver;
mod stealth;

use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

use crate::agent::AgentSession;
use crate::cdp::BrowserController;
use crate::decision::{DecisionClient, DecisionConfig};
use crate::headed_ui::start_headed_ui;
use crate::llm::{LlmClient, LlmConfig};
use crate::mcp::McpServer;
use crate::engine::{EngineMode, EngineRouter};
use crate::media_browser::{MediaBrowserConfig, MediaBrowserProcess, MediaDisplayMode};
use crate::moli::{MoliLaunchConfig, MoliProcess};
use crate::stream::StreamManager;
use crate::script::MoliScript;

#[derive(Parser, Debug)]
#[command(
    name = "molipanda",
    version,
    about = "Pure-Rust AI browser built on Moli: anti-detect stealth, Drex/Jev/WebJev/LLM agent mode + replay, headed live-view with inline AI prompt, and stdio/HTTP MCP"
)]
struct Cli {
    #[command(flatten)]
    browser: BrowserOpts,

    #[command(flatten)]
    ai: AiOpts,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Args, Debug, Clone)]
struct BrowserOpts {
    /// Path to moli binary (auto-detected if omitted)
    #[arg(long, global = true)]
    moli_bin: Option<PathBuf>,

    /// Enable headed interactive live-view UI server (human + AI control)
    #[arg(long, global = true)]
    headed: bool,

    /// Port for the headed interactive live-view UI (0 = auto)
    #[arg(long, global = true, default_value_t = 9228)]
    ui_port: u16,

    /// Host to bind the headed UI server
    #[arg(long, global = true, default_value = "127.0.0.1")]
    ui_host: String,

    /// Disable built-in anti-detect stealth script injection
    #[arg(long, global = true)]
    no_stealth: bool,

    /// Persistent profile directory (preserves logins, cookies, localStorage, IndexedDB)
    #[arg(short = 'P', long, global = true)]
    profile_dir: Option<PathBuf>,

    /// HTTP/HTTPS/SOCKS5 proxy URL
    #[arg(long, global = true)]
    proxy: Option<String>,

    /// Load initial Netscape/header cookie file into Moli
    #[arg(long, global = true)]
    cookie_file: Option<PathBuf>,

    /// Export cookies to Netscape cookie jar on shutdown
    #[arg(long, global = true)]
    cookie_jar: Option<PathBuf>,

    /// Custom User-Agent override
    #[arg(long, global = true)]
    user_agent: Option<String>,

    /// Load images/fonts/media even in headless mode
    #[arg(long, global = true)]
    resources: bool,

    /// Disable the automatic Cloudflare / Turnstile solver
    #[arg(long, global = true)]
    no_auto_solve: bool,

    /// Solver timeout in seconds (default 45)
    #[arg(long, global = true, default_value_t = 45)]
    solver_timeout: u64,

    /// Maximum widget clicks before giving up (default 8)
    #[arg(long, global = true, default_value_t = 8)]
    solver_clicks: u32,

    /// Engine routing mode: auto (Moli default + automatic Chromium fallback for Meet/YouTube/unsupported pages), moli (Tier 1 only), or media (Tier 3 hardened Chromium)
    #[arg(long, global = true, env = "MOLIPANDA_ENGINE", default_value = "auto")]
    engine: String,

    /// Path to Chromium / ungoogled-chromium binary for Tier 3 Media/Fallback mode
    #[arg(long, global = true, env = "MOLIPANDA_CHROME_BIN")]
    chrome_bin: Option<PathBuf>,

    /// Launch Tier 3 Media Browser inside an isolated Xvfb virtual display (for OBS / C++ / FFmpeg screen capture)
    #[arg(long, global = true)]
    xvfb: bool,

    /// Create an isolated PulseAudio/PipeWire null sink for Tier 3 Media Browser audio capture
    #[arg(long, global = true)]
    audio_sink: bool,

    /// Launch Tier 3 Media Browser as a real native OS window on current desktop
    #[arg(long, global = true)]
    native_window: bool,

    /// Window resolution WxH for Tier 3 Media Browser (e.g. 1280x720 or 1920x1080)
    #[arg(long, global = true, default_value = "1280x720")]
    window_size: String,

    /// Enable kiosk fullscreen mode on Tier 3 Media Browser (when using --xvfb or --native-window)
    #[arg(long, global = true)]
    kiosk: bool,

    /// Navigation wait strategy: domcontentloaded (fast default), load, networkidle, or commit
    #[arg(long, global = true, env = "MOLIPANDA_WAIT_UNTIL", default_value = "domcontentloaded")]
    wait_until: String,

    /// Block common analytics/ad trackers via CDP Network.setBlockedURLs
    #[arg(long, global = true, env = "MOLIPANDA_BLOCK_TRACKERS")]
    block_trackers: bool,

    /// Override browser timezone via CDP Emulation.setTimezoneOverride (e.g. America/New_York)
    #[arg(long, global = true, env = "MOLIPANDA_TIMEZONE")]
    timezone: Option<String>,
}

#[derive(Args, Debug, Clone)]
struct AiOpts {
    /// AI / Decision provider: drex, jev, webjev, gemini, openai, openrouter, anthropic, ollama
    #[arg(long, global = true)]
    provider: Option<String>,

    /// Model name override (e.g. drex-latest, drex-max-v1.2, jev-1.14, WebJev-35B-A3B, gemini-2.5-flash)
    #[arg(long, global = true)]
    model: Option<String>,

    /// Custom API base URL (for self-hosted Drex/WebJev /v1/systemone or OpenAI-compatible server)
    #[arg(long, global = true)]
    base_url: Option<String>,

    /// Minimum confidence threshold (0.0-1.0) for Drex/Jev/WebJev before pausing for human takeover
    #[arg(long, global = true, default_value_t = 0.45)]
    confidence_threshold: f64,
}

impl BrowserOpts {
    fn solver_options(&self) -> solver::SolveOptions {
        solver::SolveOptions {
            timeout: std::time::Duration::from_secs(self.solver_timeout.max(5)),
            max_clicks: self.solver_clicks.max(1),
            ..Default::default()
        }
    }

    fn auto_solve(&self) -> bool {
        !self.no_auto_solve
    }

    fn to_moli_config(&self, port: u16) -> MoliLaunchConfig {
        MoliLaunchConfig {
            moli_bin: self.moli_bin.clone(),
            host: "127.0.0.1".to_string(),
            port,
            headed: self.headed,
            stealth: !self.no_stealth,
            profile_dir: self.profile_dir.clone(),
            proxy: self.proxy.clone(),
            cookie_file: self.cookie_file.clone(),
            cookie_jar: self.cookie_jar.clone(),
            user_agent: self.user_agent.clone(),
            load_resources: self.resources || self.headed,
            ..Default::default()
        }
    }

    fn engine_mode(&self) -> EngineMode {
        EngineMode::parse(&self.engine)
    }

    fn to_media_config(&self, port: u16) -> MediaBrowserConfig {
        let (width, height) = self
            .window_size
            .split_once('x')
            .or_else(|| self.window_size.split_once('X'))
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .unwrap_or((1280, 720));
        let display_mode = if self.xvfb {
            MediaDisplayMode::VirtualDisplay
        } else if self.native_window {
            MediaDisplayMode::NativeWindow
        } else {
            MediaDisplayMode::Headless
        };
        MediaBrowserConfig {
            chrome_bin: self.chrome_bin.clone(),
            host: "127.0.0.1".to_string(),
            port,
            display_mode,
            width,
            height,
            audio_sink: self.audio_sink,
            kiosk: self.kiosk,
            profile_dir: self.profile_dir.as_ref().map(|p| p.join("media_profile")),
            proxy: self.proxy.clone(),
            user_agent: self.user_agent.clone(),
            ..Default::default()
        }
    }
}

impl AiOpts {
    fn build_clients(&self, no_llm: bool) -> Result<(Option<Arc<LlmClient>>, Option<Arc<DecisionClient>>)> {
        if no_llm {
            return Ok((None, None));
        }
        let decision = match DecisionConfig::from_env(
            self.provider.as_deref(),
            self.model.as_deref(),
            self.base_url.as_deref(),
            self.confidence_threshold,
        ) {
            Some(cfg) => Some(Arc::new(DecisionClient::new(cfg)?)),
            None => None,
        };

        // If user explicitly picked a System-1 decision provider, only also load LLM if an LLM key exists in env (as optional text helper)
        let provider_lower = self.provider.as_deref().map(|s| s.to_lowercase());
        let llm_provider_override = match provider_lower.as_deref() {
            Some("drex") | Some("nace") | Some("jev") | Some("webjev") | Some("openrouter-drex") | Some("openrouter-jev") => None,
            other => other,
        };
        let llm_model_override = if decision.is_some() {
            None
        } else {
            self.model.as_deref()
        };
        let llm_base_override = if decision.is_some() {
            None
        } else {
            self.base_url.as_deref()
        };

        let llm = match LlmConfig::from_env(
            llm_provider_override,
            llm_model_override,
            llm_base_override,
        ) {
            Some(cfg) => Some(Arc::new(LlmClient::new(cfg)?)),
            None => None,
        };

        Ok((llm, decision))
    }
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Interactive AI agent mode (Drex/Jev/WebJev/LLM + slash commands + /save script replay)
    Agent {
        /// Run a single plain-English task and exit
        #[arg(long)]
        task: Option<String>,

        /// Start directly in manual REPL mode without an LLM/Decision model
        #[arg(long)]
        no_llm: bool,

        /// Auto-save recorded script to this path on exit
        #[arg(long)]
        save: Option<PathBuf>,

        /// Maximum steps for --task
        #[arg(long, default_value_t = 20)]
        max_steps: usize,
    },

    /// Replay a saved MoliScript (.ms.json) deterministically with zero LLM tokens
    Run {
        /// Path to .ms.json script file
        script: PathBuf,
    },

    /// Start native MCP server (stdio by default, or multi-session HTTP with --port)
    Mcp {
        /// Serve MCP over HTTP on this port instead of stdio
        #[arg(long)]
        port: Option<u16>,

        /// Host to bind HTTP MCP server
        #[arg(long, default_value = "127.0.0.1")]
        host: String,

        /// Comma-separated allowlist of MCP tool names (e.g. goto,tree,click)
        #[arg(long)]
        tools: Option<String>,

        /// Force zero-key direct browser MCP mode (hides built-in agent_task/decide tools so external agents like OpenCode/Rakazo drive directly)
        #[arg(long, alias = "direct")]
        no_llm: bool,

        /// Optional Bearer token for HTTP MCP (/mcp); also reads MOLIPANDA_MCP_TOKEN
        #[arg(long)]
        auth_token: Option<String>,
    },

    /// Print or write zero-key MCP integration configs for OpenCode, Rakazo, Claude, or Cursor
    Integrate {
        /// Target client: opencode, rakazo, claude, cursor, or all
        #[arg(default_value = "all")]
        target: String,

        /// Generate Streamable HTTP MCP config for this port instead of stdio
        #[arg(long)]
        http_port: Option<u16>,

        /// Write/merge the OpenCode config directly into ~/.config/opencode/opencode.json
        #[arg(long)]
        write: bool,
    },

    /// Start Moli CDP server + optional headed interactive UI and keep running
    Serve {
        /// CDP port
        #[arg(short, long, default_value_t = 9222)]
        port: u16,
    },

    /// Detect and automatically solve a Cloudflare / Turnstile challenge on a URL
    Solve {
        /// URL to open and solve
        url: String,

        /// Override solver timeout in seconds
        #[arg(long)]
        timeout: Option<u64>,

        /// Print the final page title and URL after solving
        #[arg(long)]
        json: bool,
    },

    /// Quick one-shot fetch: dump markdown, tree, cookies, or screenshot
    Fetch {
        /// URL to fetch
        url: String,

        /// Output mode: markdown, tree, cookies, html, title
        #[arg(long, default_value = "markdown")]
        dump: String,

        /// Save PNG screenshot to path
        #[arg(long)]
        screenshot: Option<PathBuf>,

        /// Load cookies JSON before navigating
        #[arg(long)]
        load_cookies: Option<PathBuf>,

        /// Save cookies JSON after navigating
        #[arg(long)]
        save_cookies: Option<PathBuf>,
    },

    /// Tier 2 zero-browser direct media fast-path (~40-80 MB RAM): inspect, play, record, or RTMP relay YouTube/HLS/MP4
    Stream {
        /// Action: inspect, play, record, or relay
        action: String,

        /// Source video or live stream URL
        url: String,

        /// Output file path (for record) or RTMP/RTMPS URL (for relay)
        #[arg(short = 'o', long)]
        output: Option<String>,

        /// Quality preset: best, 1080p, 720p, 480p, or audio
        #[arg(short = 'q', long, default_value = "best")]
        quality: String,
    },

    /// Verify Moli binary, stealth injection, and system readiness
    Setup {
        /// Build the solver when it is missing (needs bash, git, cargo, cmake, nasm)
        #[arg(long)]
        install_cfsolve: bool,

        /// Solve a live widget to prove the installation works
        #[arg(long)]
        verify: bool,
    },

    Doctor,
}

#[tokio::main]
async fn main() -> Result<()> {
    env_loader::load_optional_env();
    let cli = Cli::parse();

    // Interactive and MCP navigation must return control for human handoff.
    let auto_solve = cli.browser.auto_solve()
        && !matches!(cli.command, Commands::Agent { .. } | Commands::Mcp { .. } | Commands::Serve { .. });
    std::env::set_var("MOLIPANDA_AUTO_SOLVE", if auto_solve { "1" } else { "0" });
    std::env::set_var("MOLIPANDA_WAIT_UNTIL", &cli.browser.wait_until);
    if cli.browser.block_trackers {
        std::env::set_var("MOLIPANDA_BLOCK_TRACKERS", "1");
    }
    if let Some(ref tz) = cli.browser.timezone {
        std::env::set_var("MOLIPANDA_TIMEZONE", tz);
    }
    std::env::set_var(
        "MOLIPANDA_SOLVER_TIMEOUT_SECS",
        cli.browser.solver_timeout.max(5).to_string(),
    );
    if !matches!(&cli.command, Commands::Setup { .. } | Commands::Doctor | Commands::Integrate { .. } | Commands::Stream { .. }) {
        crate::setup::hint_if_missing();
    }
    std::env::set_var(
        "MOLIPANDA_SOLVER_CLICKS",
        cli.browser.solver_clicks.max(1).to_string(),
    );

    match cli.command {
        Commands::Setup { install_cfsolve, verify } => {
            crate::setup::run(install_cfsolve, verify).await?;
            Ok(())
        }

        Commands::Doctor => {
            let bin = MoliProcess::find_binary(cli.browser.moli_bin.as_ref())?;
            println!("moli binary: {}", bin.display());
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(0)).await?;
            let browser = BrowserController::connect(proc.http_base()).await?;
            // about:blank does not always expose the Client Hints API; load a
            // tiny document so the fingerprint checks reflect a real page.
            let _ = browser.goto("https://example.com").await;
            let tabs = browser.list_tabs().await?;
            let wd = browser.eval("navigator.webdriver").await?;
            let ua_data = browser
                .eval("navigator.userAgentData ? navigator.userAgentData.platform : navigator.platform")
                .await?;
            let plugins = browser.eval("navigator.plugins.length").await?;
            let avail_diff = browser
                .eval("window.screen.height - window.screen.availHeight")
                .await?;
            let (llm, dec) = cli.ai.build_clients(false)?;
            let sess = AgentSession::new(Arc::new(browser), llm, dec, None);
            println!("CDP ready: {} ({} tab)", proc.http_base(), tabs.len());
            println!("AI engine: {}", sess.active_engine_label());
            println!(
                "Stealth check: webdriver={}, uaData.platform={}, plugins={}, taskbarOffset={}",
                wd, ua_data, plugins, avail_diff
            );
            let media_bin = MediaBrowserProcess::find_binary(cli.browser.chrome_bin.as_ref())
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "not installed".to_string());
            let stream_tools = StreamManager::detect_tools();
            println!(
                "Hybrid 3-Tier Engine: mode={:?} | Tier 3 Chromium={} (Xvfb={}, pactl={}) | Tier 2 yt-dlp={}, ffmpeg={}, mpv={}",
                cli.browser.engine_mode(),
                media_bin,
                MediaBrowserProcess::has_xvfb(),
                MediaBrowserProcess::has_pactl(),
                stream_tools.yt_dlp.as_deref().unwrap_or("none"),
                stream_tools.ffmpeg.as_deref().unwrap_or("none"),
                stream_tools.mpv.as_deref().unwrap_or("none"),
            );
            proc.shutdown().await;
            Ok(())
        }

        Commands::Solve { url, timeout, json: _ } => {
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(0)).await?;
            let browser = BrowserController::connect(proc.http_base()).await?;
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            std::env::set_var("MOLIPANDA_AUTO_SOLVE", "0");
            browser.goto(&url).await?;
            std::env::set_var(
                "MOLIPANDA_AUTO_SOLVE",
                if cli.browser.no_auto_solve { "0" } else { "1" },
            );
            let mut opts = cli.browser.solver_options();
            if let Some(t) = timeout {
                opts.timeout = std::time::Duration::from_secs(t.max(5));
            }
            let res = solver::solve_current(&browser, &opts).await;
            let title = browser.eval("document.title").await.ok();
            let final_url = browser.eval("location.href").await.ok();
            let challenge = browser.detect_challenge().await.ok();
            // If Moli is still on the interstitial, use the headed-Chromium
            // sidecar to read the real page. This is the only way a managed
            // challenge that Moli's engine cannot complete becomes useful.
            let sidecar_page = if res.challenge
                && std::env::var("MOLIPANDA_SIDECAR").map(|v| v != "0").unwrap_or(false)
            {
                crate::sidecar::solve(&url, std::time::Duration::from_secs(25))
                    .await
                    .ok()
                    .map(|s| {
                        serde_json::json!({
                            "title": s.title,
                            "url": s.url,
                            "text": s.text.chars().take(12000).collect::<String>(),
                            "token": s.token,
                            "clearance_present": s.clearance.is_some(),
                        })
                    })
            } else {
                None
            };
            let payload = serde_json::json!({
                "input_url": url,
                "solve": res,
                "title": title,
                "url": final_url,
                "challenge": challenge,
                "sidecar_page": sidecar_page,
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            proc.shutdown().await;
            Ok(())
        }

        Commands::Fetch {
            url,
            dump,
            screenshot,
            load_cookies,
            save_cookies,
        } => {
            let (router, http_base) = EngineRouter::start(
                cli.browser.engine_mode(),
                cli.browser.to_moli_config(0),
                cli.browser.to_media_config(0),
            )
            .await?;
            let browser = BrowserController::connect(http_base).await?;
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            if let Some(ref lc) = load_cookies {
                let _ = browser.load_cookies_file(lc).await?;
            }
            let nav = router.smart_goto(&browser, &url).await?;
            if let Some(fb) = nav.get("fallback") {
                eprintln!("[engine] auto-escalated to Tier 3 Media Browser: {}", fb);
            }
            if cli.browser.auto_solve() {
                if let Some(res) =
                    solver::solve_if_needed(&browser, &cli.browser.solver_options()).await
                {
                    eprintln!(
                        "[solver] solved={} result={} captcha={} clicks={} in {}ms",
                        res.solved, res.result, res.captcha, res.clicks, res.duration_ms
                    );
                }
            }
            // Sidecar page for a challenge Moli could not finish natively.
            let mut sidecar_page = None;
            if cli.browser.auto_solve()
                && std::env::var("MOLIPANDA_SIDECAR").map(|v| v != "0").unwrap_or(false)
            {
                if let Ok(ch) = browser.detect_challenge().await {
                    let detected = ch.get("detected").and_then(|v| v.as_bool()).unwrap_or(false);
                    let token = ch
                        .get("turnstile_token_present")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if detected && !token {
                        sidecar_page =
                            crate::sidecar::solve(&url, std::time::Duration::from_secs(25))
                                .await
                                .ok();
                    }
                }
            }
            if let Some(ref sc) = save_cookies {
                let _ = browser.save_cookies_file(sc).await?;
            }
            if let Some(ref sp) = screenshot {
                let n = browser.screenshot_to_file(sp, false).await?;
                eprintln!("Saved screenshot to {} ({} bytes)", sp.display(), n);
            }
            match dump.as_str() {
                "tree" => println!("{}", browser.extract_tree().await?),
                "cookies" => {
                    let c = browser.get_cookies().await?;
                    println!("{}", serde_json::to_string_pretty(&c)?);
                }
                "html" => {
                    if let Some(ref s) = sidecar_page {
                        println!("{}", s.html);
                    } else {
                        let h = browser.eval("document.documentElement.outerHTML").await?;
                        println!("{}", h.as_str().unwrap_or(""));
                    }
                }
                "title" => {
                    if let Some(ref s) = sidecar_page {
                        println!("{}", s.title);
                    } else {
                        let t = browser.eval("document.title").await?;
                        println!("{}", t.as_str().unwrap_or(""));
                    }
                }
                _ => {
                    if let Some(ref s) = sidecar_page {
                        println!("{}", s.text);
                    } else {
                        println!("{}", browser.extract_markdown().await?);
                    }
                }
            }
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            router.shutdown().await;
            Ok(())
        }

        Commands::Run { script } => {
            let loaded = MoliScript::load_from_file(&script)?;
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(0)).await?;
            let browser = Arc::new(BrowserController::connect(proc.http_base()).await?);
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            let (llm, dec) = cli.ai.build_clients(true)?;
            let sess = Arc::new(AgentSession::new(browser.clone(), llm, dec, None));
            let _ui_handle = if cli.browser.headed {
                let (url, h) =
                    start_headed_ui(sess.clone(), &cli.browser.ui_host, cli.browser.ui_port)
                        .await?;
                eprintln!("Headed interactive UI: {}", url);
                Some(h)
            } else {
                None
            };
            let outs = browser.replay_script(&loaded).await?;
            println!("{}", serde_json::to_string_pretty(&outs)?);
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            proc.shutdown().await;
            Ok(())
        }

        Commands::Serve { port } => {
            let (router, http_base) = EngineRouter::start(
                cli.browser.engine_mode(),
                cli.browser.to_moli_config(port),
                cli.browser.to_media_config(port),
            )
            .await?;
            let browser = Arc::new(BrowserController::connect(http_base.clone()).await?);
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            let (llm, dec) = cli.ai.build_clients(false)?;
            let sess = Arc::new(AgentSession::new(browser.clone(), llm, dec, None));
            println!("CDP server ({:?}): {}", router.active_tier().await, http_base);
            println!("AI engine: {}", sess.active_engine_label());
            if cli.browser.headed {
                let (url, _h) =
                    start_headed_ui(sess.clone(), &cli.browser.ui_host, cli.browser.ui_port)
                        .await?;
                println!("Headed interactive UI: {}", url);
            }
            tokio::signal::ctrl_c().await?;
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            router.shutdown().await;
            Ok(())
        }

        Commands::Agent {
            task,
            no_llm,
            save,
            max_steps,
        } => {
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(0)).await?;
            let browser = Arc::new(BrowserController::connect(proc.http_base()).await?);
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;

            let (llm_client, dec_client) = cli.ai.build_clients(no_llm)?;
            let expected_ui = if cli.browser.headed {
                Some(format!("http://{}:{}", cli.browser.ui_host, cli.browser.ui_port))
            } else {
                None
            };
            let session = Arc::new(AgentSession::new(
                browser.clone(),
                llm_client,
                dec_client,
                expected_ui,
            ));

            let _ui_handle = if cli.browser.headed {
                let (url, h) =
                    start_headed_ui(session.clone(), &cli.browser.ui_host, cli.browser.ui_port)
                        .await?;
                eprintln!("Headed interactive UI: {}", url);
                Some(h)
            } else {
                None
            };

            if let Some(t) = task {
                let ans = session.run_prompt(&t, max_steps, None).await?;
                println!("{}", ans);
            } else {
                session.run_repl().await?;
            }
            if let Some(ref save_path) = save {
                session.script.lock().await.save_to_file(save_path)?;
                eprintln!("Saved script to {}", save_path.display());
            }
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            proc.shutdown().await;
            Ok(())
        }

        Commands::Integrate {
            target,
            http_port,
            write,
        } => {
            integrate::run(&target, cli.browser.headed, http_port, write)?;
            Ok(())
        }

        Commands::Stream {
            action,
            url,
            output,
            quality,
        } => {
            match action.to_lowercase().as_str() {
                "inspect" => {
                    let info = StreamManager::inspect(&url, &quality).await?;
                    println!("{}", serde_json::to_string_pretty(&info)?);
                }
                mode @ ("play" | "record" | "relay") => {
                    let mgr = StreamManager::new();
                    let info = mgr.start(mode, &url, output.as_deref(), &quality).await?;
                    println!("{}", serde_json::to_string_pretty(&info)?);
                    eprintln!("Tier 2 stream '{}' running (Ctrl+C to stop)...", info.id);
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {
                            let _ = mgr.stop(Some(&info.id)).await;
                        }
                        st = mgr.wait_exit(&info.id) => {
                            if let Some(status) = st {
                                if !status.success() {
                                    anyhow::bail!("Tier 2 stream '{}' exited with status {}", info.id, status);
                                }
                            }
                            eprintln!("Tier 2 stream '{}' finished cleanly.", info.id);
                        }
                    }
                }
                other => {
                    anyhow::bail!("Unknown stream action '{}'. Use: inspect, play, record, or relay.", other);
                }
            }
            Ok(())
        }

        Commands::Mcp {
            port,
            host,
            tools,
            no_llm,
            auth_token,
        } => {
            let (router, http_base) = EngineRouter::start(
                cli.browser.engine_mode(),
                cli.browser.to_moli_config(0),
                cli.browser.to_media_config(0),
            )
            .await?;
            let browser = Arc::new(BrowserController::connect(http_base).await?);
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;

            let (llm_client, dec_client) = cli.ai.build_clients(no_llm)?;
            let expected_ui = if cli.browser.headed {
                Some(format!("http://{}:{}", cli.browser.ui_host, cli.browser.ui_port))
            } else {
                None
            };
            let session = Arc::new(AgentSession::new(
                browser.clone(),
                llm_client,
                dec_client,
                expected_ui.clone(),
            ));

            let (headed_url, _ui_handle) = if cli.browser.headed {
                let (url, h) =
                    start_headed_ui(session.clone(), &cli.browser.ui_host, cli.browser.ui_port)
                        .await?;
                eprintln!("Headed interactive UI: {}", url);
                (Some(url), Some(h))
            } else {
                (None, None)
            };

            let allow = tools.map(|t| {
                t.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            });
            let token = auth_token.or_else(|| std::env::var("MOLIPANDA_MCP_TOKEN").ok());
            let server = Arc::new(McpServer::new(session, allow, headed_url).with_auth_token(token).with_router(router.clone()));
            if let Some(p) = port {
                server.serve_http(&host, p).await?;
            } else {
                server.serve_stdio().await?;
            }
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            router.shutdown().await;
            Ok(())
        }
    }
}
