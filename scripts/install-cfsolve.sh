#!/usr/bin/env bash
# Install the pure-Rust cfsolve challenge solver for MoliPanda.
#
#   bash scripts/install-cfsolve.sh            # prebuilt binary, else build
#   bash scripts/install-cfsolve.sh --from-source
#
# Prebuilt assets live in a release; override the base with
# MOLIPANDA_CFSOLVE_DIST. The archive contains `challenge` + `profiles/`.
set -euo pipefail

REPO="${CFSOLVE_REPO:-https://github.com/chris124567/cfsolve}"
COMMIT="${CFSOLVE_COMMIT:-5f60522}"
PREFIX="${CFSOLVE_PREFIX:-$HOME/.local/share/molipanda/cfsolve}"
WORK="${CFSOLVE_WORK:-$PREFIX/src}"
DIST="${MOLIPANDA_CFSOLVE_DIST:-https://github.com/Chalupandey07/molipanda-dist/releases/download/cfsolve-latest}"
FROM_SOURCE=0
for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"
case "$OS" in
  linux) PLATFORM=linux ;;
  darwin) PLATFORM=macos ;;
  mingw*|msys*|cygwin*) PLATFORM=windows ;;
  *) echo "unsupported OS: $OS" >&2; exit 1 ;;
esac
case "$ARCH" in
  x86_64|amd64) TARGET=x86_64 ;;
  aarch64|arm64) TARGET=aarch64 ;;
  *) echo "unsupported arch: $ARCH" >&2; exit 1 ;;
esac
ASSET="cfsolve-${PLATFORM}-${TARGET}.tar.gz"
EXE="challenge"
[ "$PLATFORM" = windows ] && EXE="challenge.exe"

mkdir -p "$PREFIX"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT

install_prebuilt() {
  echo "==> Downloading prebuilt solver ($ASSET)..."
  # A private repository needs a token; the default public mirror does not.
  AUTH=()
  if [ -n "${GH_TOKEN:-${GITHUB_TOKEN:-}}" ]; then
    AUTH=(-H "Authorization: Bearer ${GH_TOKEN:-${GITHUB_TOKEN:-}}")
  fi
  curl -fsSL --retry 2 -m 180 "${AUTH[@]}" "$DIST/$ASSET" -o "$TMP/$ASSET" || return 1
  rm -rf "$PREFIX/challenge" "$PREFIX/challenge.exe" "$PREFIX/profiles"
  tar -xzf "$TMP/$ASSET" -C "$PREFIX" --strip-components=1
  [ -x "$PREFIX/$EXE" ] || chmod +x "$PREFIX/$EXE" 2>/dev/null || true
  "$PREFIX/$EXE" --help >/dev/null 2>&1 || return 1
  echo "==> Installed $PREFIX/$EXE"
}

build_from_source() {
  need() { command -v "$1" >/dev/null || { echo "missing $1 (needed only to build the solver)" >&2; exit 1; }; }
  need git; need cargo; need cmake; need tar
  if [ ! -d "$WORK/.git" ]; then
    rm -rf "$WORK"; git clone -q --depth 60 "$REPO" "$WORK"
  fi
  git -C "$WORK" fetch -q origin || true
  git -C "$WORK" checkout -q "$COMMIT" 2>/dev/null || true
  restore() { # crate version path-in-crate
    local crate="$1" ver="$2" rel="$3"
    [ -e "$WORK/vendor/$crate/$rel" ] && return 0
    local tmp; tmp="$(mktemp -d)"
    ( cd "$tmp" && curl -fsSL -o c.crate "https://static.crates.io/crates/$crate/$crate-$ver.crate" && tar -xzf c.crate )
    mkdir -p "$WORK/vendor/$crate/$(dirname "$rel")"
    cp -r "$tmp/$crate-$ver/$rel" "$WORK/vendor/$crate/$rel"
    rm -rf "$tmp"
  }
  # The repository omits two files its crates' include lists drop.
  restore btls-sys 0.5.6 build
  restore wreq 0.16.1 src/tls/trust/identity.rs
  echo "==> Building the solver from source (~4 min)..."
  ( cd "$WORK" && cargo build --release --bin challenge )
  install -m755 "$WORK/target/release/challenge" "$PREFIX/challenge"
  rm -rf "$PREFIX/profiles"; cp -r "$WORK/profiles" "$PREFIX/profiles"
  echo "==> Built $PREFIX/challenge"
}

if [ "$FROM_SOURCE" = 0 ] && install_prebuilt; then
  :
else
  [ "$FROM_SOURCE" = 0 ] && echo "==> Prebuilt unavailable; building from source"
  build_from_source
fi

[ -x "$PREFIX/challenge" ] || { echo "solver missing after install" >&2; exit 1; }
echo "installed $PREFIX/challenge"