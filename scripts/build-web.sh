#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
wasm_cli=$(awk '/^name = "wasm-bindgen"$/{getline;gsub(/"/,"",$3);print $3;exit}' Cargo.lock)
if ! command -v wasm-bindgen >/dev/null || [[ $(wasm-bindgen --version) != "wasm-bindgen $wasm_cli" ]]; then
    printf 'Install wasm-bindgen-cli %s and add it to PATH.\n' "$wasm_cli" >&2
    exit 1
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo rustc --locked -p duet-game --lib --target wasm32-unknown-unknown --profile web --crate-type cdylib
mkdir -p dist
duet_web=$(mktemp -d "$PWD/dist/.web.XXXXXX")
trap 'rm -rf -- "$duet_web"' EXIT
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir "$duet_web" --out-name duet \
    "$CARGO_TARGET_DIR/wasm32-unknown-unknown/web/duet_game.wasm"
cp web/index.html "$duet_web/index.html"
gzip -nk "$duet_web/duet_bg.wasm"
if [[ -d dist/web ]]; then rm -rf -- dist/web; fi
mv "$duet_web" dist/web
