#!/usr/bin/env sh
set -eu

REPO="${OCHRE_REPO:-ochre-sh/ochre}"
INSTALL_DIR="${OCHRE_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${OCHRE_VERSION:-latest}"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Linux)  OS_TAG="unknown-linux-gnu" ;;
  Darwin) OS_TAG="apple-darwin" ;;
  *)
    echo "error: unsupported OS: $OS" >&2
    echo "hint: install via Cargo instead: cargo install --git https://github.com/$REPO ochre-cli" >&2
    exit 1
    ;;
esac

case "$ARCH" in
  x86_64|amd64)  ARCH_TAG="x86_64" ;;
  arm64|aarch64) ARCH_TAG="aarch64" ;;
  *)
    echo "error: unsupported architecture: $ARCH" >&2
    exit 1
    ;;
esac

TARGET="${ARCH_TAG}-${OS_TAG}"
ASSET="ochre-${TARGET}.tar.gz"

if [ -n "${OCHRE_RELEASE_BASE_URL:-}" ]; then
  BASE_URL="${OCHRE_RELEASE_BASE_URL%/}"
elif [ "$VERSION" = "latest" ]; then
  BASE_URL="https://github.com/${REPO}/releases/latest/download"
else
  case "$VERSION" in
    v*) TAG="$VERSION" ;;
    *)  TAG="v$VERSION" ;;
  esac
  BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
fi

URL="${BASE_URL}/${ASSET}"
SUMS_URL="${BASE_URL}/SHA256SUMS.txt"

echo "Installing Ochre (${VERSION}) for ${TARGET}..."
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

if ! curl -fsSL "$URL" -o "$TMP_DIR/$ASSET"; then
  echo "error: could not download $URL" >&2
  echo "hint: verify OCHRE_VERSION (${VERSION}) and target (${TARGET}), or build from source:" >&2
  echo "  cargo install --git https://github.com/$REPO ochre-cli" >&2
  exit 1
fi

if ! curl -fsSL "$SUMS_URL" -o "$TMP_DIR/SHA256SUMS.txt"; then
  echo "error: could not download checksum manifest $SUMS_URL (refusing unverified install)" >&2
  exit 1
fi

EXPECTED_SHA="$(awk -v asset="$ASSET" '$2 == asset || $2 == ("*" asset) { print $1; exit }' "$TMP_DIR/SHA256SUMS.txt")"
if [ -z "$EXPECTED_SHA" ]; then
  echo "error: no SHA-256 entry found for ${ASSET} in SHA256SUMS.txt (refusing unverified install)" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL_SHA="$(sha256sum "$TMP_DIR/$ASSET" | awk '{ print $1 }')"
elif command -v shasum >/dev/null 2>&1; then
  ACTUAL_SHA="$(shasum -a 256 "$TMP_DIR/$ASSET" | awk '{ print $1 }')"
else
  echo "error: neither sha256sum nor shasum is installed (cannot verify archive integrity)" >&2
  exit 1
fi

if [ "$ACTUAL_SHA" != "$EXPECTED_SHA" ]; then
  echo "error: SHA-256 checksum mismatch for ${ASSET}!" >&2
  echo "  expected: ${EXPECTED_SHA}" >&2
  echo "  actual:   ${ACTUAL_SHA}" >&2
  exit 1
fi

echo "✓ Verified SHA-256 checksum for ${ASSET}"

tar -xzf "$TMP_DIR/$ASSET" -C "$TMP_DIR"
mkdir -p "$INSTALL_DIR"
mv "$TMP_DIR/ochre" "$INSTALL_DIR/ochre"
chmod +x "$INSTALL_DIR/ochre"

echo "✓ Installed ochre to $INSTALL_DIR/ochre"

case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *)
    echo ""
    echo "Add Ochre to your PATH by adding this line to ~/.bashrc or ~/.zshrc:"
    echo "  export PATH=\"$INSTALL_DIR:\$PATH\""
    ;;
esac

echo "Run 'ochre --version' or 'ochre repl' to get started!"
