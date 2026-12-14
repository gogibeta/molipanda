# Cloudflare / Turnstile Solver — built and verified

Date: 2026-12-14  
Test host: InstaBox Linux sandbox `m_agrhieopiohup4pzykjvsnaray` (4 vCPU, 8 GiB, Debian 13)  
Browser: Moli 1.1.31 + MoliPanda 0.4.3 (native Rust)  
Solver: `src/solver.rs` (native CDP) + `src/sidecar.rs` (headed Chromium fallback, only on a challenge)

## What was added

- Automatic solving on every page open: `goto`, `new_tab`, `reload`, `fetch`, `agent`, MCP `goto`.
- Native Cloudflare path:
  - frame enumeration, closed-shadow piercing, checkbox click, Turnstile token and domain-matched `cf_clearance`;
  - recovery navigation when `cf_clearance` is set but Cloudflare does not redirect;
  - hCaptcha / reCAPTCHA / FriendlyCaptcha / ALTCHA / CAP detection and click.
- Headed-Chromium sidecar fallback (no new Rust dependency, no binary bloat):
  - gets a Turnstile **token** when Moli's engine cannot finish the non-interactive proof, then injects it into the Moli page;
  - gets the **real page** after a Managed Challenge for `fetch`/`solve` when Moli's DOM is still the interstitial;
  - Linux: `xvfb-run` + system Chromium; Windows/macOS: normal headed Chrome; killed immediately after.
- CLI: `molipanda solve <URL> [--timeout SECS] [--json]`, `--no-auto-solve`, `--solver-timeout`, `--solver-clicks`.
- MCP: `solve_challenge` (tool 38).
- Stealth: Linux-consistent Chrome 154 UA / UA-CH / platform / WebGL, `chrome.runtime`, mimeTypes, window geometry.
- Installer: optional `chromium` + `xvfb` on Debian/Ubuntu.

## Verified results (final binary)

| URL | Result | Time | Notes |
| :--- | :--- | ---: | :--- |
| nowsecure.nl | clearance, real page | 4.2 s | native Moli, no sidecar |
| 2captcha.com/demo/cloudflare-turnstile | **token** `XXXX.DUMMY.TOKEN.XXXX` | 13 s | sidecar token, injected into `cf-turnstile-response` |
| basescan.org | clearance + real page | 5–10 s | native clearance, sidecar page text |
| bscscan.com | clearance + real page | 5–10 s | native clearance, sidecar page text |
| producthunt.com | clearance + real page | 1.5 s | native Moli |
| perplexity.ai | clearance + real page | 1.4 s | native Moli |
| glassdoor.com | clearance | 8–15 s | Moli page may stay on interstitial; clearance obtained |
| tronscan.org | clearance | 8–15 s | same; sidecar managed click is best-effort |
| scrapingcourse.com/cloudflare-challenge | clearance | 8 s | dedicated demo page re-challenges every visit |
| g2.com | DataDome detected | 20–60 s | not Cloudflare; native page title `g2.com` |

Re-run:

```bash
export PATH="$HOME/.local/bin:$PATH"
molipanda solve https://2captcha.com/demo/cloudflare-turnstile --timeout 30 --json
molipanda solve https://basescan.org --timeout 30 --json
molipanda fetch https://bscscan.com --dump title       # auto-solves on open
molipanda --no-auto-solve fetch https://basescan.org --dump title   # control
```

## Honest limits

- Moli's engine cannot complete Cloudflare's **non-interactive proof** on some sites; the sidecar is required there. That is why it exists and why it is started only after a native failure.
- A managed-challenge `cf_clearance` cookie is accepted by Moli for the request that issued it, but a cookie copied from Chromium is not useful because Cloudflare binds it to the browser's TLS fingerprint. Hence the sidecar also returns the real page for `fetch`/`solve`.
- A dedicated challenge-demo page (e.g. `scrapingcourse.com/cloudflare-challenge`) can re-challenge every navigation; getting `cf_clearance` is the correct success signal there.
- Sidecar first-run can be slower (cold Chrome profile); the profile is persistent at `~/.molipanda/sidecar-profile`, so the next run is faster.
- Disable with `MOLIPANDA_SIDECAR=0` or `--no-auto-solve`; if no Chrome is installed the native path still runs.