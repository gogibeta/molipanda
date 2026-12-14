# MoliPanda (`molipanda`)

A **100% pure-Rust** AI browser controller, MCP server, deterministic script recorder/replayer, and interactive headed live-view wrapper for the [Moli](https://github.com/lexmount/moli) anti-detect Rust browser — with **zero Node.js** and **zero Python** runtime dependencies.

## Highlights

- **Ultra-Fast & Low-RAM**: 41 ms median cold start, 15.4 MB idle RAM, 6.35 MB per extra tab, and a 5.4 MB single release binary.
- **Native System-1 Decision Models (`POST /v1/systemone`)**:
  - **Drex (Nace.AI)**: `drex-latest` (currently `drex-max-v2`), `drex-max-v1.2`, `drex-max-finance` — multimodal screenshot + DOM state, calibrated probabilities, `noul`/`choice`/`score`, automatic retry on `429`/`529`, and confidence-gated human takeover (`--confidence-threshold`).
  - **TypeSafe Jev**: `jev-1.14` (hosted or self-hosted).
  - **Lexmount WebJev**: `WebJev-35B-A3B` (local self-hosted `/v1/systemone`, default `http://127.0.0.1:8200`).
- **Full LLM Support**: Gemini, OpenAI, OpenRouter, Anthropic, Ollama, llama.cpp, or any OpenAI-compatible endpoint (`OPENAI_BASE_URL` / `--base-url`), supporting both structured JSON actions and native OpenAI `tool_calls`.
- **Headed Live-View Web UI + Inline AI Prompt Box (`--headed`)**:
  - Watch the agent act live over WebSocket (`/ws/live`) with live viewport streaming, tab bar, URL bar, mouse/keyboard forwarding, cookie/tree drawers, **Run AI** prompt bar (plain English or `/slash` commands), **Stop** button for instant manual takeover, and **Save Script**.
- **Deterministic Zero-Token Replay (`MoliScript`)**:
  - Record any Drex/Jev/WebJev/LLM or `/slash` session with `/save` (or UI **Save Script**) and replay it deterministically with `molipanda run script.ms.json` at zero token cost.
- **30 Pure-Rust MCP Tools (stdio + multi-session HTTP)**:
  - Isolated per-session tabs via `Mcp-Session-Id`, fast single-call `fast_page_data`, `detect_challenge` (Cloudflare Turnstile, reCAPTCHA, hCaptcha, Google Sorry, DataDome, PerimeterX, Akamai), `decide`, `agent_task`, cookies, tabs, screenshots, and script replay.
- **Persistent Profiles & Graceful Shutdown**:
  - `--profile-dir` (`-P`) persists cookies and logins across restarts with automatic `SIGINT` + `SIGTERM` cookie flushing and clean child-process shutdown.

## Quick Start

### Install Prebuilt Binary from GitHub Releases (Private Repo)
Requires `gh auth login` (or `GH_TOKEN` exported) since this repo is private:

**Linux / macOS:**
```bash
gh api repos/gogibeta/molipanda/contents/install.sh -H "Accept: application/vnd.github.raw" | bash
```
Or download directly with `gh`:
```bash
gh release download v0.4.0 --repo gogibeta/molipanda --pattern "molipanda-linux-x86_64.tar.gz"
tar -xzf molipanda-linux-x86_64.tar.gz
install -m 755 molipanda ~/.local/bin/molipanda
```

**Windows (PowerShell):**
```powershell
gh api repos/gogibeta/molipanda/contents/install.ps1 -H "Accept: application/vnd.github.raw" | iex
```


### Build from Source (Rust only)
```bash
cargo build --release
cp target/release/molipanda ~/.local/bin/molipanda
```

### Verify Environment & Stealth
```bash
molipanda doctor
```

### Headed Live UI + Inline AI Prompt Box
```bash
# Drex (Nace.AI — multimodal drex-latest / drex-max-v2)
export NACE_API_KEY="nace_sk_..."
molipanda --headed --ui-port 9228 --provider drex --model drex-latest -P ~/.molipanda-prof serve

# Self-hosted WebJev (Lexmount WebJev-35B-A3B)
molipanda --headed --ui-port 9228 --provider webjev --base-url http://127.0.0.1:8200 -P ~/.molipanda-prof serve

# TypeSafe Jev (with confidence handoff threshold)
export JEV_API_KEY="..."
molipanda --headed --ui-port 9228 --provider jev --confidence-threshold 0.50 serve

# Gemini / OpenAI / OpenRouter / Anthropic / Ollama
export GEMINI_API_KEY="..."
molipanda --headed --ui-port 9228 --provider gemini serve
```
Open `http://127.0.0.1:9228` in your browser to interact manually or type plain-English tasks and `/slash` commands directly into the bottom AI prompt bar.

### CLI Agent, REPL & Zero-Token Replay
```bash
# Single autonomous task + save deterministic script
molipanda --provider drex agent --task "Open https://quotes.toscrape.com/login and log in with username=admin password=admin" --save login.ms.json

# Replay with zero AI tokens
molipanda run login.ms.json

# Manual / no-LLM interactive REPL
molipanda agent --no-llm --headed
```

### MCP Server (stdio or Multi-Session HTTP)
```bash
# stdio (for Claude Desktop / Cursor / Windsurf / Gemini CLI)
molipanda mcp

# HTTP MCP + Headed Live UI
molipanda --headed --ui-port 9228 --provider drex -P ~/.molipanda-prof mcp --port 9223
```

## Architecture
- `src/main.rs` — CLI (`fetch`, `agent`, `run`, `serve`, `mcp`, `doctor`), global AI/browser flags, `SIGINT`/`SIGTERM` graceful shutdown.
- `src/moli.rs` — Moli process supervisor, port allocation, proxy flags, clean teardown.
- `src/cdp.rs` — Async WebSocket CDP client, `extract_tree`, `extract_snapshot`, `fast_page_data`, `detect_challenge`, `extract_markdown`, cookie persistence, `@id` auto-stamping.
- `src/stealth.rs` — Anti-detect stealth injection (`webdriver`, `userAgentData`, plugins, chrome runtime, taskbar geometry).
- `src/decision.rs` — Native `POST /v1/systemone` client for Drex (`drex-max-v2`/`drex-latest`), Jev (`jev-1.14`), and WebJev (`WebJev-35B-A3B`) with `429`/`529` retries.
- `src/llm.rs` — Multi-provider LLM client (Gemini, OpenAI-compatible, Anthropic, Ollama) with `tool_calls` flattening.
- `src/agent.rs` — Unified `AgentSession` (System-1 decision loop, LLM loop, `/slash` REPL, event streaming, script recording).
- `src/headed_ui.rs` — Embedded Axum WebSocket live-view UI with inline AI prompt bar, Stop takeover, and Save Script.
- `src/mcp.rs` — 30-tool MCP server (stdio + multi-session HTTP with `Mcp-Session-Id` tab isolation).
- `src/script.rs` — `MoliScript` v1 JSON serializer and deterministic zero-token replayer.

## Benchmark Snapshot (Linux x86_64, 4 vCPU, 8 GiB RAM, Datacenter IP)
- **Cold start (median of 3)**: `0.041 s`
- **Idle RAM**: `15.38 MB` (`molipanda` binary: `5.39 MB`, `moli` binary: `108.04 MB`)
- **Multi-tab RAM**: `+6.35 MB` per additional tab (`122.14 MB` total for 5 tabs)
- **17-site real-world suite**: `0.57 s` avg DCL, `204.47 MB` avg settled RAM, releases memory between sites
- **MCP tool discovery**: 30 tools in `5,835` bytes (~`1,459` tokens)

## Low-Token AI Agent Architecture (v0.4.0)
- **Headless + Headed Dual Mode**: Default headless (15.4 MB idle RAM, 41 ms cold start) or `--headed` live interactive UI with inline AI prompt box, manual mouse/keyboard control, and runtime `/headed` / `/headless` switching.
- **85%+ Pruned Shadow DOM & Same-Origin Iframe Tree**: Pierces open Shadow DOMs and same-origin iframes into compact numbered `[@id]` refs.
- **DOM Delta Diffing**: On repeat steps on the same URL, sends only changed/new interactive elements to cut repeat-step token consumption.
- **Native `isTrusted: true` CDP Clicks**: Dispatches native `Input.dispatchMouseEvent` (`mouseMoved` -> `mousePressed` -> `mouseReleased`) at element center coordinates (with automatic JS fallback).
- **System-1 + System-2 Hybrid Routing**: Drex (`drex-max-v2`/`drex-latest`), TypeSafe Jev (`jev-1.14`), Lexmount WebJev (`WebJev-35B-A3B`), or OpenRouter Decisions (`openrouter-drex`/`openrouter-jev`) handle fast single-pass decisions (~171 ms, zero output tokens); low-confidence steps automatically escalate to a configured System-2 LLM or pause for human takeover in the Headed UI.
- **Works Without Any AI Keys Too**: Full CLI (`fetch`, `run`, `doctor`), `--no-llm` REPL, Headed UI manual browsing, and 30-tool MCP server work out of the box with zero API keys.

## Built-In DevTools & Structured Scraping (v0.4.0)
- **DevTools Console (`console_logs` / `/console` / Headed UI Console drawer)**: Captures `Runtime.consoleAPICalled`, `Runtime.exceptionThrown`, and `Log.entryAdded` in a bounded 200-entry ring buffer.
- **DevTools Network (`network_log`, `network_body` / `/network` / Headed UI Network drawer)**: Captures HTTP method, status, MIME type, URL, failures, and extracts XHR/fetch/GraphQL JSON response bodies directly via `Network.getResponseBody`.
- **Performance Metrics (`performance_metrics` / `/perf`)**: Reports DCL, Load, FP, FCP, DOM node count, resource count, and JS heap in one call.
- **Fast Structured Scraper (`scrape_structured`)**: Extracts clean JSON arrays using `item_selector` + field map (`css_selector` or `css_selector@attr`) in a single CDP roundtrip.
