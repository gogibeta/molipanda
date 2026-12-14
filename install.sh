#!/usr/bin/env bash
# MoliPanda installer.
#
#   curl -fsSL https://raw.githubusercontent.com/gogibeta/molipanda/main/install.sh | bash
#
# Options (env or flags):
#   --from-source     build molipanda from the current checkout/clone
#   --no-cfsolve      skip the pure-Rust challenge solver build
#   --no-moli         skip the Moli engine installer
#   MOLIPANDA_INSTALL_DIR   target bin directory (default ~/.local/bin)
set -euo pipefail

REPO="${MOLIPANDA_REPO:-gogibeta/molipanda}"
VERSION="${MOLIPANDA_VERSION:-latest}"
INSTALL_DIR="${MOLIPANDA_INSTALL_DIR:-$HOME/.local/bin}"
FROM_SOURCE=0; WITH_CFSOLVE=1; WITH_MOLI=1; FORCE_MOLI=0
for arg in "$@"; do
  case "$arg" in
    --from-source) FROM_SOURCE=1 ;;
    --no-cfsolve)  WITH_CFSOLVE=0 ;;
    --no-moli)     WITH_MOLI=0 ;;
    --force-moli)  FORCE_MOLI=1 ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"
case "$OS" in linux) PLATFORM=linux ;; darwin) PLATFORM=macos ;; *) echo "unsupported OS: $OS" >&2; exit 1 ;; esac
case "$ARCH" in x86_64|amd64) TARGET_ARCH=x86_64 ;; aarch64|arm64) TARGET_ARCH=aarch64 ;; *) echo "unsupported arch: $ARCH" >&2; exit 1 ;; esac

mkdir -p "$INSTALL_DIR"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT

install_from_source() {
  local src="${MOLIPANDA_SRC:-$(pwd)}"
  if [ ! -f "$src/Cargo.toml" ]; then
    echo "==> Cloning $REPO..."
    git clone --depth 1 "https://github.com/$REPO.git" "$TMP/molipanda"
    src="$TMP/molipanda"
  fi
  command -v cargo >/dev/null || { echo "cargo is required to build from source" >&2; exit 1; }
  echo "==> Building molipanda from source..."
  ( cd "$src" && cargo build --release --locked )
  install -m 755 "$src/target/release/molipanda" "$INSTALL_DIR/molipanda"
}

echo "==> Installing molipanda ($PLATFORM-$TARGET_ARCH, $VERSION)"
if [ "$FROM_SOURCE" = 1 ]; then
  install_from_source
else
  ASSET="molipanda-${PLATFORM}-${TARGET_ARCH}.tar.gz"
  URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
  [ "$VERSION" != latest ] && URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET}"
  if curl -fsSL "$URL" -o "$TMP/$ASSET" && tar -xzf "$TMP/$ASSET" -C "$TMP"; then
    install -m 755 "$TMP/molipanda" "$INSTALL_DIR/molipanda"
  else
    echo "==> No release asset for this platform; building from source instead"
    install_from_source
  fi
fi
echo "==> Installed $INSTALL_DIR/molipanda"

if [ "$WITH_MOLI" = 1 ] && { [ "$FORCE_MOLI" = 1 ] || { ! command -v moli >/dev/null 2>&1 && [ ! -x "$INSTALL_DIR/moli" ]; }; }; then
  echo "==> Installing the Moli engine..."
  MOLI_ASSET=""
  case "$PLATFORM/$TARGET_ARCH" in
    linux/x86_64)   MOLI_ASSET=moli-x86_64-unknown-linux-gnu.tar.gz ;;
    linux/aarch64)  MOLI_ASSET=moli-aarch64-unknown-linux-gnu.tar.gz ;;
    macos/x86_64)   MOLI_ASSET=moli-x86_64-apple-darwin.tar.gz ;;
    macos/aarch64)  MOLI_ASSET=moli-aarch64-apple-darwin.tar.gz ;;
  esac
  if [ -n "$MOLI_ASSET" ] && curl -fsSL --retry 2 "https://github.com/lexmount/moli/releases/latest/download/$MOLI_ASSET" -o "$TMP/moli.tar.gz" \
     && tar -xzf "$TMP/moli.tar.gz" -C "$TMP"; then
    MOLI_BIN="$(find "$TMP" -type f -name moli -perm -u+x | head -n1)"
    [ -n "$MOLI_BIN" ] && install -m 755 "$MOLI_BIN" "$INSTALL_DIR/moli"
  fi
  command -v moli >/dev/null 2>&1 || [ -x "$INSTALL_DIR/moli" ] || \
    echo "note: install Moli manually from https://github.com/lexmount/moli/releases"
fi

if [ "$WITH_CFSOLVE" = 1 ]; then
  echo "==> Setting up the pure-Rust challenge solver"
  PATH="$INSTALL_DIR:$PATH" "$INSTALL_DIR/molipanda" setup --install-cfsolve || \
    echo "note: solver setup incomplete; rerun: molipanda setup --install-cfsolve"
fi

echo
echo "Done. Ensure $INSTALL_DIR is on PATH:"
echo "  export PATH=\"$INSTALL_DIR:\$PATH\""
echo "Verify everything: molipanda setup --verify"