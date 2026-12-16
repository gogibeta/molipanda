# MoliPanda (`v0.7.2`)

**MoliPanda** is a **100% pure-Rust AI browser controller, native MCP server (38 tools), built-in DevTools inspector, deterministic `MoliScript` recorder/replayer, and interactive headed live-view UI** built on top of the [Moli](https://github.com/nicola-dev/moli) anti-detect Rust browser engine.

Zero Node.js. Zero Python runtime. No bundled Chromium/Playwright bloat — the optional system Chrome sidecar is disabled by default. Single compiled binary (**4.4 MB**; upgraded `moli v1.1.32-mp.3` engine is **113 MB** stripped and bundled directly in the `v0.7.2` release), **15.3 MB idle RAM**, **41 ms cold start**, and full support for **headless** and **headed** workflows simultaneously.

---

## Table of Contents

1. [Core Highlights](#core-highlights)
2. [Architecture](#architecture)
3. [Installation](#installation)
4. [Quick Start](#quick-start)
5. [Headless vs. Headed Interactive UI](#headless-vs-headed-interactive-ui)
6. [AI & Decision Engines (Drex, Jev, WebJev, LLMs & Zero-AI)](#ai--decision-engines-drex-jev-webjev-llms--zero-ai)
7. [Token-Efficiency & Speed Engineering](#token-efficiency--speed-engineering)
8. [Built-in DevTools (Console, Network, XHR/Fetch Bodies, Performance)](#built-in-devtools-console-network-xhrfetch-bodies-performance)
9. [Verification and agent handoff](#verification-and-agent-handoff)
10. [Complete CLI Reference](#complete-cli-reference)
11. [Interactive Slash Commands](#interactive-slash-commands)
12. [Native MCP Server (All 38 Tools)](#native-mcp-server-all-38-tools)
13. [MoliScript Deterministic Replay (`.ms.json`)](#moliscript-deterministic-replay-msjson)
14. [Environment Variables](#environment-variables)
15. [Measured Benchmarks & Stress Test Results](#measured-benchmarks--stress-test-results)

---

## For contributors

Repository rules, build/test commands and the solver contract live in
[`AGENTS.md`](AGENTS.md). The short version: pure Rust, `cargo test --locked --bins`,
and never claim a solve without evidence.

## Core Highlights

- **Pure Rust, Single Binary**: Compiles to one native executable (`molipanda`) with zero external runtime dependencies.
- **Headless & Headed Modes**: Defaults to ultra-light headless mode (`15.3 MB` idle RAM). Add `--headed` (or switch live with `/headed` and `/headless`) to open a real-time WebSocket browser viewport with an **inline AI prompt box**, manual mouse/keyboard control, tabs, DevTools Console & Network drawers, Cookies & AI Tree inspectors, Stop takeover, and Save Script.
- **System-1 Decision Models + System-2 Hybrid Escalation**: Native support for **Nace.AI Drex** (`POST /v1/systemone`, `drex-latest` / `drex-max-v2` / `drex-max-v1.2` / `drex-max-finance`), **TypeSafe Jev** (`jev-1.14`), **Lexmount WebJev** (`WebJev-35B-A3B`), **OpenRouter Decisions** (`openrouter-drex` / `openrouter-jev`), and classic **System-2 LLMs** (Gemini, OpenAI, OpenRouter, Anthropic, Ollama/llama.cpp). When a fast System-1 model drops below `--confidence-threshold`, MoliPanda automatically escalates to a configured System-2 LLM or pauses for human takeover.
- **38 Native MCP Tools (stdio & Multi-Session HTTP)**: Works out-of-the-box with Claude Desktop, Claude Code, Cursor, OpenClaw, and custom orchestrators, including per-session tab isolation and `--tools` allowlisting.
- **Built-in DevTools Without Token Bloat**: Bounded ring buffers for Console logs & uncaught JS exceptions (cap 200), Network requests (cap 300) with smart `filter: "api"` and `filter: "error"` filters, on-demand XHR/Fetch/GraphQL response body extraction via an invisible `Symbol.for('__mp_net')` observer (zero `window` key leaks), and Navigation/DOM/Heap performance metrics.
- **Human verification handoff**: Pause the agent, show the active check in the live view and refresh the page context before resuming.
- **Battle-Tested Reliability**:
  - Cached per-tab `CdpSession` (`0.3 ms` tab switching + preserved per-tab DevTools logs across simultaneous tabs).
  - Native `isTrusted: true` CDP mouse clicks + deep Shadow DOM & same-origin `<iframe>` piercing.
  - Automatic dismissal of blocking JS `alert()`, `confirm()`, and `prompt()` dialogs in `1 ms` (logged into `console_logs`).
  - Single-roundtrip JS injection fallback for long text typing (`> 64` chars).
  - Clean `SIGINT`/`SIGTERM` shutdown even mid-RPC with **0 orphaned `moli` child processes**.

---

## Architecture

| Module | Responsibility |
| :--- | :--- |
| `src/main.rs` | CLI (`clap`), global browser & AI flags, subcommand dispatch (`agent`, `run`, `mcp`, `serve`, `fetch`, `doctor`), and graceful shutdown. |
| `src/moli.rs` | Spawns and manages the `moli serve` child process (`kill_on_drop(true)`), auto-discovers the `moli` binary, configures `--lazy` / `--realtime` / `--resource`, `--profile-dir`, `--proxy`, `--cookie`, `--cookie-jar`, and stealth document-start script injection. |
| `src/cdp.rs` | Async CDP WebSocket client (`tokio-tungstenite`), cached per-tab `CdpSession` map, bounded DevTools `console_buf` (200) & `network_buf` (300), `Page.javascriptDialogOpening` auto-dismiss, compact `[@id]` tree extraction, Shadow DOM / iframe piercing, native `isTrusted` clicks, fast structured CSS scraper (`scrape_structured`), `fast_page_data`, `detect_challenge`, and Markdown extraction with hidden-node filtering & deduplication. |
| `src/stealth.rs` | Document-start stealth initialization script (clean `navigator.webdriver`, languages, plugins) + non-enumerable `Symbol.for('__mp_net')` `fetch`/`XMLHttpRequest` response tap (capped at 200 entries / 16 KB body per request, invisible to `Object.keys(window)`). |
| `src/decision.rs` | Native System-1 client for `POST /v1/systemone` (Nace.AI Drex, TypeSafe Jev, Lexmount WebJev, OpenRouter Decisions), supporting official `.noul` field, multimodal screenshot URIs, typed criteria schemas, and automatic HTTP `529` / `429` exponential backoff retry. |
| `src/llm.rs` | Unified System-2 LLM client supporting Gemini, OpenAI, OpenRouter, Anthropic, and local OpenAI-compatible servers (Ollama, llama.cpp, vLLM). |
| `src/solver.rs` | Native Cloudflare / CAPTCHA solver: detects Turnstile and Managed Challenges, pierces closed shadow roots, clicks the widget, reads tokens and `cf_clearance`, and falls back to a headed-Chromium sidecar only when Moli's engine cannot complete the non-interactive proof. |
| `src/sidecar.rs` | Optional headed Chrome/Chromium sidecar (spawned only on a detected challenge): obtains a Turnstile token for injection, or reads the real page after a Managed Challenge that Moli cannot complete. No new dependency; binary unchanged. |
| `src/agent.rs` | Autonomous System-1 decision loop with DOM delta diffing, System-2 LLM escalation, HITL `wait_for_human_if_challenged` & `wait_for_challenge_clear`, interactive REPL, and 30+ slash commands. |
| `src/headed_ui.rs` | Embedded Axum HTTP + WebSocket live-view server (`--headed`): real-time viewport streaming, manual mouse/scroll/keyboard forwarding, inline AI prompt box, live agent event log, DevTools Console & Network drawers, Cookies & AI Tree inspectors, Stop takeover, and HITL Challenge Banner with **Recheck page** & **Save Cookies**. |
| `src/env_loader.rs` | Optional zero-friction `.env` (`./.env`, `~/.config/molipanda/.env`, `~/.molipanda/.env`) and OpenCode `auth.json` Drex/Jev key auto-discovery (never required; never overrides explicit env vars). |
| `src/integrate.rs` | One-command `molipanda integrate <opencode|rakazo|claude|cursor|all>` config generator (with `--write` JSON merge for OpenCode). |
| `src/mcp.rs` | Native Model Context Protocol (`2024-11-05`) server over `stdio` and multi-session HTTP (`POST`/`DELETE /mcp`), exposing all **37 tools** with `--tools` allowlist and mid-RPC `SIGINT`/`SIGTERM` cleanup. |
| `src/script.rs` | `MoliScript` (`.ms.json`) action recorder and zero-token deterministic replayer. |

---

## Installation

One command installs the controller, the Moli engine (when missing) and the
pure-Rust challenge solver, and verifies a live widget:

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/gogibeta/molipanda/main/install.sh | bash
molipanda setup --verify

# Windows PowerShell
.\install.ps1
molipanda setup --install-cfsolve
```

The installer downloads a prebuilt solver when one exists for the platform, so
no toolchain is normally needed. If the download is unavailable it builds from
source (bash, git, Rust, CMake, nasm, C compiler) once. Without it everything
still works; challenges fall back to the native click path. Use `--no-cfsolve`
to skip it, or `molipanda setup` to see what is installed.

```bash
# Build from source instead
git clone https://github.com/gogibeta/molipanda.git && cd molipanda
cargo build --release --locked
./target/release/molipanda setup --install-cfsolve
```

### Prerequisites

MoliPanda drives the **Moli** browser binary (`moli` >= `1.1.x`), installed by
the script or found on `PATH` (or pass `--moli-bin`).

---

## Quick Start

```bash
# 1. Verify Moli binary and environment
molipanda doctor

# 2. One-shot fast scrape (headless, zero AI tokens)
molipanda fetch https://news.ycombinator.com --dump markdown
molipanda fetch https://example.com --dump tree --screenshot shot.png

# 3. Headed interactive browser with inline AI prompt box (no API key needed for slash commands)
molipanda agent --headed --no-llm
# Open http://127.0.0.1:9228 in your browser

# 4. Autonomous agent with Nace.AI Drex (System-1) + Headed live view
export NACE_API_KEY="nace_sk_..."
molipanda agent --provider drex --headed --task "Go to news.ycombinator.com and find the top Rust story"

# 5. Hybrid System-1 (Drex) -> System-2 (Gemini) escalation with persistent profile
export NACE_API_KEY="nace_sk_..."
export GEMINI_API_KEY="AIza..."
molipanda agent --provider drex --headed --profile-dir ~/.molipanda/default

# 6. Start stdio MCP server for Claude Code / Cursor / OpenClaw
molipanda mcp

# 7. Start multi-session HTTP MCP server with Headed UI
molipanda mcp --port 8765 --headed --ui-port 9228
```

---

## Headless vs. Headed Interactive UI

MoliPanda supports both modes seamlessly:

| Mode | How to Enable | Idle RAM | Best For |
| :--- | :--- | :--- | :--- |
| **Headless (Default)** | `molipanda mcp` / `molipanda agent` | **~15.3 MB** | High-throughput scraping, CI, multi-tab swarms, background MCP agents |
| **Headed Live-View UI** | `--headed` (default `http://127.0.0.1:9228`) or `/headed` in REPL | **~45–70 MB** | Watching AI act live, inline AI prompts, manual takeover, HITL verification, DevTools inspection |

Inside the Headed Web UI (`http://127.0.0.1:9228`):
- **Live Viewport**: Click, scroll, type, or press keys directly on the rendered page at any time.
- **Inline AI Prompt Box**: Type plain-English tasks (routed to Drex/Jev/WebJev/LLM) or slash commands (`/goto`, `/click @1`, `/fill @3 text`, `/console`, `/network`, `/perf`, `/challenge`) and watch step-by-step live logs.
- **DevTools & Inspector Drawers**: Toggle **Console** (JS logs & uncaught errors), **Network** (requests, statuses, XHR/Fetch), **Cookies**, and **AI Tree** (`[@id]` elements) without leaving the UI.
- **Control Buttons**: **Headed: ON/OFF** (pause/resume screencast live), **Stop** (instant abort + manual control), **Save Script** (export recorded actions to `.ms.json`), and the amber **Challenge Banner** (**Recheck page** + **Save Cookies**).

---

## AI & Decision Engines (Drex, Jev, WebJev, LLMs & Zero-AI)

### 1. System-1 Decision Models (`POST /v1/systemone`)

Ultra-fast, low-cost structured action selection with typed criteria, confidence scores, and zero-output-token pricing on Drex:

| Provider Flag (`--provider`) | Default Model | Env Key | Notes |
| :--- | :--- | :--- | :--- |
| `drex` / `nace` | `drex-latest` (`drex-max-v2`, `drex-max-v1.2`, `drex-max-finance`) | `NACE_API_KEY` or `DREX_API_KEY` | Official Nace.AI `/v1/systemone` with `.noul` field, multimodal screenshot option, auto `529`/`429` retry |
| `jev` | `jev-1.14` | `JEV_API_KEY` | TypeSafe Jev System-1 decision API |
| `webjev` | `WebJev-35B-A3B` | `WEBJEV_API_KEY` (optional for local) | Lexmount WebJev (cloud or self-hosted via `--base-url`) |
| `openrouter-drex` / `openrouter-jev` | `nace/drex-latest` | `OPENROUTER_API_KEY` | System-1 decisions routed via OpenRouter |

### 2. System-2 Classic LLMs & Hybrid Escalation

| Provider Flag (`--provider`) | Env Key | Example Models |
| :--- | :--- | :--- |
| `gemini` | `GEMINI_API_KEY` | `gemini-2.5-flash`, `gemini-2.5-pro` |
| `openai` | `OPENAI_API_KEY` | `gpt-4o-mini`, `gpt-4o` |
| `openrouter` | `OPENROUTER_API_KEY` | `anthropic/claude-sonnet-4`, `google/gemini-2.5-flash` |
| `anthropic` | `ANTHROPIC_API_KEY` | `claude-sonnet-4-20250514` |
| `ollama` | *(none required)* | `qwen2.5:7b`, `llama3.2` (via `--base-url http://127.0.0.1:11434/v1`) |

**Hybrid Escalation**: If both a System-1 provider (e.g. `NACE_API_KEY`) and a System-2 LLM key (e.g. `GEMINI_API_KEY`) are configured:
1. System-1 handles fast, cheap navigation and clicks.
2. System-2 acts as a text-helper for deriving complex form inputs.
3. If System-1 confidence falls below `--confidence-threshold` (default `0.45`), MoliPanda automatically escalates the remaining steps to System-2 (or pauses for human takeover if no System-2 key is set).

### 3. Zero-AI Fast Mode & Script Replay

Run `molipanda agent --no-llm`, `molipanda fetch`, `molipanda mcp`, or `molipanda run script.ms.json` for **zero LLM tokens**, sub-millisecond local control, and deterministic automation.

---

## Token-Efficiency & Speed Engineering

- **Compact `[@id]` Interactive Tree (`tree`)**: Assigns stable short IDs (`@1`, `@2`, ...) across main DOM, open Shadow DOM (nested), and same-origin `<iframe>`s—stripping layout noise so agents see only actionable elements.
- **DOM Delta Diffing**: When staying on the same URL across consecutive agent steps, MoliPanda sends only newly added/changed elements instead of re-sending the entire DOM—measured at **84.4% fewer characters** (`4,236 chars → 662 chars`).
- **Single-Roundtrip Loaders**:
  - `fast_page_data`: Returns `title`, `url`, `challenge`, `tree`, and bounded visible text in **1 CDP call** instead of 4.
  - `scrape_structured`: Extracts repeated list/table items via CSS selectors (`"selector"` or `"selector@attr"`) into clean JSON in **1 CDP call**.
- **Clean Markdown (`extract_markdown`)**: Automatically skips `SCRIPT`, `STYLE`, `NOSCRIPT`, `SVG`, `IFRAME`, `hidden`, and `aria-hidden="true"` nodes and deduplicates consecutive repeated blocks (such as sticky SPA headers).
- **Per-Tab `CdpSession` Cache**: Switching tabs reuses the live WebSocket session (**0.3–0.4 ms** latency) and preserves per-tab DevTools Console & Network buffers.
- **Non-Blocking Runtime**: Auto-dismisses modal JS `alert()`/`confirm()`/`prompt()` dialogs in **1 ms** and uses fast JS injection for typing strings `> 64` chars (`0 ms` vs. thousands of key events).

---

## Built-in DevTools (Console, Network, XHR/Fetch Bodies, Performance)

MoliPanda exposes Chrome DevTools-grade observability designed specifically for low-token AI consumption:

- **Console (`console_logs`, `/console`)**: Bounded 200-entry ring buffer capturing `Runtime.consoleAPICalled` (`log`, `warn`, `error`, `debug`), `Runtime.exceptionThrown` (uncaught exceptions), `Log.entryAdded`, and auto-dismissed JS dialogs (`[dialog:alert] ...`). Filter with `level: "all" | "error" | "warning" | "log"`.
- **Network (`network_log`, `/network`)**: Bounded 300-entry log merging CDP `Network.*` events, `PerformanceResourceTiming`, and an invisible `Symbol.for('__mp_net')` `fetch`/`XMLHttpRequest` tap (non-enumerable, zero `window` key leaks). Supports smart filters:
  - `filter: "api"` → returns only `fetch` / `XHR` / GraphQL API calls (filters out static JS/CSS/image noise).
  - `filter: "error"` (or `"failed"`) → returns only failed requests or HTTP status `>= 400`.
  - Any substring or status code (e.g. `filter: "graphql"` or `filter: "404"`).
- **Response Body Inspection (`network_body`)**: Fetch the bounded response body (up to 16 KB for captured `mp_*` XHR/Fetch calls, or via CDP `Network.getResponseBody`) for any `request_id` on demand.
- **Performance (`performance_metrics`, `/perf`)**: Returns `dcl_ms`, `load_ms`, `fp_ms`, `fcp_ms`, `dom_nodes`, `resources_count`, and JS heap (`used_js_heap_mb`, `total_js_heap_mb`).
- **Reset (`clear_devtools`)**: Clears Console and Network buffers cleanly between navigations.

---

## Automatic solver (recommended setup)

```bash
bash scripts/install-cfsolve.sh          # builds pure-Rust cfsolve once
molipanda solve https://100milionseek.top/signup --json
```

The solver runs in ~5–10 s, needs no browser engine, and MoliPanda finds it
automatically in `~/.local/share/molipanda/cfsolve`. It returns a Turnstile token
or installs `cf_clearance` and reloads the page.

Backends, in order:

1. **cfsolve** — pure Rust, default when installed.
2. **Native Moli click/token** — always available.
3. **Captcha service** — set `MOLIPANDA_CAPTCHA_KEY` for Turnstile, hCaptcha or
   reCAPTCHA v2 (2captcha-compatible; costs money).
4. **Human handoff** — the agent pauses and resumes after a stable clear page.

## Verification and agent handoff

Start `molipanda --headed agent` with a configured model, or connect an MCP
client to `molipanda --headed mcp`. Open the live-view URL printed at startup.

1. When a verification screen appears, the built-in agent pauses before its next
   decision. Complete the check in the original tab. **Recheck page** only asks
   for another observation.
2. The agent waits for two stable, ready observations on the original origin,
   then reads the updated page. Timeout, a tab switch or a cross-origin redirect
   requires manual takeover.
3. For external MCP agents, inspect `detect_challenge.requires_human`, then use
   `wait_for_challenge_clear` and check `status`. Confirm the actual task outcome
   before continuing or retrying a submission.

Agent, serve and MCP navigation do not run an automatic solver. The experimental
`solve` diagnostics and `fetch` behavior are separate. A dummy token, cookie, or
visible page title does not prove server acceptance. See the
[handoff contract and provider references](docs/CLOUDFLARE_SOLVER.md) and
[observed results](docs/STATUS.md).

---

## Complete CLI Reference

### Global Options (work with all subcommands)

| Flag | Default | Description |
| :--- | :--- | :--- |
| `--moli-bin <PATH>` | auto-detect | Explicit path to the `moli` binary |
| `--headed` | `false` | Start the interactive Headed Web UI server |
| `--ui-port <PORT>` | `9228` | Port for the Headed Web UI (`0` = auto) |
| `--ui-host <HOST>` | `127.0.0.1` | Bind address for the Headed Web UI |
| `--no-stealth` | `false` | Disable document-start stealth script injection |
| `-P, --profile-dir <DIR>` | *(temp)* | Persistent browser profile directory (cookies, logins, localStorage, IndexedDB) |
| `--proxy <URL>` | *(none)* | HTTP, HTTPS, or SOCKS5 proxy URL |
| `--cookie-file <PATH>` | *(none)* | Load initial Netscape/header cookie file into Moli |
| `--cookie-jar <PATH>` | *(none)* | Export cookies to Netscape cookie jar on shutdown |
| `--user-agent <UA>` | Chrome UA | Custom User-Agent string override |
| `--resources` | `false` | Load images/fonts/media even in headless mode |
| `--provider <NAME>` | auto-detect | `drex`, `jev`, `webjev`, `openrouter-drex`, `openrouter-jev`, `gemini`, `openai`, `openrouter`, `anthropic`, `ollama` |
| `--model <MODEL>` | provider default | Model name override (e.g. `drex-latest`, `jev-1.14`, `gemini-2.5-flash`) |
| `--base-url <URL>` | provider default | Custom API base URL for self-hosted `/v1/systemone` or OpenAI-compatible servers |
| `--confidence-threshold <F64>` | `0.45` | Min System-1 confidence (`0.0–1.0`) before escalating to System-2 or pausing for HITL |
| `--no-auto-solve` | `false` | Disable the automatic Cloudflare/Turnstile solver |
| `--solver-timeout <SECS>` | `45` | Native + sidecar solver budget |
| `--solver-clicks <N>` | `8` | Maximum native widget clicks before the sidecar is tried |

### Subcommands

- `molipanda agent [--task "<TEXT>"] [--no-llm] [--save <PATH>] [--max-steps 20]` — Interactive REPL or single-shot autonomous task runner.
- `molipanda run <SCRIPT.ms.json>` — Replay a recorded `MoliScript` deterministically with zero LLM tokens.
- `molipanda mcp [--port <PORT>] [--host 127.0.0.1] [--tools goto,tree,click]` — Start native MCP server (`stdio` by default, or multi-session HTTP when `--port` is set).
- `molipanda serve [--port 9222]` — Launch Moli CDP server + optional `--headed` UI and keep running.
- `molipanda fetch <URL> [--dump markdown|tree|cookies|html|title] [--screenshot <PATH>] [--load-cookies <PATH>] [--save-cookies <PATH>]` — One-shot fast CLI page fetcher (can attempt challenge handling on page open).
- `molipanda solve <URL> [--timeout <SECS>] [--json]` — Experimental challenge diagnostics.
- `molipanda doctor` — Verify `moli` binary, stealth script, and system readiness.

---

## Interactive Slash Commands

Available in both the terminal REPL (`molipanda agent`) and the Headed UI inline AI prompt box:

- **Navigation**: `/goto <url>`, `/back`, `/forward`, `/reload`
- **Inspection**: `/tree`, `/md` (or `/markdown`), `/screenshot [path]`
- **Interaction**: `/click <@id|selector>`, `/fill <@id|selector> <value>`, `/type <text>`, `/key <KeyName>`, `/scroll <dx> <dy>`, `/eval <js>`
- **Tabs**: `/tabs`, `/newtab [url]`, `/switch <idx|id>`, `/closetab [idx|id]`
- **DevTools & Diagnostics**: `/console [level]`, `/network [filter]`, `/perf`, `/challenge`, `/solve [secs]`, `/engine`
- **Cookies**: `/cookies`, `/setcookie <name> <value> [domain]`, `/clearcookies`, `/savecookies <path>`, `/loadcookies <path>`
- **Mode & Scripts**: `/headed`, `/headless`, `/save <file.ms.json>`, `/history`, `/help`, `/quit`

---

## Native MCP Server (All 38 Tools)

### Client Configuration Example (`claude_desktop_config.json` / Cursor / OpenClaw)

```json
{
  "mcpServers": {
    "molipanda": {
      "command": "molipanda",
      "args": ["mcp", "--profile-dir", "/path/to/profile"]
    }
  }
}
```

Add `"--headed"` to `args` if you want a live interactive browser window (`http://127.0.0.1:9228`) alongside your MCP agent. For remote or multi-agent setups, run `molipanda mcp --port 8765` and connect via `POST /mcp` (`Mcp-Session-Id` header gives each client its own isolated tab; `DELETE /mcp` closes that session's tab).

### Zero-Key External Agents: OpenCode, Rakazo, Claude Code & Cursor

MoliPanda **never requires an API key inside MoliPanda** when driven by an external agent over MCP:

- **Direct Zero-Key Mode**: When no LLM/Decision key is configured (or when `--no-llm` / `--direct` is passed to `molipanda mcp`), MoliPanda automatically hides `agent_task` and `decide` from `tools/list` and exposes its **36 direct browser, DevTools, and scraping tools**. Your host agent's own model — including **OpenCode** (with Claude, DeepSeek, Gemini, or Drex/Jev configured inside OpenCode) or **Rakazo** — drives the browser directly with zero duplicate keys.
- **Universal Drex / Jev Auto-Discovery**: If you *do* have Drex, Jev, WebJev, or OpenRouter keys configured in your shell env, `./.env`, `~/.config/molipanda/.env`, `~/.molipanda/.env`, or OpenCode's `~/.local/share/opencode/auth.json`, MoliPanda picks them up automatically (never overriding explicit env vars) and enables `decide` + `agent_task` (38 tools).
- **One-Command Config Generation**:

```bash
# Auto-merge zero-key MoliPanda MCP into ~/.config/opencode/opencode.json
molipanda integrate opencode --write

# Print Rakazo stdio + Streamable HTTP MCP configs (drop-in pure-Rust browser for Rakazo)
molipanda integrate rakazo

# Print all configs (OpenCode, Rakazo, Claude Code/Desktop, Cursor)
molipanda integrate all
```

- **Rakazo / Remote Streamable HTTP MCP (`2025-03-26` + `2024-11-05`)**:
  Start MoliPanda as a lightweight multi-session sidecar (drop-in pure-Rust alternative to CamoFox/Playwright):
  ```bash
  molipanda mcp --no-llm --host 127.0.0.1 --port 8765 --auth-token "$MOLIPANDA_MCP_TOKEN"
  ```
  - Endpoint: `http://127.0.0.1:8765/mcp` (`POST` JSON-RPC, `202 Accepted` on notifications, `DELETE` closes session tab, `GET /mcp` returns `405 Allow: POST, DELETE`)
  - Health probe: `GET http://127.0.0.1:8765/health` → `200 OK` JSON (`ok`, `version`, `mode`, `tools`, `sessions`, `headed_url`)
  - Session isolation: each `Mcp-Session-Id` gets its own dedicated browser tab.

### Complete 38-Tool Reference

| # | Tool | Parameters | Description |
| :-: | :--- | :--- | :--- |
| 1 | `goto` | `url` (req) | Navigate active tab to URL and wait for load/hydration |
| 2 | `new_tab` | `url` | Open a new tab and switch to it |
| 3 | `list_tabs` | *(none)* | List all open browser tabs with IDs, titles, and URLs |
| 4 | `switch_tab` | `target` (req) | Switch active tab by index or target ID (`0.3 ms` cached) |
| 5 | `close_tab` | `target` | Close tab by index/ID or active tab |
| 6 | `back` | *(none)* | Navigate back in history |
| 7 | `forward` | *(none)* | Navigate forward in history |
| 8 | `reload` | *(none)* | Reload current page |
| 9 | `tree` | *(none)* | Extract numbered `[@id]` interactive elements (pierces Shadow DOM & iframes) |
| 10 | `markdown` | *(none)* | Extract clean, deduplicated page Markdown (hidden nodes skipped) |
| 11 | `fast_page_data` | `max_chars` (def `4000`) | Single-roundtrip AI loader: `title`, `url`, `challenge`, `tree`, bounded visible text |
| 12 | `scrape_structured` | `item_selector` (req), `fields` (req), `limit` (def `50`, max `200`) | Single-roundtrip CSS scraper (`"sel"` or `"sel@attr"`) returning `{"count", "items"}` |
| 13 | `click` | `target` (req) | Click element by `@id` or CSS selector (`isTrusted: true` native CDP click) |
| 14 | `fill` | `target` (req), `value` (req) | Fill input/textarea/contenteditable by `@id` or CSS selector |
| 15 | `type` | `text` (req) | Type text into focused element (auto-fast JS injection for `> 64` chars) |
| 16 | `press_key` | `key` (req) | Press keyboard key (`Enter`, `Tab`, `Escape`, `Backspace`, etc.) |
| 17 | `scroll` | `dx`, `dy` | Scroll page by `(dx, dy)` pixels |
| 18 | `wait` | `ms`, `selector` | Wait for milliseconds or until a CSS selector appears |
| 19 | `eval` | `script` (req) | Evaluate JavaScript in active tab and return JSON value |
| 20 | `screenshot` | `path`, `full_page` | Capture PNG screenshot (returns base64 or saves to `path`) |
| 21 | `get_cookies` | *(none)* | Get all browser cookies |
| 22 | `set_cookie` | `name` (req), `value` (req), `domain`, `path`, `url`, `secure`, `http_only` | Set a browser cookie |
| 23 | `clear_cookies` | *(none)* | Clear all browser cookies |
| 24 | `save_cookies` | `path` (req) | Save all cookies to a JSON file |
| 25 | `load_cookies` | `path` (req) | Load cookies from a JSON file |
| 26 | `console_logs` | `level`, `limit` | Read DevTools console logs, uncaught JS exceptions, and auto-dismissed dialogs |
| 27 | `network_log` | `filter`, `limit` | Inspect network requests (`filter`: `"api"`, `"error"`, status, or substring) |
| 28 | `network_body` | `request_id` (req), `max_chars` | Read bounded XHR/Fetch/GraphQL response body for a `request_id` |
| 29 | `network_responses` | `urls`, `limit`, `max_body_chars`, `parse_json` | Context.dev-style capture of background API/XHR/Fetch JSON responses matching `*` wildcard patterns |
| 29 | `clear_devtools` | *(none)* | Clear DevTools console and network ring buffers |
| 30 | `performance_metrics` | *(none)* | Get DCL, Load, FP, FCP, DOM node count, resource count, and JS heap MB |
| 31 | `detect_challenge` | *(none)* | Detect CAPTCHA / verification vendor and Turnstile token state |
| 32 | `wait_for_challenge_clear` | `timeout_secs` (def `120`) | Wait for a stable page after human verification; inspect `status` |
| 33 | `run_script` | `path`, `steps` | Replay a deterministic `MoliScript` JSON file or inline step array |
| 34 | `agent_task` | `task` (req), `max_steps` | Run an autonomous plain-English task using configured Drex/Jev/WebJev/LLM |
| 35 | `decide` | `questions` (req), `state`, `with_screenshot` | Query configured System-1 decision model directly with typed questions |
| 36 | `headed_info` | *(none)* | Get Headed Web UI URL and active AI engine label |
| 37 | `session_list` | *(none)* | List active HTTP MCP sessions and their bound tab IDs |
| 38 | `solve_challenge` | `timeout_secs` (def `45`) | Experimental browser observations; not proof of a successful submission |

---

## MoliScript Deterministic Replay (`.ms.json`)

Record any session with `/save workflow.ms.json` (or `--save workflow.ms.json`) and replay it deterministically at zero AI cost with `molipanda run workflow.ms.json` or the `run_script` MCP tool:

```json
{
  "version": 1,
  "description": "Scrape top stories",
  "steps": [
    { "op": "goto", "url": "https://news.ycombinator.com" },
    { "op": "wait", "ms": 500 },
    { "op": "extract_markdown" }
  ]
}
```

Supported `op` values: `goto`, `click`, `fill`, `type`, `press_key`, `scroll`, `wait`, `eval`, `extract_tree`, `extract_markdown`, `screenshot`, `new_tab`, `switch_tab`, `close_tab`.

---

## Environment Variables

| Variable | Purpose |
| :--- | :--- |
| `NACE_API_KEY` / `DREX_API_KEY` | API key for Nace.AI Drex (`POST /v1/systemone`) |
| `JEV_API_KEY` | API key for TypeSafe Jev |
| `WEBJEV_API_KEY` | API key for Lexmount WebJev |
| `GEMINI_API_KEY` | API key for Google Gemini |
| `OPENAI_API_KEY` | API key for OpenAI |
| `OPENROUTER_API_KEY` | API key for OpenRouter (LLM or `openrouter-drex`/`openrouter-jev`) |
| `ANTHROPIC_API_KEY` | API key for Anthropic Claude |
| `MOLIPANDA_HITL_TIMEOUT_SECS` | Max seconds to wait during HITL challenge handoff (default: `180`) |
| `MOLIPANDA_SOLVER_TIMEOUT_SECS` | Solver budget in seconds (default: `45`) |
| `MOLIPANDA_SOLVER_CLICKS` | Max native widget clicks (default: `8`) |
| `MOLIPANDA_CFSOLVE` | `0` disables the pure-Rust solver (default: on when installed) |
| `MOLIPANDA_CFSOLVE_BIN` / `_PROFILE` / `_PROXY` | Override solver path, profile or egress |
| `MOLIPANDA_CAPTCHA_KEY` / `_URL` | 2captcha-compatible service tier (default off) |
| `MOLIPANDA_AGENT_AUTO_SOLVE` | `0` makes the agent ask the human first |
| `MOLIPANDA_SIDECAR` | `0` disables the headed-Chromium fallback |
| `MOLIPANDA_CHROME_BIN` | Explicit Chrome/Chromium path for the sidecar |
| `MOLIPANDA_SIDECAR_PROFILE` | Persistent sidecar cookie profile (default: `~/.molipanda/sidecar-profile`) |
| `MOLIPANDA_SIDECAR_CLEAN` | `1` clears the sidecar profile on the next launch |
| `MOLIPANDA_TIMEZONE` | Explicit IANA timezone override (e.g. `America/New_York`) via CDP |
| `MOLIPANDA_AUTO_TZ` | Auto-resolve egress IP IANA timezone on UTC hosts (`1` default, `0` disables; 12h cache) |
| `MOLIPANDA_WAIT_UNTIL` | Navigation readiness (`domcontentloaded` default, `load`, `networkidle`, `commit`) |
| `MOLIPANDA_BLOCK_TRACKERS` | `1` blocks common analytics/ad domains via CDP `Network.setBlockedURLs` |
| `MOLIPANDA_MEDIA_KEEP_ALIVE` | `0` (default) auto-demotes Tier 3 Chromium back to Tier 1 Moli on non-media sites |
| `MOLIPANDA_SKIP_RUNTIME_ENABLE` | `1` skips eager CDP `Runtime.enable` to eliminate `Runtime.consoleAPICalled` leak surface |

---

## Measured Benchmarks & Stress Test Results

All measurements verified live on a 4-vCPU / 8 GB RAM Linux machine running MoliPanda + Moli `1.1.31`:

| Benchmark | Measured Result |
| :--- | :--- |
| **Idle Memory (Headless)** | **15.3 MB RSS**, **0.0% CPU**, **41 ms cold start** |
| **30 Simultaneous Tabs (1 Instance)** | **131 ms** to open all 30 tabs; **30 / 30** navigated simultaneously in **34.8s**; **2,262 MB RSS** (~75 MB/tab); drops to **816 MB** after closing tabs |
| **4,540-Site Live Web Swarm (48 Concurrent Tabs)** | **4,540 / 4,546** completed (**0 WebSocket/CDP crashes**); **2,713** loaded OK; peak **4,176 MB RSS** across 4 instances (~87 MB/tab) with **3.6–4.1 GB** system RAM free |
| **Tab Switch Latency (`switch_tab`)** | **0.3–0.4 ms** with cached per-tab `CdpSession` and preserved DevTools logs |
| **DOM Delta Diffing Token Savings** | **84.4% reduction** (`4,236 chars → 662 chars` on step 2) |
| **Blocking `alert()` Dialog Handling** | **1 ms** auto-dismiss (vs. `30,002 ms` freeze without handler) |
| **Long Text Typing (`5,000` chars)** | **0 ms** single-roundtrip fallback (vs. 10,000 CDP key events) |
| **Verification checks** | See [test results and scope](docs/STATUS.md). |

---

## 3-Tier Hybrid Engine & Universal Fallback (`v0.5.0`)

MoliPanda is a **100% pure-Rust multi-tier browser system** (zero Node.js, zero Python) that routes every workload to the **lowest-RAM / lowest-CPU engine** over one unified CDP + MCP interface:

| Tier | Engine | Typical RAM | Best For |
|---|---|---|---|
| **Tier 1 (Default)** | **Moli** (`src/moli.rs`) | ~60–150 MB | 95% of web/AI tasks: scraping, forms, DevTools, Cloudflare/CAPTCHA (`cfsolve`) |
| **Tier 2 (Zero-Browser)** | **Direct Stream** (`src/stream.rs`) | ~40–80 MB | YouTube, Twitch, Vimeo, HLS/MP4 `inspect`, `record` (`-c copy`, <2% CPU), `relay` (YouTube Live RTMPS), `play` |
| **Tier 3 (Universal Fallback)** | **Hardened `ungoogled-chromium` / Chromium** (`src/media_browser.rs`) | ~350–650 MB | Google Meet, Zoom, Teams, Discord, interactive YouTube/WebRTC/DRM/WebGL, OBS / C++ streamer capture (`--xvfb --audio-sink`), and **automatic fallback for any page Moli cannot handle** |

### Universal Automatic Fallback (`--engine auto`, default)
1. **Proactive Routing:** Conferencing/WebRTC/streaming domains (`meet.google.com`, `zoom.us`, `teams.microsoft.com`, `youtube.com`, `twitch.tv`, `figma.com`, etc. + custom `MOLIPANDA_MEDIA_DOMAINS`) automatically escalate from Moli → Tier 3 Chromium on `goto`.
2. **Reactive Capability Probe:** If Moli opens a page with an unsupported-browser/WebRTC notice or a `<video>` element stuck at `currentTime === 0`, MoliPanda automatically migrates cookies and switches to Tier 3 without restarting the MCP server.
3. **Reactive Hang/Error Fallback:** If Moli times out or fails on a heavy JS SPA, MoliPanda automatically escalates to Tier 3 and retries.
4. **Live RAM Reclamation:** Call MCP `switch_engine({ "engine": "moli", "shutdown_previous": true })` after a call ends to kill Chromium/Xvfb/audio-sink and drop RAM back to ~80 MB.

### Quick Examples
```bash
# Tier 2 — Zero-browser YouTube inspect / record / RTMP relay (~40-80 MB RAM)
molipanda stream inspect "https://www.youtube.com/watch?v=dQw4w9WgXcQ" -q 1080p
molipanda stream record  "https://www.youtube.com/watch?v=dQw4w9WgXcQ" -o out.mp4 -q 1080p
molipanda stream relay   "https://example.com/live.m3u8" -o "rtmps://a.rtmps.youtube.com/live2/KEY"

# Tier 3 — Google Meet / OBS / C++ Streamer (isolated Xvfb + PulseAudio/PipeWire null sink)
molipanda --engine media --xvfb --audio-sink --window-size 1280x720 --kiosk mcp --port 8931 --no-llm

# Desktop OBS Studio Window Capture
molipanda --engine media --native-window --window-size 1920x1080 mcp --no-llm

# Check all 3 tiers & installed binaries
molipanda doctor
```

### Hybrid & Network MCP Tools (44 direct tools in zero-key mode / 46 with Drex/Jev)
- `engine_status` — inspect active tier, Tier 1/2/3 readiness, Xvfb `display`, `audio_monitor`, and fallback history
- `switch_engine` — live swap between `moli` and `media` (migrates cookies, optionally shuts down Chromium to free RAM)
- `meet_optimize` — mutes mic/cam, dismisses popups, and inspects live decoded `<video>` tracks on Google Meet
- `stream_inspect` / `stream_start` / `stream_stop` / `stream_status` — Tier 2 zero-browser YouTube/HLS/MP4 control
- `network_responses` — Context.dev-style wildcard (`*`) API/XHR/Fetch JSON response capture (`parse_json: true`)


### Latest Release Highlights (`v0.7.2` + `moli v1.1.32-mp.3`)
- **Zero-Key Rakazo JEV/DREX Bridge (`v0.7.2`)**: `tree` emits `[eN]` refs alongside `[@N]` and `click`/`fill` accept `eN`, `@eN`, `[eN]`, `[@N]`, `@N`, `[N]` — so adding your JEV/DREX key once in Rakazo Settings drives MoliPanda (`--no-llm`) with single-pass JEV/DREX action selection, prompt-injection screening, and cache-safe admission context pruning.
- **First-Tab Isolated `BrowserContext` Teardown**: `switch_to_media()` creates a disposable isolated `BrowserContext` *before* the very first Tier 3 navigation and closes lingering `page` / `service_worker` / `shared_worker` targets on cross-site transitions. Live-verified on `youtube-home` (`587.4 MB`) -> `spotify` (`791.1 MB`) -> `twitch` (`653.9 MB`, **-137.2 MB**): **`leaked_yt_all = set()`**, **`leaked_yt_heavy = set()`**, **`leaked_sp_heavy = set()`**, auto-demote **`89.6 MB` PSS**, **`0` orphans**.
- **Context.dev-Style `network_responses` (44th MCP Tool)**: Wildcard URL filtering + automatic JSON parsing of background API/XHR/Fetch responses without HTML parsing.
- **Zero-Config Auto-GeoIP Timezone**: On UTC hosts with no `--timezone` flag, automatically resolves and caches (12h at `~/.cache/molipanda/tz_cache.json`) the egress IP's IANA timezone.
- **Upgraded `gogibeta/moli` Engine (`v1.1.32-mp.3`, `113 MB` stripped, bundled in `v0.7.1` release)**: Native `speechSynthesis.getVoices()` (4 desktop voices, `[native code]`), native `Linux x86_64` / `1080 > 1048 > 963` geometry (`[native code]`), native WebGL GPU + `MAX_TEXTURE_SIZE = 16384` (`[native code]`), CreepJS **`25% / 0% / 0%`** (`0` lies, `winSymbols: []`).
- **4.4 MB Controller Binary**: `opt-level = "z"` + `panic = "abort"` + LTO + strip (`molipanda-linux-x86_64`).
- Full release notes: [`updates/v0.7.1-browsercontext-first-tab-and-network-responses.md`](updates/v0.7.1-browsercontext-first-tab-and-network-responses.md)

### Detailed Architecture & Update Guides (`updates/`)
- [`SKILL.md`](SKILL.md) — Drop-in Agent Skill covering all 44 MCP tools, 3-tier engine routing, `network_responses`, and zero-key Rakazo JEV/DREX control
- [`updates/README.md`](updates/README.md) — Release & guide index (through `v0.7.2`)
- [`updates/v0.7.2-rakazo-jev-drex-bridge.md`](updates/v0.7.2-rakazo-jev-drex-bridge.md) — `v0.7.2` Zero-key Rakazo JEV/DREX & context pruning bridge
- [`updates/v0.7.1-browsercontext-first-tab-and-network-responses.md`](updates/v0.7.1-browsercontext-first-tab-and-network-responses.md) — `v0.7.1` + `moli v1.1.32-mp.3` changelog & live verification
- [`updates/ARCHITECTURE.md`](updates/ARCHITECTURE.md) — Super-level 3-tier architecture, fallback state machine & module map
- [`updates/v0.5.0-hybrid-engine.md`](updates/v0.5.0-hybrid-engine.md) — Complete `v0.5.0` changelog, env vars & verification
- [`updates/STREAMING_AND_MEET_GUIDE.md`](updates/STREAMING_AND_MEET_GUIDE.md) — Production YouTube & Google Meet → OBS/C++/FFmpeg streaming guide
