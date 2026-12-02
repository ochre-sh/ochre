#!/usr/bin/env sh
set -eu

REPO="${OCHRE_REPO:-ochre-sh/ochre}"
INSTALL_DIR="${OCHRE_INSTALL_DIR:-$HOME/.local/bin}"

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
URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"

echo "Installing Ochre for ${TARGET}..."
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

if ! curl -fsSL "$URL" -o "$TMP_DIR/$ASSET"; then
  echo "error: could not download $URL" >&2
  echo "hint: make sure a release exists for ${TARGET}, or build from source:" >&2
  echo "  cargo install --git https://github.com/$REPO ochre-cli" >&2
  exit 1
fi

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
