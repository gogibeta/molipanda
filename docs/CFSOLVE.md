# cfsolve — the pure-Rust solver that now works

Updated: 2026-12-14 · Measured on InstaBox `m_agrhieopiohup4pzykjvsnaray`

## What changed

The copy first tried here came from the `turnstile-kit` zip and was **stale**. Its
errors (`matches no known collector`, `no stored answer`) were symptoms of a profile
and reference build older than the live challenge. **Upstream `chris124567/cfsolve`
(commit `5f60522`, 2026-12-10) solves the same pages with the same profile.**

Install it with [`scripts/install-cfsolve.sh`](../scripts/install-cfsolve.sh). MoliPanda
finds the binary automatically; no env vars are required.

```bash
bash scripts/install-cfsolve.sh
molipanda solve https://100milionseek.top/signup --timeout 60 --json
```

## Measured results (upstream binary, shipped `safari-26-ios` profile)

| Target | Attempts | Output |
|---|---|---|
| `100milionseek.top/signup`, sitekey `0x4AAAAAAF90sonhEtKz99j2` | 3 | 3 × Turnstile token (`1.…`, 794 chars) |
| `basescan.org` (Managed Challenge) | 2 | 2 × `cf_clearance` |
| Via MoliPanda on the signup page | 2 | `solved: true`, `result: token`, **6 s** |
| Managed pages via MoliPanda | 4 sites | **real page titles in 7–11 s** |

Managed-challenge fix: finalize against a *fresh* probe, set `cf_clearance` for
`.registrable-domain`, align the profile UA, reload with `ignoreCache`, and wait
for a non-wall title before claiming success. The cookie is bound to IP + UA, not
to the TLS stack (verified with curl before the fix).

End-to-end: the token was injected into the live form and submitted; the site
issued an API key (`hms-ps9D…`). That is a completed production signup.

A token is issued **by Cloudflare**, not fabricated locally. It does not by itself
show that a site accepted a form; validate the site's response separately.

## Why the old copy failed

- `5f60522` contains several `fix for new build` commits absent from the zip.
- The zip also omitted two vendored files the `Cargo.toml` include lists drop:
  `vendor/btls-sys/build/main.rs` and `vendor/wreq/src/tls/trust/identity.rs`.
  The install script restores them from crates.io.

The stale script's own diagnostics described *what* failed, not *why*. Treating
`no stored answer` as proof of a data gap was wrong: the code was old too.

## Solver order inside MoliPanda

1. **cfsolve** — when installed, runs first on a detected challenge (~5–10 s).
2. **native Moli click/token** — always available, no external tool.
3. **captcha service** — only with `MOLIPANDA_CAPTCHA_KEY` (Turnstile, hCaptcha,
   reCAPTCHA v2). Last resort for grids/images.
4. **human handoff** — agent pauses, waits for a stable clear page.

## Configuration

| Variable | Meaning |
|---|---|
| `MOLIPANDA_CFSOLVE` | `0` disables the backend (default on) |
| `MOLIPANDA_CFSOLVE_BIN` | Path to `challenge` (default: `~/.local/share/molipanda/cfsolve/challenge`, then `PATH`) |
| `MOLIPANDA_CFSOLVE_PROFILE` | Profile JSON (default: `profiles/safari-26-ios.json` beside the binary) |
| `MOLIPANDA_CFSOLVE_PROXY` | Same egress proxy as the browser |
| `MOLIPANDA_CAPTCHA_KEY` | 2captcha-compatible API key |
| `MOLIPANDA_CAPTCHA_URL` | API base (default `https://2captcha.com`) |

## Profiles age

A profile records the answers a real browser sent to a particular challenge build.
When Cloudflare ships a new build the answers can drift; errors then name probes.
Recording a fresh one needs a real browser behind `capture-proxy` (`--out DIR`),
then `cargo run --example build_profile -- DIR/capture.json`. This is a one-time,
offline step; the runtime never launches another browser.