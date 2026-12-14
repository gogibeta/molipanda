#!/usr/bin/env bash
set -euo pipefail

REPO="${MOLIPANDA_REPO:-gogibeta/molipanda}"
VERSION="${MOLIPANDA_VERSION:-latest}"
INSTALL_DIR="${MOLIPANDA_INSTALL_DIR:-$HOME/.local/bin}"

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"

case "$OS" in
  linux)  PLATFORM="linux" ;;
  darwin) PLATFORM="macos" ;;
  *) echo "Unsupported OS: $OS"; exit 1 ;;
esac

case "$ARCH" in
  x86_64|amd64)   TARGET_ARCH="x86_64" ;;
  aarch64|arm64)  TARGET_ARCH="aarch64" ;;
  *) echo "Unsupported arch: $ARCH"; exit 1 ;;
esac

ASSET="molipanda-${PLATFORM}-${TARGET_ARCH}.tar.gz"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

mkdir -p "$INSTALL_DIR"

echo "==> Installing molipanda (${ASSET}) from ${REPO} (${VERSION})..."

if command -v gh >/dev/null 2>&1 && gh auth status >/dev/null 2>&1; then
  if [ "$VERSION" = "latest" ]; then
    gh release download --repo "$REPO" --pattern "$ASSET" --dir "$TMP_DIR"
  else
    gh release download "$VERSION" --repo "$REPO" --pattern "$ASSET" --dir "$TMP_DIR"
  fi
elif [ -n "${GH_TOKEN:-${GITHUB_TOKEN:-}}" ]; then
  TOKEN="${GH_TOKEN:-$GITHUB_TOKEN}"
  API_URL="https://api.github.com/repos/${REPO}/releases/${VERSION}"
  [ "$VERSION" != "latest" ] && API_URL="https://api.github.com/repos/${REPO}/releases/tags/${VERSION}"
  ASSET_URL="$(curl -fsSL -H "Authorization: Bearer ${TOKEN}" -H "Accept: application/vnd.github+json" "$API_URL" \
    | grep -B3 "\"name\": \"${ASSET}\"" | grep '"url":' | head -n1 | sed -E 's/.*"url": "([^"]+)".*/\1/')"
  if [ -z "$ASSET_URL" ]; then
    echo "Error: Could not find asset ${ASSET} in release ${VERSION} of ${REPO}"
    exit 1
  fi
  curl -fsSL -H "Authorization: Bearer ${TOKEN}" -H "Accept: application/octet-stream" -L "$ASSET_URL" -o "${TMP_DIR}/${ASSET}"
else
  URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
  [ "$VERSION" != "latest" ] && URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET}"
  curl -fsSL "$URL" -o "${TMP_DIR}/${ASSET}" || {
    echo "Download failed. If ${REPO} is private, authenticate with 'gh auth login' or set GH_TOKEN."
    exit 1
  }
fi

tar -xzf "${TMP_DIR}/${ASSET}" -C "$TMP_DIR"
install -m 755 "${TMP_DIR}/molipanda" "${INSTALL_DIR}/molipanda"
echo "==> Installed molipanda to ${INSTALL_DIR}/molipanda"

# Install Moli engine automatically if not already present
if ! command -v moli >/dev/null 2>&1 && [ ! -x "${INSTALL_DIR}/moli" ]; then
  echo "==> Installing Moli browser engine..."
  curl -fsSL https://moli.sh/install.sh | bash || echo "Note: Install Moli manually from https://github.com/lexmount/moli"
fi

# Optional headed-Chromium sidecar: used only for the rare Cloudflare challenge
# that Moli's native engine cannot finish. The solver works without it (native
# CDP path), so a failed install is never fatal.
if [ "${OS}" = "linux" ]; then
  if ! command -v chromium >/dev/null 2>&1 && ! command -v chromium-browser >/dev/null 2>&1 && ! command -v google-chrome >/dev/null 2>&1; then
    if command -v apt-get >/dev/null 2>&1; then
      SUDO=""
      if [ "$(id -u)" != "0" ] && command -v sudo >/dev/null 2>&1; then SUDO="sudo"; fi
      echo "==> Installing optional challenge-solver sidecar (chromium + xvfb)..."
      ${SUDO} apt-get update -qq >/dev/null 2>&1 || true
      ${SUDO} apt-get install -y chromium xvfb >/dev/null 2>&1 || echo "Note: install chromium + xvfb for the optional sidecar"
    fi
  fi
fi

echo ""
echo "Done! Make sure ${INSTALL_DIR} is in your PATH:"
echo "  export PATH=\"${INSTALL_DIR}:\$PATH\""
echo "Run 'molipanda doctor' to verify stealth & CDP."
