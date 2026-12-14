# STATUS — what actually works

Updated: 2026-12-14 · Engine: patched Moli 1.1.32 · Controller: 0.4.3 + local changes

## Headline

**A production Turnstile sitekey is now solved, and Managed Challenges are cleared,
by pure-Rust `cfsolve` — no Chromium at runtime.**

## Measured today (InstaBox, upstream cfsolve `5f60522`)

| Command | Target | Result |
|---|---|---|
| `challenge … --sitekey 0x4AAAAAAF90sonhEtKz99j2` | 100milionseek.top/signup | **3 / 3 tokens** (794 chars) |
| `challenge …` (managed) | basescan.org | **2 / 2 `cf_clearance`** |
| `molipanda solve … --json` | 100milionseek.top/signup | **2 / 2 `solved: true`, `result: token`** |

`molipanda solve` now tries cfsolve first (~5–10 s), so the previous 60 s native
timeout is no longer on the success path.

### End-to-end proof: an account was created

Moli drove the signup page, cfsolve issued a token in 6 s, the token was injected
and the form submitted. The site returned **YOUR API KEY** (`hms-ps9D…`, redacted)
— a real production signup completed without Chromium.

A token proves Cloudflare accepted the proof. It does **not** prove that a site
accepted a form; check the confirmation page or the saved record.

## Local controller checks

- `cargo check --locked` clean; `cargo test --locked --bins` **12 / 12**.
- `cargo clippy --locked --bins --tests` completes (pre-existing warnings only).
- Loopback CDP + model fixture: agent pauses on a challenge, ignores a manual
  recheck while blocked, resumes only on two stable ready observations, and the
  model then receives the fresh page. Timeout, cancel, tab change, origin change
  and misleading success reports are covered.
- Ten controlled DOM cases pass in the development browser (hidden widgets,
  script-only pages, blank documents, interstitials, visible widgets).
- Ten-point detector now treats a long, non-dummy response token as answered.

## Managed challenges (working)

Clearance now works **inside Moli**. The controller had two bugs, not the engine:

1. It finalized against the observation taken *before* the reload, so a cleared
   page was still judged by the old wall.
2. The cookie was host-only and the User-Agent was not aligned, so Cloudflare
   re-challenged. It is now set for `.domain`, the profile UA is applied, the
   reload bypasses cache and polls until the title is a real page.

| Site | Result | Time |
|---|---|---|
| basescan.org | `Base (ETH) Blockchain Explorer` | 7 s |
| bscscan.com | `BNB Smart Chain (BNB) Blockchain Explorer` | 8 s |
| tronscan.org | `TRONSCAN …` | 8 s |
| glassdoor.com | `Glassdoor \| Reviews, Salaries …` | 11 s |
| 100milionseek.top/signup | token → account created | 5–6 s |

`molipanda fetch <url> --dump title` returns the real title after the automatic
solve, so the agent can immediately act on the next page.

## Install test (fresh HOME, 2026-12-14)

Two clean runs on InstaBox:

| Scenario | Result |
|---|---|
| **No build tools** (PATH masked: cargo/git/cmake/nasm absent) | prebuilt solver downloaded, `status ready`, **794-char token**, basescan **7 s**, signup `solved: true` |
| **Fresh machine** (empty HOME, no moli) | installer built molipanda (43 s) and installed **moli 1.1.31** from lexmount releases |
| Real install | `install.sh --from-source` → molipanda + Moli + solver, all in one run |

The old `moli.sh` installer is **dead** (HTTP 000); the installer now uses
`github.com/lexmount/moli/releases`. The solver is published as
`cfsolve-<platform>-<arch>.tar.gz` (default is `gogibeta/molipanda` release `cfsolve-latest` (public); private overrides may need `GH_TOKEN`,
override with `MOLIPANDA_CFSOLVE_DIST`), so no Rust/CMake/nasm is needed.



Simulated a new device on InstaBox with an empty `HOME=/data/testhome`:

```bash
bash install.sh --from-source --no-moli
# 39 s  build molipanda
# ~4 min build cfsolve (once)
# status ready: moli, cfsolve, profile all found
molipanda setup --verify   # token, 794 chars, 5 s
molipanda fetch https://basescan.org --dump title   # real title, 6 s
```

The solver installer is **embedded in the binary**, so a downloaded release can
set itself up with `molipanda setup --install-cfsolve` without a repository
checkout. Only the Moli engine install (already present here) was not re-run.

## Project layout

```
src/          Rust modules (solver, cfsolve, captcha_api, setup, agent, cdp, ...)
scripts/      install-cfsolve.sh (embedded by setup)
docs/         STATUS (evidence), CFSOLVE, CLOUDFLARE_SOLVER, TODO, LESSONS
install.sh    one-command installer (release or --from-source)
install.ps1   Windows installer
```

## Still open

- [x] Validate a full signup end to end (confirmation + API key observed)
- [x] Managed-challenge clearance inside Moli (basescan, bscscan, tronscan, glassdoor)
- [ ] Validate a full login end to end (form submit → confirmation) and
      confirm the agent does not resubmit after a human action.
- [ ] Re-run hCaptcha / reCAPTCHA on owned test keys; the paid API tier is
      implemented but untested against a live key.
- [ ] Re-record a profile when a future challenge build makes probes drift.
- [ ] Retest on a fresh host with no manual `/etc/hosts` change.

## Engine notes (historical)

Fontconfig font metrics and the Trusted-Types worker sink were real fixes; neither
was shown to be causal. The authentication host's manual IPv4 pin remains local to
the old box. See [MOLI_ENGINE_PATCH.md](MOLI_ENGINE_PATCH.md).