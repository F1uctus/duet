#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ -f dist/web/duet_bg.wasm ]]; then
    export DUET_BUNDLE_WEB="$PWD/dist/web"
fi
cargo build --locked --release -p duet-game -p duet-server --bin duet --bin duet-server
mkdir -p dist
cp "${CARGO_TARGET_DIR:-target}/release/duet" dist/duet-linux
cp "${CARGO_TARGET_DIR:-target}/release/duet-server" dist/duet-server
