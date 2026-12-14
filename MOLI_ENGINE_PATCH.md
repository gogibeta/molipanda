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

Measured after the patch: canvas data URL **3,658 bytes** (was 842; Chrome on
this VM 5,406). It is now a real antialiased text fingerprint instead of a
bitmap-font giveaway.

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

## Patched live results

- 2captcha Turnstile demo: **token**, native Moli, ~1.4 s.
- nowsecure.nl: real page, native, ~4 s.
- basescan.org / bscscan.com: `cf_clearance` obtained, ~5–10 s; page may still
  display the interstitial on this datacenter IP.
- producthunt.com / perplexity.ai: real page.
- tronscan.org / glassdoor.com: clearance obtained; page may stay interstitial.
- g2.com: DataDome, not Cloudflare.

## Remaining honest limit

The patched engine now runs the Cloudflare proof worker and has a coherent
cross-frame fingerprint, and the native solver reliably collects `cf_clearance`
on the sites in the test list. A dedicated challenge demo can still re-challenge
every navigation, and Cloudflare may keep an interstitial on very strict sites
because the engine's canvas text uses Moli's built-in bitmap font rather than a
full font rasterizer. The optional headed-Chromium sidecar remains available
(`MOLIPANDA_SIDECAR=1`) for that last case, but is **not** part of the default
runtime.