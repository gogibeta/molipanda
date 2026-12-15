# MoliPanda Super-Level Architecture (v0.5.0)

MoliPanda is a **100% pure-Rust AI browser control plane** (zero Node.js, zero Python runtime dependencies) that routes every workload to the **lightest capable engine tier** while exposing one unified CDP / MCP / CLI / Agent interface.

## 1. Three-Tier Hybrid Engine Topology

```text
+-------------------------------------------------------------------------+
|               MoliPanda Pure-Rust Control Plane (6 MB)                  |
|  CLI  |  43/45 MCP Tools (stdio + Streamable HTTP)  |  Agent + Replay   |
|  DevTools  |  cfsolve / HITL Solver  |  EngineRouter (src/engine.rs)    |
+-------------------------------------------------------------------------+
         |                           |                            |
         | Default (95% web/AI)      | Zero-Browser Media         | Universal Fallback
         v                           v                            v
+-------------------+     +-----------------------+     +----------------------------+
| TIER 1: Moli      |     | TIER 2: Direct Stream |     | TIER 3: Media Browser      |
| (src/moli.rs)     |     | (src/stream.rs)       |     | (src/media_browser.rs)     |
|                   |     |                       |     |                            |
| V8 + Stylo/Taffy  |     | yt-dlp + ffmpeg / mpv |     | Hardened ungoogled-chromium|
| ~60-150 MB RAM    |     | ~40-80 MB RAM         |     | ~350-650 MB RAM (1 tab)    |
| 9 ms cold start   |     | <2% CPU (-c copy)     |     | Xvfb + Pulse/PipeWire sink |
| CDP WebSocket     |     | No browser at all     |     | Same pure-Rust src/cdp.rs! |
+-------------------+     +-----------------------+     +----------------------------+
```

## 2. Universal Automatic Fallback State Machine (`--engine auto`)

When running in the default `--engine auto` mode, MoliPanda starts on **Tier 1 (Moli)** so idle and normal browsing stays at ~60–150 MB RAM. Escalation to **Tier 3 (Hardened Chromium)** happens automatically via **three triggers**:

1. **Proactive Media / WebRTC Domain Routing (`classify_media_url`):**
   Before wasting a round-trip on Moli, URLs known to require live WebRTC, video/audio decode, DRM/EME, or heavy GPU compositing route directly to Tier 3:
   - Conferencing / WebRTC: `meet.google.com`, `zoom.us`, `teams.microsoft.com`, `teams.live.com`, `discord.com`, `meet.jit.si`, `whereby.com`, `daily.co`, `gather.town`, `webex.com`
   - Video / Live / DRM: `youtube.com`, `youtu.be`, `music.youtube.com`, `twitch.tv`, `kick.com`, `vimeo.com`, `netflix.com`, `open.spotify.com`
   - Heavy Canvas / WebGL: `figma.com`, `canva.com`
   - Custom user domains via `MOLIPANDA_MEDIA_DOMAINS=domain1.com,domain2.com`
2. **Reactive Capability Probe (`MOLI_INCOMPATIBILITY_PROBE_JS`):**
   After every navigation on Moli, MoliPanda runs a lightweight (<1 ms) DOM probe. If the page displays an explicit unsupported-browser / WebRTC / WebGL notice, OR contains a real `<video>` element that cannot decode (`videoWidth === 0` or `currentTime === 0`), MoliPanda automatically escalates to Tier 3.
3. **Reactive Navigation Error / Hang Fallback:**
   If Moli hangs, crashes, or returns a navigation error on a heavy JS SPA (such as complex enterprise portals), MoliPanda automatically escalates to Tier 3 and retries the navigation.

### Zero-Restart Live Backend Swap & Cookie Migration
When escalating from Tier 1 → Tier 3 (or switching back Tier 3 → Tier 1 to reclaim RAM):
1. `BrowserController::get_cookies()` snapshots active cookies from the current engine.
2. `EngineRouter` lazily spawns the target engine (`MediaBrowserProcess` or `MoliProcess`).
3. `BrowserController::switch_backend(new_http_base)` atomically swaps the `RwLock<String>` CDP endpoint, clears stale tab handles, and attaches to the new engine's tab — **without restarting the MCP server or dropping the agent session**.
4. Cookies are re-hydrated into the target engine via CDP `Network.setCookie`, and navigation proceeds seamlessly.
5. Calling `switch_engine(engine="moli", shutdown_previous=true)` tears down Tier 3 Chromium, Xvfb, and any PulseAudio/PipeWire null sink to immediately reclaim ~400+ MB RAM.

## 3. Resource & Performance Budget

| Workload | Engine Tier | Typical RAM | Typical CPU | Notes |
|---|---|---|---|---|
| Scraping, forms, MCP web tasks, Cloudflare | Tier 1: Moli | 60–150 MB | <5% | Fastest cold start (~9 ms) |
| YouTube / HLS / MP4 record or RTMP relay | Tier 2: Direct Stream | 40–80 MB | <2% (`-c copy`) | Zero browser overhead |
| Google Meet / Zoom / Teams (CPU-only VM) | Tier 3: Tuned Chromium | 350–650 MB | 1.2–2.5 cores | Spotlight + muted mic/cam |
| Google Meet / YouTube (with GPU VA-API/NVENC) | Tier 3 + `--gpu` | 400–650 MB | 15–30% of 1 core | Set `MOLIPANDA_MEDIA_GPU=1` |

## 4. Source Module Map

| Module | Responsibility |
|---|---|
| `src/engine.rs` | Top-level `EngineRouter`, `EngineMode` (`auto`/`moli`/`media`), proactive classifier, reactive probe, live cookie migration, and fallback history |
| `src/media_browser.rs` | Tier 3 hardened `ungoogled-chromium` / Chromium launcher, low-RAM flags, isolated `Xvfb` + PulseAudio/PipeWire null sink lifecycle, `GOOGLE_MEET_OPTIMIZE_JS` |
| `src/stream.rs` | Tier 2 zero-browser direct media manager (`yt-dlp` inspect, `ffmpeg` `-c copy` record/relay, `mpv` play) |
| `src/cdp.rs` | Engine-agnostic pure-Rust CDP WebSocket client (`BrowserController::switch_backend`), DOM tree/delta, DevTools console/network/XHR tap, stealth, challenge detector |
| `src/moli.rs` | Tier 1 Moli process discovery, spawn, realtime/lazy layout, and shutdown |
| `src/mcp.rs` | Native stdio & Streamable-HTTP (`2025-03-26`) MCP server with 43 direct tools (45 with Drex/Jev), zero-key mode, `/health`, Bearer auth |
| `src/env_loader.rs` | Optional `.env` and OpenCode `auth.json` Drex/Jev/WebJev/OpenRouter auto-discovery |
| `src/integrate.rs` | One-command MCP setup for OpenCode, Rakazo, Claude Code, and Cursor |
| `src/solver.rs` / `cfsolve.rs` / `captcha_api.rs` / `sidecar.rs` | Multi-backend Cloudflare/Turnstile solver chain & HITL challenge handoff |
| `src/headed_ui.rs` | Interactive browser-based WebSocket live-view UI with inline AI prompt & HITL banner |
