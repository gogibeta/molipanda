# Cloudflare / Turnstile solver — implementation notes and live tests

Date: 2026-12-14  
Host: InstaBox Linux sandbox `m_agrhieopiohup4pzykjvsnaray` (Debian 13, 4 vCPU / 8 GiB)  
Engine: **patched Moli 1.1.32** (see `MOLI_ENGINE_PATCH.md`)  
Controller: MoliPanda 0.4.3, native Rust. **No Chromium in the default path.**

## Root cause found

Stock Moli got past the TCP/TLS layer but Cloudflare's non-interactive proof
never completed. The challenge iframe showed:

```
TypeError: Failed to execute 'Worker': This document requires 'TrustedScriptURL'
assignment for the 'Worker constructor' sink.
```

The engine also exposed a Windows platform / Client Hints inside the Linux
challenge iframe, and returned empty WebGL vendor/renderer strings there. The
three fixes are recorded in `MOLI_ENGINE_PATCH.md`.

## What the solver does

- Runs automatically on `goto`, `new_tab`, `reload`, `fetch`, agent loops and the
  `solve_challenge` MCP tool.
- Detects Turnstile, Managed Challenge, hCaptcha, reCAPTCHA, FriendlyCaptcha,
  ALTCHA and CAP.
- Enumerates frames, pierces closed shadow roots, clicks the real checkbox,
  reads `cf-turnstile-response`, `window.turnstile.getResponse()`, and a
  domain-matched `cf_clearance`.
- Re-navigates once when `cf_clearance` is present but Cloudflare does not
  redirect.
- `--no-auto-solve`, `--solver-timeout`, `--solver-clicks` control it.

## Live tests (patched native engine)

Current truth lives in [`STATUS.md`](STATUS.md). The table below records what a command
actually printed, not what was hoped for.

| URL | Result |
| :--- | :--- |
| demo.turnstile.workers.dev | dummy `XXXX.DUMMY.TOKEN.XXXX` (**test sitekey**) |
| 2captcha.com/demo/cloudflare-turnstile | dummy `XXXX.DUMMY.TOKEN.XXXX` (**test sitekey**) |
| **100milionseek.top/signup** | **no token** (real sitekey `0x4AAAAAAF90sonhEtKz99j2`) |
| nowsecure.nl / producthunt.com / dnstest.dev | real page, no challenge needed |
| basescan.org / bscscan.com / tronscan.org / glassdoor.com | `cf_clearance` stored, **wall still shown** |
| g2.com | DataDome (not Cloudflare) |

The dummy token is issued without validating any proof, so it proves the pipeline
runs — not that a challenge was solved.

On a real sitekey the proof POST to `/cdn-cgi/challenge-platform/h/b/fo/…` is
rejected and Cloudflare returns a fresh ~276 KB program. No real-sitekey token has
ever been observed. Real Chrome on the same host and IP gets a 730-char token,
which is why this is treated as an engine gap rather than an IP reputation issue.

Fixed along the way but **not** causal: `brunhild` is IPv6-only (upload was dead
on IPv4-only hosts) and every canvas font family measured identically.

## Reproduce

```bash
export PATH="$HOME/.local/bin:$PATH"
molipanda doctor
molipanda solve https://basescan.org --timeout 30 --json
molipanda solve https://2captcha.com/demo/cloudflare-turnstile --timeout 30 --json
molipanda fetch https://bscscan.com --dump title
molipanda --no-auto-solve fetch https://basescan.org --dump title
```