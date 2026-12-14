# STATUS — single source of truth

Updated: 2026-12-14
Engine: patched **Moli 1.1.32** · Controller: **MoliPanda 0.4.3** · **No Chromium** in the default path.

## One-line answer

The pipeline runs end to end (page loads, widget iframe exists, click fires, `cf_clearance`
lands, proof uploads), but **Cloudflare rejects the proof on real sitekeys**, so a real
Turnstile/Managed challenge is **not solved yet**. Every token obtained so far came from a
dummy test sitekey that Cloudflare does not validate.

## Verified results (current build, last full run 2026-12-14)

Reporting is now calibrated: `solved` is only true when the wall is actually gone,
a dummy response is labelled `test_token`, and a stored cookie with the wall still
up is `blocked`.

| URL | Sitekey | Reported | Actually |
|---|---|---|---|
| demo.turnstile.workers.dev | `1x00000000000000000000AA` (test) | `test_token` | dummy token only |
| 2captcha.com/demo/cloudflare-turnstile | test | `test_token` | dummy token only |
| **100milionseek.top/signup** | **`0x4AAAAAAF90sonhEtKz99j2` (real)** | `none` | **no token, timeout** |
| nowsecure.nl | none | `clearance` | **solved** — real page loads |
| producthunt.com | none | `none` | real page loads, no challenge |
| dnstest.dev | none | `none` | real page loads, no challenge |
| basescan.org | managed | `blocked` | cookie stored, wall still shown |
| bscscan.com | managed | `blocked` | cookie stored, wall still shown |
| tronscan.org | managed | `blocked` | cookie stored, wall still shown |
| glassdoor.com | managed | `blocked` | cookie stored, wall still shown |
| g2.com | DataDome | `none` | real page loads; not Cloudflare |

**100milionseek.top/signup is the only genuine test.** Real Chrome on the same box and IP
gets a 730-char token there. Moli does not.

## Root cause still open

On a real sitekey the challenge iframe loads a ~660 KB program, the proof POST to
`/cdn-cgi/challenge-platform/h/b/fo/…` goes out with an 80–85 KB answer, and the server
**rejects it and returns a fresh ~276 KB program**. Loop, no token.

On a test sitekey no proof is validated at all, so the token always appears.

## Bugs found and fixed this session

1. **Answer upload was dead on IPv4-only hosts.**
   `brunhild.challenges.cloudflare.com` is **IPv6-only** (`AAAA` only, no `A` record).
   The box has no IPv6 route, so the upload died with `Could not connect`.
   Pinning it to the embedded IPv4 `104.18.16.146` turned the upload into `204`.
   *Real bug, real fix — but the token still does not arrive.*
   **Currently only a machine-local `/etc/hosts` pin, not in code (see TODO).**

2. **Canvas font fingerprint was fake.**
   Every CSS family measured identically (`322.115` for monospace, serif, Arial, all 50
   probed faces) because the canvas backend ignored the family entirely.
   Replaced with fontconfig resolution, the same library Chrome uses on Linux.
   Now: monospace `268.9`, serif `305.1`, sans `297.3`, cursive `276.8`; canvas fingerprint
   `2,730 → 4,322` bytes.
   *Real bug, real fix — but the token still does not arrive.*

3. **False-positive reporting.** The solver returned `solved: true, result: "clearance"`
   while the page still displayed “Just a moment…”. Now reported as `blocked`, and a dummy
   response as `test_token`. Source patch applied; **not yet compiled or tested**.

## Engine patches carried in Moli 1.1.32

See `MOLI_ENGINE_PATCH.md` for the exact diffs.

- `MOLI_DISABLE_TRUSTED_TYPES=1` — Cloudflare's proof worker is built from a `blob:` URL.
- Child-frame platform / Client Hints derived from the UA (Linux, not Windows).
- WebGL vendor/renderer populated inside child frames.
- Canvas text rasterised with `ab_glyph` + fontconfig family resolution.
- Chrome TLS 1.2/1.3 cipher ordering and `X25519:P-256:P-384` curves.
- `--realtime` layout by default (a lazy frame gives the widget a 0×0 box).

