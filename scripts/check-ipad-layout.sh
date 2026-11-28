#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v xcodegen >/dev/null; then
    brew install xcodegen
fi
export SDKROOT="$(xcrun --sdk iphonesimulator --show-sdk-path)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
mkdir -p "$CARGO_TARGET_DIR" dist
cargo rustc --locked -p duet-game --lib --release --target aarch64-apple-ios-sim --crate-type staticlib \
    -- --print native-static-libs 2>&1 | tee "$CARGO_TARGET_DIR/ipad-build.log"
native_flags="$(sed -n 's/^note: native-static-libs: //p' "$CARGO_TARGET_DIR/ipad-build.log" | tail -1)"
printf 'OTHER_LDFLAGS = "%s" %s -framework AVFoundation -framework UIKit\n' \
    "$CARGO_TARGET_DIR/aarch64-apple-ios-sim/release/libduet_game.a" "$native_flags" > mobile/ios/qa/Rust.xcconfig
xcodegen generate --spec mobile/ios/qa/project.yml
simulator=$(xcrun simctl list devices available --json | python3 -c \
    'import json,sys; print(next(d["udid"] for _, group in sorted(json.load(sys.stdin)["devices"].items(), reverse=True) for d in group if d["isAvailable"] and d["name"].startswith("iPad")))')
xcrun simctl bootstatus "$simulator" -b
result_path="$PWD/dist/ipad-layout.xcresult"
if [[ -e "$result_path" ]]; then result_path="$PWD/dist/ipad-layout-$(date +%s).xcresult"; fi
status=0
xcodebuild test -project mobile/ios/qa/DuetLayout.xcodeproj -scheme DuetLayout \
    -destination "id=$simulator" -parallel-testing-enabled NO -resultBundlePath "$result_path" || status=$?
if [[ -d "$result_path" ]]; then
    xcrun xcresulttool export attachments --path "$result_path" --output-path dist/ipad-layout
fi
exit "$status"
