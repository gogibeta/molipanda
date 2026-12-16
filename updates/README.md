# MoliPanda Updates & Architecture Guides

This folder tracks every major architectural upgrade, per-release changelog, and production operations guide for **MoliPanda** (`gogibeta/molipanda`).

| Document | Purpose |
|---|---|
| [`v0.7.2-rakazo-jev-drex-bridge.md`](./v0.7.2-rakazo-jev-drex-bridge.md) | `v0.7.2` Zero-key Rakazo JEV/DREX decision-engine & cache-safe context pruning compatibility: `[eN]` tree refs + `eN`/`@eN`/`[eN]`/`[@N]` click/fill resolution (`4.4 MB` binary, 16/16 tests) |
| [`v0.7.1-browsercontext-first-tab-and-network-responses.md`](./v0.7.1-browsercontext-first-tab-and-network-responses.md) | `v0.7.1` First-tab isolated `BrowserContext` Tier 3 teardown (`leaked_yt_all = set()`, `-137.2 MB` on Twitch, `0` orphans), Context.dev-style `network_responses` MCP tool (44th tool), zero-config Auto-GeoIP timezone, `4.4 MB` binary, and bundled `moli v1.1.32-mp.3` (`113 MB`, 4 native `speechSynthesis` voices) |
| [`v0.7.0-browsercontext-teardown-and-speed.md`](./v0.7.0-browsercontext-teardown-and-speed.md) | `v0.7.0` Atomic browser-level `Target.disposeBrowserContext` cross-site Tier 3 teardown, zero-alloc solver probe (`0.173s` example / `0.995s` Wikipedia), clean `network_log`/`network_body` (`0` HN `res_*`, structured `-32000`), and `MOLIPANDA_SKIP_RUNTIME_ENABLE=1` |
| [`v0.6.4-solver-cdp-teardown.md`](./v0.6.4-solver-cdp-teardown.md) | `v0.6.4` Instant hCaptcha/reCAPTCHA classification & fast-fail, CDP `Target.closeTarget` cross-site teardown, `network_log`/`network_body` dedup & clean `res_*` handling, zero `window` Symbol residue & native WebGL fast-path |
| [`v0.6.3-creepjs-parity-and-teardown.md`](./v0.6.3-creepjs-parity-and-teardown.md) | `v0.6.3` CreepJS `25% / 0% / 0%` parity with CloakBrowser, cross-site Tier 3 renderer teardown, honest non-HeadlessChrome Tier 3 UA, native `TZ` Worker propagation, CDP buffer caps, `new_tab` routing & CAPTCHA fast-fail |
| [`v0.6.2-ram-optimization.md`](./v0.6.2-ram-optimization.md) | `v0.6.2` Peak RAM optimization: single-browser-resident policy, lean headless Tier 3 Chromium flags, opt-in JS net tap (native `fetch.toString()`), and Tier 3 SPA hydration settle |
| [`v0.6.1-creepjs-stealth.md`](./v0.6.1-creepjs-stealth.md) | `v0.6.1` CreepJS `0% headless` fix: coherent `availHeight`/`outerHeight`/`innerHeight`, `Proxy(nativeToString)`, and blob `Worker` OS sync |
| [`v0.6.0-perf-stealth-fixes.md`](./v0.6.0-perf-stealth-fixes.md) | Complete `v0.6.0` changelog: 4-phase performance, auto-demote RAM reclaim, CreepJS stealth fixes, `--wait-until`/`--block-trackers`/`--timezone`, `ffprobe` & stream EOF exit, and DevTools/solver polish |
| [`ARCHITECTURE.md`](./ARCHITECTURE.md) | Super-level **3-Tier Hybrid Pure-Rust Browser Architecture** (Moli + Direct Stream Fast-Path + Hardened Chromium Fallback), universal fallback state machine, cookie migration, and module map |
| [`v0.5.0-hybrid-engine.md`](./v0.5.0-hybrid-engine.md) | Complete `v0.5.0` changelog: every new/modified file, CLI flags, 7 new MCP tools, env vars, and live test results |
| [`STREAMING_AND_MEET_GUIDE.md`](./STREAMING_AND_MEET_GUIDE.md) | Production guide for zero-browser YouTube streaming (Tier 2), Google Meet 720p/1080p capture with Xvfb + PipeWire/PulseAudio null sink + OBS / C++ / Rust streamers (Tier 3), GPU acceleration, and cgroup RAM limits |
| [`v0.4.7-opencode-rakazo.md`](./v0.4.7-opencode-rakazo.md) | Complete `v0.4.7` changelog: zero-key external agent MCP mode, `molipanda integrate` (OpenCode, Rakazo, Claude, Cursor), universal Drex/Jev auto-discovery, and Streamable-HTTP compliance |

See also the root [`README.md`](../README.md), machine-readable [`llms.txt`](../llms.txt), and developer internals in [`docs/`](../docs/INDEX.md).
