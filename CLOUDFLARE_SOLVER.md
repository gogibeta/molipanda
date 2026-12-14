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

| URL | Result |
| :--- | :--- |
| nowsecure.nl | real page, native, ~4 s |
| 2captcha.com/demo/cloudflare-turnstile | page loaded, token capture still flaky in Moli's widget iframe |
| basescan.org | `cf_clearance` obtained, ~5 s |
| bscscan.com | `cf_clearance` obtained |
| tronscan.org | `cf_clearance` obtained, page may still show interstitial |
| producthunt.com / perplexity.ai | real page, native, ~1.5 s |
| glassdoor.com | `cf_clearance` obtained |
| scrapingcourse.com/cloudflare-challenge | `cf_clearance` obtained; dedicated demo re-challenges every visit |
| g2.com | DataDome (not Cloudflare) |

The remaining visible limit is presentation, not token collection: Moli's canvas
text uses an internal bitmap font, so a strict challenge can keep the
interstitial even after a valid `cf_clearance` is stored. The optional headed
Chromium sidecar (`MOLIPANDA_SIDECAR=1`) is off by default and exists only for
that last case; the default install never starts it.

## Reproduce

```bash
export PATH="$HOME/.local/bin:$PATH"
molipanda doctor
molipanda solve https://basescan.org --timeout 30 --json
molipanda solve https://2captcha.com/demo/cloudflare-turnstile --timeout 30 --json
molipanda fetch https://bscscan.com --dump title
molipanda --no-auto-solve fetch https://basescan.org --dump title
```