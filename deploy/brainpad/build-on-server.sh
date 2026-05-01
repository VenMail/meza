#!/usr/bin/env bash
# Build mezaam-gateway directly on the brainpad production box.
#
# Why: WSL cross-compilation on Windows has been blocked by stuck apt
# processes requiring a sudo password we don't have. The production
# server already has gcc, has passwordless sudo for venservant, and
# the Rust install + build fits in the remaining 6 GB of disk if we
# clean up aggressively afterwards.
#
# Sequence:
#   1. Install rustup in user space (no root needed).
#   2. Unpack the uploaded source tarball to ~/mezaam-build/.
#   3. cargo build --release --bin mezaam-gateway.
#   4. Strip debuginfo.
#   5. Move the ~20 MB binary to /opt/mezaam/.
#   6. Delete ~/.cargo, ~/.rustup, ~/mezaam-build, and the source
#      tarball — reclaim ~3 GB so the box isn't stuck at capacity.
#
# Idempotent — rerunning only reinstalls rustup if it's missing.

set -euo pipefail

BUILD_DIR="$HOME/mezaam-build"
TARBALL="/tmp/mezaam-core.tgz"
INSTALL_DIR="/opt/mezaam"

echo ">>> verifying prereqs"
command -v gcc >/dev/null || { echo "gcc missing"; exit 1; }

if ! command -v cargo >/dev/null && ! [ -x "$HOME/.cargo/bin/cargo" ]; then
    echo ">>> installing rustup (~500 MB) in user space"
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | \
        sh -s -- -y --profile minimal --default-toolchain stable
fi
export PATH="$HOME/.cargo/bin:$PATH"

echo ">>> rust version"
cargo --version
rustc --version

echo ">>> unpacking source"
rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR"
tar -xzf "$TARBALL" -C "$BUILD_DIR" --strip-components=1

echo ">>> cargo build --release --bin mezaam-gateway"
cd "$BUILD_DIR"
# Use CARGO_TARGET_DIR under the build dir so cleanup is one rm -rf.
export CARGO_TARGET_DIR="$BUILD_DIR/target"
cargo build --release --bin mezaam-gateway

BIN="$CARGO_TARGET_DIR/release/mezaam-gateway"
echo ">>> stripping"
strip "$BIN" || true
ls -lh "$BIN"

echo ">>> installing to $INSTALL_DIR"
sudo install -d -m 0755 -o venservant -g venservant "$INSTALL_DIR"
sudo install -m 0755 -o venservant -g venservant "$BIN" \
    "$INSTALL_DIR/mezaam-gateway"

echo ">>> cleaning up build artifacts (~3 GB)"
rm -rf "$BUILD_DIR"
rm -f "$TARBALL"
# Keep ~/.cargo and ~/.rustup if $KEEP_RUST=1 is set, else nuke them
# to free disk. Next build reinstalls rustup fresh — trivially cheap.
if [[ "${KEEP_RUST:-0}" != "1" ]]; then
    rm -rf "$HOME/.cargo" "$HOME/.rustup"
fi

echo ">>> done. installed binary:"
ls -lh "$INSTALL_DIR/mezaam-gateway"
df -h / | tail -1
