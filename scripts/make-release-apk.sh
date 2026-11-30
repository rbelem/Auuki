#!/usr/bin/env bash
# Build an Android release cdylib for Auuki and package it into a signed APK.
# A release build is not needed for the emulator: build-android-apk.sh compiles
# wgpu-types without debug assertions, so the debug APK does not enable Vulkan
# debug utils (the emulator's vkSetDebugUtilsObjectNameEXT SIGSEGVs). Keep this
# for release artifacts. Run scripts/start-emulator-lavapipe.sh first; then
# install the APK.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
source "$ROOT/scripts/lib/android-debug-keystore.sh"
ABI="${1:-x86_64}"
case "$ABI" in
  x86_64) TARGET=x86_64-linux-android ; NDK_CLANG=x86_64-linux-android ;;
  arm64-v8a) TARGET=aarch64-linux-android ; NDK_CLANG=aarch64-linux-android ;;
  *) echo "unsupported ABI: $ABI" >&2; exit 2 ;;
esac
NDK="${ANDROID_NDK_LATEST_HOME:-}"
[ -d "$NDK" ] || NDK="$(ls -1d "${ANDROID_HOME:-$HOME/Android/Sdk}"/ndk/* 2>/dev/null | sort -V | tail -n 1)"
[ -d "$NDK" ] || { echo "Android NDK not found; set ANDROID_NDK_LATEST_HOME" >&2; exit 1; }
NDK_BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
CC="$(ls -1 "$NDK_BIN/$NDK_CLANG"*-clang 2>/dev/null | sort -V | tail -n 1)"
[ -x "$CC" ] || { echo "NDK clang for $TARGET not found" >&2; exit 1; }
TENV="${TARGET//-/_}"
export "CC_$TENV=$CC" "AR_$TENV=$NDK_BIN/llvm-ar" "CARGO_TARGET_$(printf '%s' "$TENV" | tr '[:lower:]' '[:upper:]')_LINKER=$CC"
echo "Building release cdylib for $TARGET..."
cargo build --release --manifest-path "$ROOT/Cargo.toml" --target "$TARGET" -p auuki-android
REL="$ROOT/target/$TARGET/release/libauuki_android.so"
[ -f "$REL" ] || { echo "missing $REL" >&2; exit 1; }
SDK="${ANDROID_HOME:-$HOME/Android/Sdk}"
BT="$(ls -1d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -n 1)"
[ -x "$BT/apksigner" ] || { echo "build-tools (apksigner) not found" >&2; exit 1; }
WORK="$ROOT/target/android/auuki/$ABI/release-apk"
rm -rf "$WORK"; mkdir -p "$WORK"; cd "$WORK"
unzip -q "$ROOT/target/android/auuki/$ABI/auuki-$ABI.apk"
cp "$REL" "lib/$ABI/libauuki_android.so"
python3 - "$ABI" <<'PY'
import sys, zipfile
abi = sys.argv[1]
with zipfile.ZipFile("unsigned.apk", "w", zipfile.ZIP_DEFLATED) as z:
    for path, arc in [("AndroidManifest.xml","AndroidManifest.xml"), ("classes.dex","classes.dex"), (f"lib/{abi}/libauuki_android.so", f"lib/{abi}/libauuki_android.so")]:
        z.write(path, arc)
PY
KEY="$(auuki_debug_keystore_path)"
[ -f "$KEY" ] || { echo "debug keystore missing at $KEY; run scripts/build-android-apk.sh $ABI first" >&2; exit 1; }
"$BT/zipalign" -f -p 4 unsigned.apk aligned.apk
"$BT/apksigner" sign --ks "$KEY" --ks-pass pass:android --key-pass pass:android --out "auuki-release-$ABI.apk" aligned.apk
echo "Built: $WORK/auuki-release-$ABI.apk"
