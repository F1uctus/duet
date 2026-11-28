#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_SDK_ROOT:?Set ANDROID_SDK_ROOT}"
: "${JAVA_HOME:?Set JAVA_HOME to a JDK}"
: "${ANDROID_NDK_HOME:=$ANDROID_SDK_ROOT/ndk/28.2.13676358}"
sdk="$ANDROID_SDK_ROOT"
tools="$sdk/build-tools/36.0.0"
android_jar="$sdk/platforms/android-36/android.jar"
ndk_bin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
[[ -x "$ndk_bin/aarch64-linux-android28-clang" && -r "$android_jar" && -x "$tools/aapt2" ]]
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ndk_bin/aarch64-linux-android28-clang"
export CC_aarch64_linux_android="$CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER"
export AR_aarch64_linux_android="$ndk_bin/llvm-ar"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export DUET_BUNDLE_WEB="${DUET_BUNDLE_WEB:-$PWD/dist/web}"
test -f "$DUET_BUNDLE_WEB/index.html"
cargo rustc --locked -p duet-game --lib --target aarch64-linux-android --release --crate-type cdylib
mkdir -p dist "$CARGO_TARGET_DIR/android-tools"
zxing="$CARGO_TARGET_DIR/android-tools/zxing-core-3.5.3.jar"
if [[ ! -f "$zxing" ]]; then
    curl -fLsS --retry 3 -o "$zxing.part" https://repo.maven.apache.org/maven2/com/google/zxing/core/3.5.3/core-3.5.3.jar
    mv "$zxing.part" "$zxing"
fi
package=$(mktemp -d)
trap 'rm -rf -- "$package"' EXIT
mkdir -p "$package/classes" "$package/lib/arm64-v8a"
"$JAVA_HOME/bin/javac" --release 8 -cp "$android_jar:$zxing" -d "$package/classes" mobile/android/*.java
"$JAVA_HOME/bin/jar" cf "$package/classes.jar" -C "$package/classes" .
"$tools/d8" --min-api 28 --lib "$android_jar" --output "$package" "$package/classes.jar" "$zxing"
"$tools/aapt2" link -I "$android_jar" --manifest mobile/android/AndroidManifest.xml -o "$package/app.apk"
"$ndk_bin/llvm-strip" --strip-unneeded -o "$package/lib/arm64-v8a/libduet_game.so" \
    "$CARGO_TARGET_DIR/aarch64-linux-android/release/libduet_game.so"
(cd "$package" && zip -q -0 app.apk classes.dex lib/arm64-v8a/libduet_game.so)
"$tools/zipalign" -f -P 16 4 "$package/app.apk" "$package/aligned.apk"
debug_key="$CARGO_TARGET_DIR/android-tools/debug.jks"
if [[ ! -f "$debug_key" ]]; then
    "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$debug_key" -alias androiddebugkey \
        -storepass android -keypass android -dname "CN=Android Debug" -keyalg RSA -keysize 2048 -validity 10000
fi
"$tools/apksigner" sign --ks "$debug_key" --ks-pass pass:android --key-pass pass:android \
    --v4-signing-enabled false --out "$package/duet-android.apk" "$package/aligned.apk"
"$tools/apksigner" verify "$package/duet-android.apk"
mv "$package/duet-android.apk" dist/duet-android.apk
