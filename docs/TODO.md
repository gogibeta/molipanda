# TODO

## Solver

- [x] Pure-Rust Turnstile token on a production sitekey (3/3).
- [x] End-to-end signup with the injected token (API key issued).
- [ ] Managed-challenge clearance: Moli still walled after cookie + UA align;
      investigate TLS binding or import cfsolve's full cookie set.
- [ ] Live-test the paid captcha API tier with a real key.

## Verify on Moli

- [ ] Run the [controlled handoff checks](CLOUDFLARE_SOLVER.md#repeatable-checks) on
      the installed Moli build with a rebuilt controller. Record versions, browser
      observations and server results in [STATUS.md](STATUS.md).
- [ ] Test a late-opening headed client, manual cancellation, a persistent widget
      after submission and a genuine cross-origin redirect.
- [ ] Exercise supported test configurations on an owned application for Turnstile,
      hCaptcha and reCAPTCHA. Include an invalid response, expiration and a denied
      submission. Check that the agent does not duplicate a submission.
- [ ] Check the default runtime on a fresh host with no manual resolver changes
      or secondary browser. Document differences from the existing InstaBox host.

## Reporting

- [x] Distinguish visible walls and test responses from success in reporting tests.
- [x] Require the agent and MCP wait to recheck the current page after user input.
- [x] Test that the LLM receives a fresh observation after a pause.
- [ ] Validate end-to-end behavior with a configured decision provider. The
      local loopback test covers the LLM path, not a live provider.

Keep live results in `STATUS.md`. Record observations separately from diagnoses.
