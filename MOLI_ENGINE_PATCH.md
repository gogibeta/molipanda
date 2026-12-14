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

## Remaining honest limit

The patched engine now runs the Cloudflare proof worker and has a coherent
cross-frame fingerprint, and the native solver reliably collects `cf_clearance`
on the sites in the test list. A dedicated challenge demo can still re-challenge
every navigation, and Cloudflare may keep an interstitial on very strict sites
because the engine's canvas text uses Moli's built-in bitmap font rather than a
full font rasterizer. The optional headed-Chromium sidecar remains available
(`MOLIPANDA_SIDECAR=1`) for that last case, but is **not** part of the default
runtime.