# Handoff — continue here

Updated: 2026-12-14 · Read [`../STATUS.md`](../STATUS.md) first, then [`../MISTAKES.md`](../MISTAKES.md).

## Where things run

- Code: `C:\Users\akasa\Projects\molipanda` (this repo, branch `main`).
- Engine source + build host: InstaBox machine `m_agrhieopiohup4pzykjvsnaray`
  (`/data/moli-src`, binaries in `/data/home/.local/bin/`).
- The API key is **not** in this repo; it lives in the opencode secrets store. Never echo it.

## Current binary state

| Thing | State |
|---|---|
| `moli` on the box | patched 1.1.32, installed |
| `molipanda` on the box | 0.4.3 installed |
| canvas fontconfig fix | built, installed, measured |
| `brunhild` IPv4 pin | **manual `/etc/hosts` entry only** |
| `finalize_report` reporting patch | **written, not compiled** |
| Chromium / Xvfb | absent |

## The one command that matters

```bash
export PATH="$HOME/.local/bin:$PATH"
molipanda solve https://100milionseek.top/signup --timeout 40 --json
```

Real sitekey. Expect `tokenlen: 0` today. When this returns a ~700-char token, the work is done.

## Rebuild the engine

```bash
cd /data/moli-src
export PATH="$HOME/.cargo/bin:$PATH"
nohup bash -lc 'cargo build --release -p moli' >/data/moli-build.log 2>&1 &
# ~7.5 min; poll with: tail -3 /data/moli-build.log; pgrep -f 'cargo build --release -p moli'
install -m755 target/release/moli "$HOME/.local/bin/moli"
```

Before any full build, run `cargo check -q -p <touched-crate>` — the link step is the expensive
part and compile errors there cost 7 minutes each.

## Known trap

`bindgen 0.73.2` fails against `syn 3` + `prettyplease 0.2` in `aws-lc-sys`. The local registry
copy is patched to `return Ok(tokens.to_string());`. Re-apply after a `cargo` registry refresh.

## What was true at handoff

- No real-sitekey token has ever been observed.
- `cf_clearance` is collected on managed-challenge sites but the interstitial stays.
- Dummy sitekeys produce `XXXX.DUMMY.TOKEN.XXXX` in ~1.4 s — that proves plumbing, not solving.
- The challenge proof POST (`/fo/…`) is **rejected** on real sitekeys and a fresh ~276 KB
  program is returned.

## Next three actions

1. `cargo check` + `cargo test -p molipanda reporting_tests` for the reporting patch.
2. Make the `/fo/` rejection observable (log status + body per attempt).
3. Run the interactive `3x…FF` sitekey test to separate “DOM/click broken” from
   “non-interactive proof rejected”.