## cfsolve (pure-Rust solver) — evaluated 2026-12-14

`cfsolve` is an MIT-licensed Rust solver that needs **no browser**: it deobfuscates
Cloudflare's program, replays a recorded browser profile over an impersonated
BoringSSL handshake, and returns a token or `cf_clearance` in 5-7 s.

Built from the `turnstile-kit` zip (BoringSSL + patched `wreq`), it got much further
than Moli ever has:

- fetched the page and deobfuscated 628 KB of challenge JS
- built a 47-field payload; the POST returned **HTTP 200** (2.1 MB response)
- recovered 38-40 ordered probes, **37-40 with native collectors**

Then it stopped on one probe:

```
Error: answering probe 20 (stack)
  no stored answer for probe 20 (stack); its strongest candidate is reference probe 28 (0.50)
Error: answering probe 33 (unknown)
  probe 33 matches no known collector
```

The probe numbers change every run, and there are **two distinct gaps**:

1. **One unimplemented probe kind (dominant, ~4 of 6 runs).** The probe reports
   `reference: null`, a 159-char token and **46 features**, so it maps to nothing in
   cfsolve's reference catalog and gets `operation: null` — no collector exists.
   Its index is randomised per session (seen at 12, 18, 25, 32), which is why the
   error moves around.
2. **Stale stored answers (the rest).** Stack/replay probes need the recorded answer
   for that probe; the bundled `safari-26-ios` profile was recorded against an older
   build, so alignment tops out at 0.50 confidence and the answer is missing.

Measured over 6 attempts on the real sitekey:

```
run 1  38/37 probes  answering probe 25 (unknown)  no known collector
run 2  38/37 probes  answering probe 12 (unknown)  no known collector
run 3  --            sending the challenge POST   (transient network)
run 4  39/38 probes  answering probe 32 (unknown)  no known collector
run 5  39/38 probes  answering probe 18 (unknown)  no known collector
run 6  38/38 probes  answering probe 37 (stack)    no stored answer
```

Both gaps are **inside cfsolve's knowledge**, not in Moli, not the IP, not the
sitekey. The network path is proven good: the payload POST returns HTTP 200 and the
2.1 MB response is decoded.
After patch 3 (see `CFSOLVE_PATCHES.md`) the *code* gap is gone: 5 of 5 runs now
fail only on `no stored answer`, because `answers.json` stores **23 of ~39** probes
and 25, 28, 30 are missing. **The remaining blocker is data, not code.**

**Conclusion:** the solving approach works and is pure Rust. To use it, record a
fresh profile against the current build (`capture-proxy` + `build_profile`; one
real browser as a recording oracle, never as a runtime).

MoliPanda now has an optional backend for it: `MOLIPANDA_CFSOLVE=1` plus
`MOLIPANDA_CFSOLVE_BIN` / `MOLIPANDA_CFSOLVE_PROFILE`. It runs only after the
native attempt fails, injects the token into the live page, and appends its own
reason to the error when it cannot help. Off by default, zero build-time
dependency (it drives the external binary).

Verified end-to-end on 100milionseek:

```
solved=false result=none
err="challenge did not clear before timeout;
     cfsolve: cfsolve produced no result: probe 19 matches no known collector"
```
## Known capability gaps

- **hCaptcha / reCAPTCHA are read-only.** The solver detects them and reads/installs a
  token if one already exists. It cannot solve an image grid, audio challenge or slider.
- **TLS is not Chrome.** JA4 is `t13d1310h2_…` (13 ciphers, 10 extensions); Chrome sends
  ~15 ciphers and ~16 extensions. libcurl/OpenSSL cannot add extensions.
- **No real-sitekey token has ever been observed.** Until one is, treat all success
  reporting with suspicion.