#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export DUET_BUNDLE_WEB="${DUET_BUNDLE_WEB:-$PWD/dist/web}"
test -f "$DUET_BUNDLE_WEB/index.html"
export IPHONEOS_DEPLOYMENT_TARGET=15.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export SDKROOT="$(xcrun --sdk iphoneos --show-sdk-path)"
mkdir -p "$CARGO_TARGET_DIR"
cargo rustc --locked -p duet-game --lib --release --target aarch64-apple-ios --crate-type staticlib \
    -- --print native-static-libs 2>&1 | tee "$CARGO_TARGET_DIR/ios-build.log"
app_dir=$(mktemp -d)
trap 'rm -rf -- "$app_dir"' EXIT
app="$app_dir/Payload/Duet.app"
mkdir -p "$app" dist
cp mobile/ios/Info.plist "$app/Info.plist"
rust_archive="$CARGO_TARGET_DIR/aarch64-apple-ios/release/libduet_game.a"
native_flags="$(sed -n 's/^note: native-static-libs: //p' "$CARGO_TARGET_DIR/ios-build.log" | tail -1)"
read -r -a link_flags <<< "$native_flags"
xcrun --sdk iphoneos swiftc -swift-version 5 -O -target arm64-apple-ios15.0 -sdk "$SDKROOT" \
    -import-objc-header mobile/ios/Bridge.h -o "$app/Duet" mobile/ios/main.swift "$rust_archive" \
    "${link_flags[@]}" -framework AVFoundation -framework UIKit
if codesign -d "$app/Duet" >/dev/null 2>&1; then
    codesign --remove-signature "$app/Duet"
fi
plutil -lint "$app/Info.plist"
test "$(xcrun lipo -archs "$app/Duet")" = arm64
ditto -c -k --keepParent "$app_dir/Payload" dist/duet-ios-unsigned.ipa
unzip -t dist/duet-ios-unsigned.ipa
