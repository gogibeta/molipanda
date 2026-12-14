# TODO — ordered by what actually moves the needle

Rule: **one true test** decides everything.
`molipanda solve https://100milionseek.top/signup --timeout 40 --json`
Real sitekey `0x4AAAAAAF90sonhEtKz99j2`. Real Chrome on the same box/IP gets a 730-char
token. Until this command returns a real token, nothing is solved.

## P0 — get one real token

- [ ] **Make rejection visible.** Intercept the `/fo/` response in the challenge frame and
      record status + body per attempt, so “rejected” is a logged fact, not an inference.
      Log every attempt into one JSONL file for diffing.
- [ ] **Diff the proof against Chrome.** Capture the same `/fo/` payload from real Chrome on
      the same page (allowed as a *measurement oracle* only, never in the runtime) and diff
      field-by-field. The answer is encrypted, so compare structure, length and timing first.
- [ ] **Close the TLS gap.** JA4 is `t13d1310h2_…` (13 ciphers / 10 extensions); Chrome sends
      ~15 / ~16. libcurl+OpenSSL cannot add extensions, so evaluate linking a BoringSSL-based
      impersonating client for the *challenge host only*, or accept the gap and prove it is
      not causal by testing with a Chrome-shaped handshake.
- [ ] **Test the interactive path properly.** Use sitekey `3x00000000000000000000FF` (forces
      an interactive widget) on a local page. If a checkbox renders and a click yields a
      token, the DOM/click path is sound and the failure is purely the non-interactive proof.
- [ ] **Compare every JS probe value against Chrome** on the real-sitekey page:
      canvas hash, WebGL params, fonts, audio, `userAgentData` high-entropy values,
      `performance.memory`, `chrome.runtime`, plugin/mime arrays. Anything identical between
      two different families/engines is a tell.

## P0.5 — finish the cfsolve path (highest value right now)

- [ ] **Add a collector for the 46-feature probe** (`reference: null`, 159-char token).
      Dominant failure (4 of 6 runs) and a code gap, not a profile gap.

- [ ] Capture with `capture-proxy` from a real browser, then
      `build_profile <capture.json> > answers.json` beside a device profile.
- [ ] Verify standalone:
      `challenge --page <url> /tmp/s --solve --fingerprint <profile>` returns a token.
- [ ] Then `MOLIPANDA_CFSOLVE=1 molipanda solve <url> --json` must return `result: token`.
## P1 — make the reporting trustworthy

- [ ] Compile and run the `finalize_report` patch: `cargo check`, then
      `cargo test -p molipanda reporting_tests`.
- [ ] Add an integration check that fails if a report says `solved: true` while
      `challenge: true`.
- [ ] Make `blocked` / `test_token` / `none` distinct in the MCP schema and `llms.txt`, so an
      agent cannot mistake a dummy token for a solve.

## P2 — remove the machine-local hacks

- [ ] **`brunhild` IPv4 fallback in code.** The `/etc/hosts` pin is not reproducible.
      Add it to the engine resolver (or MoliPanda's launch env), with an env kill-switch.
- [ ] Verify a fresh box with no manual edits reproduces the `204` answer upload.
- [ ] Re-check that the default runtime starts no Chromium and `MOLIPANDA_SIDECAR` is off.

## P3 — coverage for other providers

- [ ] **hCaptcha**: currently detect + read only. Needs at least checkbox-then-token; image
      grids need a vision model or HITL.
- [ ] **reCAPTCHA v2**: same. v3 is score-only and needs no click, but needs a real session.
- [ ] **FriendlyCaptcha / ALTCHA / CAP**: token read exists; verify each on a live demo.
- [ ] Decide explicitly whether a vision model is in scope (it changes the “Rust-only, no
      extra runtime” constraint).

## P4 — docs

- [ ] Keep `docs/STATUS.md` as the only place that says what works.
- [ ] README / `CLOUDFLARE_SOLVER.md` / `MOLI_ENGINE_PATCH.md` must not claim a solve.
- [ ] Append to `docs/LESSONS.md` on every failed command or non-obvious discovery.