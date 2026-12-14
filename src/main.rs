mod agent;
mod cdp;
mod decision;
mod headed_ui;
mod llm;
mod mcp;
mod moli;
mod script;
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
use crate::moli::{MoliLaunchConfig, MoliProcess};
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
    },

    /// Start Moli CDP server + optional headed interactive UI and keep running
    Serve {
        /// CDP port
        #[arg(short, long, default_value_t = 9222)]
        port: u16,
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

    /// Verify Moli binary, stealth injection, and system readiness
    Doctor,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Doctor => {
            let bin = MoliProcess::find_binary(cli.browser.moli_bin.as_ref())?;
            println!("moli binary: {}", bin.display());
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(0)).await?;
            let browser = BrowserController::connect(proc.http_base()).await?;
            let tabs = browser.list_tabs().await?;
            let wd = browser.eval("navigator.webdriver").await?;
            let ua_data = browser
                .eval("navigator.userAgentData ? navigator.userAgentData.platform : null")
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
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(0)).await?;
            let browser = BrowserController::connect(proc.http_base()).await?;
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            if let Some(ref lc) = load_cookies {
                let _ = browser.load_cookies_file(lc).await?;
            }
            browser.goto(&url).await?;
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
                    let h = browser.eval("document.documentElement.outerHTML").await?;
                    println!("{}", h.as_str().unwrap_or(""));
                }
                "title" => {
                    let t = browser.eval("document.title").await?;
                    println!("{}", t.as_str().unwrap_or(""));
                }
                _ => println!("{}", browser.extract_markdown().await?),
            }
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            proc.shutdown().await;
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
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(port)).await?;
            let browser = Arc::new(BrowserController::connect(proc.http_base()).await?);
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            let (llm, dec) = cli.ai.build_clients(false)?;
            let sess = Arc::new(AgentSession::new(browser.clone(), llm, dec, None));
            println!("Moli CDP server: {}", proc.http_base());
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
            proc.shutdown().await;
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

        Commands::Mcp { port, host, tools } => {
            let mut proc = MoliProcess::spawn(cli.browser.to_moli_config(0)).await?;
            let browser = Arc::new(BrowserController::connect(proc.http_base()).await?);
            browser
                .auto_load_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;

            let (llm_client, dec_client) = cli.ai.build_clients(false)?;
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
            let server = Arc::new(McpServer::new(session, allow, headed_url));
            if let Some(p) = port {
                server.serve_http(&host, p).await?;
            } else {
                server.serve_stdio().await?;
            }
            browser
                .auto_save_profile_cookies(cli.browser.profile_dir.as_deref())
                .await;
            browser.graceful_close().await;
            proc.shutdown().await;
            Ok(())
        }
    }
}
