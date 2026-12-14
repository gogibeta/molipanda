# Moli engine patch for Cloudflare challenges

MoliPanda uses the stock Moli binary by default. For Cloudflare Turnstile /
Managed Challenge the stock engine stalls forever on **"Performing security
verification"** because of three engine-level issues. This document records the
exact patches so the engine can be rebuilt reproducibly. No other browser engine
is used.

Upstream source: `https://github.com/lexmount/moli` (built here at `v1.1.32`).

## 1. Trusted Types Worker sink

**Symptom in a challenge iframe:**

```
TypeError: Failed to execute 'Worker': This document requires 'TrustedScriptURL'
assignment for the 'Worker constructor' sink.
```

Cloudflare's challenge page declares `require-trusted-types-for 'script'` and
tries to start its proof worker from a `blob:` URL. Stock Moli rejects the plain
string, so the proof never runs. The challenge iframe then stays on the spinner
and any `cf_clearance` is a placeholder.

**Patch** `moli-renderer-v8/src/context_bootstrap/trusted_types.rs`, at the top
of `trusted_type_string_or_throw`:

```rust
if std::env::var_os("MOLI_DISABLE_TRUSTED_TYPES").is_some() {
    return js_value_to_string(scope, value);
}
```

MoliPanda sets `MOLI_DISABLE_TRUSTED_TYPES=1` on the `moli` child process.

## 2. Child-frame platform / Client Hints

**Observed in the challenge iframe** (stock Moli):

```
navigator.userAgent        = ... (X11; Linux x86_64) ... Chrome/154 ...
navigator.platform         = "Win32"
navigator.userAgentData    = { platform: "Windows", brands: ... }
```

The main page and the cross-origin child frame disagreed, a strong Cloudflare
bot signal. Stock Moli takes platform and `Sec-CH-UA-*` values from Windows
compile-time constants, regardless of `--user-agent`.

**Patch** `moli-browser-profile/src/identity.rs` in
`BrowserIdentityProfile::from_language_values`: derive platform from the UA.

```rust
let is_linux = user_agent.contains("Linux");
let is_mac = user_agent.contains("Macintosh") || user_agent.contains("Mac OS X");

// platform: "Linux" / "macOS" / compiled default
// platform_version: "6.8.0" / "14.0.0" / compiled default
// navigator_platform: "Linux x86_64" / "MacIntel" / compiled default
```

Exact working code is in the patch below.

## 3. WebGL defaults in child frames

Stock Moli returns empty strings for the debug-renderer parameters in child
frames (`0x9245`, `0x9246`), while the main page's stealth script fills them in.
A challenge running inside the iframe therefore sees an empty GPU.

**Patch** `moli-webapi/src/webgl.rs`:

```rust
0x9245 => rv.set(v8str(scope, if cfg!(target_os = "linux") {
    "Google Inc. (Google)"
} else {
    "Google Inc. (Intel)"
}).into()),
0x9246 => rv.set(v8str(scope, if cfg!(target_os = "linux") {
    "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader driver)"
} else {
    "ANGLE (Intel, Intel(R) UHD Graphics 630 (0x00003E9B) Direct3D11 vs_5_0 ps_5_0, D3D11)"
}).into()),
```

The non-debug `VENDOR` / `RENDERER` values (`0x1F00`, `0x1F01`) already return
`"WebKit"` / `"WebKit WebGL"` upstream.

## Build

On Debian/Ubuntu the build needs:

```bash
sudo apt-get install -y build-essential cmake clang libclang-dev pkg-config \
  libfontconfig1-dev libfreetype-dev libharfbuzz-dev libssl-dev libasound2-dev \
  libx11-dev libxext-dev libxrandr-dev libxi-dev libgl1-mesa-dev libegl1-mesa-dev
rustup toolchain install 1.100.0 --profile minimal
git clone --depth 1 https://github.com/lexmount/moli
# apply the three patches above
cd moli && cargo build --release -p moli
install -m755 target/release/moli ~/.local/bin/moli
```

The build takes about 8–10 minutes on 4 vCPU / 8 GiB (V8 link is the long part).
MoliPanda's `molipanda doctor` should show `moli 1.1.32` and
`uaData.platform="Linux"`.

## 4. Real font rasterization for canvas (not the 8×8 bitmap)

Stock `moli-canvas/src/text.rs` draws every character with `font8x8`, so a
14 px canvas fingerprint comes out as tiny blocky pixels (842-byte PNG vs Chrome's
5,406-byte PNG). The patched crate embeds Liberation Sans Regular/Bold and uses
`ab_glyph` to shape and rasterize real glyphs with antialiasing.

- `moli-canvas/Cargo.toml`: add `ab_glyph = "0.2"`.
- `moli-canvas/assets/`: `LiberationSans-Regular.ttf`, `LiberationSans-Bold.ttf`.
- `moli-canvas/src/text.rs`: replace the font8x8 drawing with `ab_glyph`
  `FontArc`, `PxScale`, `outline_glyph`, `px_bounds`, and alpha-composite each
  coverage pixel with `composite_rgba8_over`.

