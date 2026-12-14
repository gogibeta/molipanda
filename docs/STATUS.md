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

## Managed challenges (partial)

`basescan.org` and `bscscan.com`: cfsolve obtains a valid `cf_clearance` in ~5 s,
but Moli is still shown "Just a moment…" after the cookie is installed and the UA
is aligned. The cookie is likely bound to the solver's TLS identity, which Moli's
engine does not reproduce. Turnstile widgets (the signup path) are unaffected.

## Still open

- [x] Validate a full signup end to end (confirmation + API key observed)
- [ ] Managed-challenge cookies across engines (blocks basescan/bscscan)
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