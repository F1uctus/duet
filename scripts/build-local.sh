#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --release -p duet-game --bin duet -p duet-server
mkdir -p dist
cp "${CARGO_TARGET_DIR:-target}/release/duet" dist/duet-linux
cp "${CARGO_TARGET_DIR:-target}/release/duet-server" dist/duet-server
