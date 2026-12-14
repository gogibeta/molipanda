# Handoff — continue here

Updated: 2026-12-14 · Read [`../STATUS.md`](../STATUS.md) first, then [`../MISTAKES.md`](../MISTAKES.md).

## Where things run

- Code: `C:\Users\akasa\Projects\molipanda` (this repo, branch `main`).
- Engine source + build host: InstaBox machine `m_agrhieopiohup4pzykjvsnaray`
  (`/data/moli-src`, binaries in `/data/home/.local/bin/`).
- Use a securely configured connection; never echo access credentials.

## Solver (working)

Pure-Rust `cfsolve` (upstream `5f60522`) solves production Turnstile in ~6 s and a
real signup completed end to end (API key issued). Install with
`bash scripts/install-cfsolve.sh`; MoliPanda finds it automatically and runs it
before the native click path. Managed-challenge clearance is obtained but Moli is
still walled (TLS binding). See `STATUS.md` and `CFSOLVE_PATCHES.md`.

## Current state

- Prior InstaBox installation: patched Moli 1.1.32 and MoliPanda 0.4.3.
  The new controller changes are local. Do not assume the installed binary
  contains them. The machine-local hosts change is still an environment difference.
- See [STATUS.md](../STATUS.md) for site results, test scope and open questions.
  No evidence identifies a single remaining fix. A response string is not
  proof of application acceptance.
- Agent, serve and MCP navigation use human handoff. The shared wait updates
  the headed UI, binds the wait to one tab and origin, and refreshes the page
  context after stable observations. [Contract and sources](../CLOUDFLARE_SOLVER.md).
- Next: run the controlled fixture on Moli via the supplied machine when
  securely connected. See [TODO.md](../TODO.md). Do not reuse the credential
  exposed in earlier history.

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
