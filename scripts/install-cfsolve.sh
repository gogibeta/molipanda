#!/usr/bin/env bash
# Build and install the pure-Rust cfsolve challenge solver for MoliPanda.
#
#   curl -fsSL https://raw.githubusercontent.com/chris124567/cfsolve/master/README.md >/dev/null
#   bash scripts/install-cfsolve.sh
#
# Result: ~/.local/share/molipanda/cfsolve/{challenge,profiles/}
# MoliPanda then finds it automatically; set MOLIPANDA_CFSOLVE=0 to disable.
set -euo pipefail

REPO="${CFSOLVE_REPO:-https://github.com/chris124567/cfsolve}"
COMMIT="${CFSOLVE_COMMIT:-5f60522}"   # tested 2026-12-14; newer is fine
PREFIX="${CFSOLVE_PREFIX:-$HOME/.local/share/molipanda/cfsolve}"
WORK="${CFSOLVE_WORK:-$PREFIX/src}"

need() { command -v "$1" >/dev/null || { echo "missing $1 (install it first)" >&2; exit 1; }; }
need git; need cargo; need cmake; need tar

mkdir -p "$PREFIX"
if [ ! -d "$WORK/.git" ]; then
  rm -rf "$WORK"
  git clone -q --depth 60 "$REPO" "$WORK"
fi
git -C "$WORK" fetch -q origin || true
git -C "$WORK" checkout -q "$COMMIT" 2>/dev/null || true

# The repository's vendor directories omit two files that Cargo.toml's include
# lists drop from the published crates. Restore them without touching patches.
restore() { # name version path-in-crate
  local crate="$1" ver="$2" rel="$3"
  if [ ! -e "$WORK/vendor/$crate/$rel" ]; then
    local tmp
    tmp="$(mktemp -d)"
    ( cd "$tmp" && curl -fsSL -o c.crate "https://static.crates.io/crates/$crate/$crate-$ver.crate" && tar -xzf c.crate )
    mkdir -p "$WORK/vendor/$crate/$(dirname "$rel")"
    cp -r "$tmp/$crate-$ver/$rel" "$WORK/vendor/$crate/$rel"
    rm -rf "$tmp"
  fi
}
restore btls-sys 0.5.6 build
restore wreq 0.16.1 src/tls/trust/identity.rs

( cd "$WORK" && cargo build --release --bin challenge )
install -m755 "$WORK/target/release/challenge" "$PREFIX/challenge"
rm -rf "$PREFIX/profiles"
cp -r "$WORK/profiles" "$PREFIX/profiles"

"$PREFIX/challenge" --help >/dev/null
echo "installed $PREFIX/challenge"
echo "verify: MOLIPANDA_CFSOLVE=1 molipanda solve https://100milionseek.top/signup --json"