#!/usr/bin/env bash
# Cross-compile the mezaam-gateway binary in WSL for the production
# Linux server at 158.220.87.109. Run this from the repo root on
# Windows via `wsl ./deploy/brainpad/build-gateway.sh`.
#
# Output: core/target/x86_64-unknown-linux-gnu/release/mezaam-gateway
#
# Idempotent — re-running only rebuilds changed crates thanks to cargo's
# incremental cache.

set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT/core"

echo ">> cargo build --release --bin mezaam-gateway (linux-gnu)"
cargo build \
    --release \
    --bin mezaam-gateway \
    --target x86_64-unknown-linux-gnu

BINARY="target/x86_64-unknown-linux-gnu/release/mezaam-gateway"
if [[ ! -f "$BINARY" ]]; then
    echo "!! build succeeded but binary not found at $BINARY"
    exit 1
fi

echo ">> stripping debug symbols"
strip "$BINARY" || true

echo ">> artifact:"
ls -la "$BINARY"
file "$BINARY"
