# AGENTS.md — working rules for this repository

MoliPanda is a pure-Rust AI browser controller built on the **Moli** engine.
It adds an autonomous agent loop, an MCP server, a headed live view, script
replay, and a multi-backend CAPTCHA/Cloudflare solver. No Chromium is required
at runtime.

## Quick start (users)

```bash
curl -fsSL https://raw.githubusercontent.com/gogibeta/molipanda/main/install.sh | bash
molipanda setup --verify          # checks Moli + solver, solves a live widget
molipanda fetch https://basescan.org --dump title
```

Windows: `.\install.ps1`, then `molipanda setup --install-cfsolve`.

`install.sh` installs Moli from `github.com/lexmount/moli/releases` when it is
missing, downloads the prebuilt solver when one exists, and falls back to a
source build (`bash`, `git`, Rust, CMake, nasm) otherwise.

## Build and test (developers)

```bash
cargo build --release --locked
cargo test --locked --bins          # 12 tests, includes loopback CDP/model fixtures
cargo clippy --locked --bins --tests
```

Run a single module's tests: `cargo test --locked --bins handoff_tests`.

## Layout

| Path | Contents |
|---|---|
| `src/main.rs` | CLI, command dispatch, environment wiring |
| `src/moli.rs` | Engine discovery, spawn, ports |
| `src/cdp.rs` | CDP client, browser actions, challenge detector |
| `src/solver.rs` | Native click/token path, solver chain, reporting rules |
| `src/cfsolve.rs` | Out-of-process pure-Rust solver + token/clearance injection |
| `src/captcha_api.rs` | Optional 2captcha-compatible tier |
| `src/setup.rs` | `molipanda setup`, embedded installer, live verification |
| `src/agent.rs` | Agent loops and human-verification handoff |
| `src/headed_ui.rs` | Live-view UI and WebSocket bridge |
| `src/mcp.rs` | MCP tools |
| `scripts/install-cfsolve.sh` | Solver install (prebuilt, else build) |
| `docs/` | Status, solver notes, lessons, TODO |

## Solver contract

Order inside `solve_current`: **cfsolve → native Moli click/token → captcha API
(only with a key) → human handoff**.

| Variable | Purpose |
|---|---|
| `MOLIPANDA_CFSOLVE` | `0` disables the pure-Rust solver |
| `MOLIPANDA_CFSOLVE_BIN` / `_PROFILE` / `_PROXY` | Override binary, profile or egress |
| `MOLIPANDA_CFSOLVE_DIST` | Prebuilt asset base (default: this repo's `cfsolve-latest` release) |
| `MOLIPANDA_CAPTCHA_KEY` / `_URL` | Paid CAPTCHA tier |
| `MOLIPANDA_AGENT_AUTO_SOLVE` | `0` makes the agent ask the human first |
| `MOLIPANDA_HITL_TIMEOUT_SECS` | Human-wait budget (default 180) |

Installed solver lives at `~/.local/share/molipanda/cfsolve/` (`challenge` +
`profiles/`). A profile is recorded against a Cloudflare challenge build and can
age; refresh it offline with `capture-proxy` + `build_profile`.

Reporting rules: `blocked`, `test_token`, `none`, `token` and `clearance` are
distinct. A token is not proof a site accepted it; verify the page/record.
Never resume the agent from a button press alone — require stable observations.

## Publishing the prebuilt solver

Assets are attached to the mutable `cfsolve-latest` release:

```bash
bash scripts/install-cfsolve.sh --from-source   # build locally
tar -czf cfsolve-linux-x86_64.tar.gz -C pkg cfsolve
gh release upload cfsolve-latest cfsolve-linux-x86_64.tar.gz --clobber
```

`.github/workflows/cfsolve.yml` builds Linux/Windows archives (macOS runners need paid minutes).
Keep the release public so the installer works without authentication.

## Conventions

- Pure Rust; no Node/Python runtime, no bundled browser. The Chrome sidecar is
  opt-in (`MOLIPANDA_SIDECAR=1`).
- Keep ordinary pages fast: challenges cost one cheap probe; solving starts only
  when a challenge is detected.
- Report measured results, not estimates. Update `docs/STATUS.md` with evidence.
- After a failed command or a surprising finding, append one line to
  `docs/LESSONS.md` as `TRIGGER -> RULE`.

## Docs

`docs/STATUS.md` (what works) · `docs/CFSOLVE.md` (solver) ·
`docs/CLOUDFLARE_SOLVER.md` (handoff contract) · `docs/TODO.md` ·
`docs/LESSONS.md` · `docs/MISTAKES.md` · `docs/INDEX.md`.