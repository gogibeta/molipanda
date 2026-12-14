# Verification in agent mode

## What the providers support

| Source | Consequence for an agent |
|---|---|
| [Cloudflare browser support](https://developers.cloudflare.com/cloudflare-challenges/reference/supported-browsers/) | Automated browsers are unsupported for production challenges. A custom engine is not guaranteed to render or complete them, even with a human present. |
| [Turnstile testing](https://developers.cloudflare.com/turnstile/troubleshooting/testing/) and [server validation](https://developers.cloudflare.com/turnstile/get-started/server-side-validation/) | Test keys provide predictable integration tests. Production secrets reject dummy tokens. A site's server must validate responses. |
| [hCaptcha developer guide](https://docs.hcaptcha.com/) | Verify on the server. On an owned test system exercise both test-key success and invalid-response rejection. |
| [Google reCAPTCHA verification](https://developers.google.com/recaptcha/docs/verify) | Verification is server-side; a response is single-use and valid for two minutes. |

A browser controller can observe a page transition. Only the application can
confirm that the requested operation succeeded. See [STATUS.md](STATUS.md) for
the observations and [MOLI_ENGINE_PATCH.md](MOLI_ENGINE_PATCH.md) for engine history.

## Agent and MCP contract

1. Launch `molipanda --headed agent` with a configured model, or run
   `molipanda --headed mcp` with an MCP client. Open the printed live-view URL.
2. `agent`, `serve` and `mcp` navigation leave verification to the user. The
   built-in decision and LLM loops check before each step. An external MCP client
   should call `detect_challenge` and check `requires_human`. `detected` alone
   can indicate provider code on an ordinary page.
3. For an active prompt, call `wait_for_challenge_clear` with `{"timeout_secs":120}`.
   Allow that much time in the client. Keep the original tab active. Complete
   verification there; if a widget persists, handle the form yourself before
   handing control back. **Recheck page** requests an observation, never approval.
4. A paused task requires two ready, unobstructed samples of the same URL at
   least 350 ms apart, in the same tab and HTTP(S) origin. Missing, loading or
   blank observations reset that check. The agent refreshes its view before
   deciding again. Polling during a handoff does not call the model.
5. Check the intended result (for example, a confirmation page or the saved
   record) before claiming success. Avoid repeating a submission made by the user.

| `status` | What to do |
|---|---|
| `no_challenge` | No active prompt was observed on a ready page. Inspect the task state. |
| `page_ready` | A previous prompt is no longer visible. Read the fresh page and check the outcome. |
| `not_ready` | No usable page yet. Inspect navigation; do not assume success. |
| `timeout`, `tab_changed`, `origin_changed` | Stop and return control to the user. A legitimate cross-origin redirect also requires review. |
| Tool error | No reliable observation. Do not treat it as clearance. |

The default agent wait is 180 seconds (`MOLIPANDA_HITL_TIMEOUT_SECS`); MCP
defaults to 120. A timed-out wait does not keep a suspended task alive. If Moli
cannot render the verification, the user can finish the task separately in a
supported browser. There is no automatic transfer between browsers.

## Repeatable checks

Run `cargo test --locked --bins handoff_tests` and `cargo test --locked --bins reporting_tests`.
For an end-to-end Moli smoke test use an owned page with a visible test widget,
a hidden-widget control, and a distinct confirmation page. Check timeout and
server rejection as well as acceptance. Keep the server result separate from
the browser's `page_ready` observation.