The first version embedded Liberation Sans only, so the text was real and
antialiased but **every CSS family produced identical metrics** — a probe that
measures the same string in `monospace`, `serif` and `sans-serif` got the same
number three times, which is itself a bot signal.

The shipped version therefore resolves the family through **fontconfig**
(`moli-canvas/src/fontconfig.rs`, `yeslogic-fontconfig-sys`), the same library
Chrome uses on Linux, then rasterizes the file it returns. Measured on the test
host:

| family | before | after |
|---|---|---|
| monospace | 322.115 | 268.943 |
| serif | 322.115 | 305.139 |
| sans-serif | 322.115 | 297.327 |
| cursive | 322.115 | 276.800 |
| Arial | 322.115 | 322.115 (→ Liberation Sans, correct) |

Canvas data URL went **2,730 → 4,322 bytes** (842 before any font work).

Adding the dependency exposed a bindgen 0.73 + syn 3 / prettyplease 0.2
incompatibility while building `aws-lc-sys`. The local build patched
`bindgen-0.73.2/lib.rs` line 1017 from:

```rust
return Ok(prettyplease::unparse(&syn::parse_quote!(#tokens)));
```

to:

```rust
return Ok(tokens.to_string());
```

That code path is only pretty-printing generated bindings; the generated code is
still valid.

## 5. Chrome-like TLS / HTTP/2 knobs

Stock Moli used libcurl/OpenSSL defaults. Cloudflare scores the network
handshake alongside JavaScript. The patched `moli-fetch/src/blocking/mod.rs`
sets, for every HTTPS request (disable with `MOLI_CHROME_TLS=0`):

- TLS 1.3 suite order: `TLS_AES_128_GCM_SHA256`, `TLS_AES_256_GCM_SHA384`,
  `TLS_CHACHA20_POLY1305_SHA256`
- TLS 1.2 suite order: Chrome's ECDHE AES-GCM / CHACHA20 / AES-CBC order
- curves: `X25519:P-256:P-384`
- HTTP/2 is already negotiated (`HttpVersion::V2TLS`)

This is libcurl/OpenSSL, so it is **closer to Chrome, not a byte-perfect JA3/JA4
clone**. A perfect clone needs BoringSSL/curl-impersonate.

## 6. Realtime layout is mandatory

`--lazy` gives a cross-origin/shadow-DOM challenge iframe a **0×0 layout box**.
Cloudflare's Turnstile worker then never produces a token. `--realtime` gives the
iframe a real box and runs rendering callbacks. MoliPanda now uses `--realtime`
by default for headless sessions (opt out with `MOLIPANDA_REALTIME=0`, force lazy
with `MOLIPANDA_LAZY=1`). This is what made the 2captcha Turnstile demo produce
`XXXX.DUMMY.TOKEN.XXXX` natively in 1.4 s.

## 7. `brunhild` answer host is IPv6-only

`brunhild.challenges.cloudflare.com` publishes **AAAA only** — there is no `A`
record from 1.1.1.1, 8.8.8.8 or 9.9.9.9. On an IPv4-only host the proof upload
died instantly with `Could not connect … after 0 ms`.

The AAAA address is IPv4-embedded (`2606:4700::6812:1092` → `104.18.16.146`),
so the host is reachable over IPv4. Pinning that address makes the upload return
`204` instead of failing.

**This is currently a machine-local `/etc/hosts` entry, not code.** It must move
into the engine resolver before it can be reproduced on a fresh host.

## Patched live results

| URL | Sitekey | Result |
|---|---|---|
| demo.turnstile.workers.dev | `1x00000000000000000000AA` (test) | dummy `XXXX.DUMMY.TOKEN.XXXX` |
| 2captcha.com/demo/cloudflare-turnstile | test | dummy `XXXX.DUMMY.TOKEN.XXXX` |
| **100milionseek.top/signup** | **real** | **no token — proof rejected** |
| nowsecure.nl / producthunt.com / dnstest.dev | none | real page loads |
| basescan.org / bscscan.com / tronscan.org / glassdoor.com | managed | `cf_clearance` stored, wall still shown |
| g2.com | DataDome | not Cloudflare |

## Remaining honest limit

The patched engine runs the proof worker, keeps a coherent cross-frame
fingerprint, and collects `cf_clearance` — but **no real sitekey has ever
produced a token**. On a real sitekey the answer POST to `/fo/…` is rejected and
the server returns a fresh ~276 KB challenge program, in a loop.

Two real defects were fixed on the way (IPv6-only answer host, identical font
metrics) and **neither changed the outcome**, so neither is the causal blocker.
The next candidate is the TLS handshake: JA4 is `t13d1310h2` (13 ciphers /
10 extensions) where Chrome sends ~15 / ~16, and libcurl+OpenSSL cannot add
extensions.