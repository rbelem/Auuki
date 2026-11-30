#!/usr/bin/env bash
# Build a signed debug APK for the Auuki Rune UI without Gradle.
#
# The debug signing key lives at ~/.android/auuki-debug.keystore (override with
# AUUKI_DEBUG_KEYSTORE), outside the build directory, so repeated builds keep
# the same signing identity and `adb install -r` works over an existing install.
# If that keystore becomes corrupt, move it aside and rebuild; the script never
# deletes it silently.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ABI="${1:-arm64-v8a}"
BUILD_ONLY="${BUILD_ONLY:-0}"
case "$ABI" in
  arm64-v8a) TARGET=aarch64-linux-android ;;
  x86_64) TARGET=x86_64-linux-android ;;
  *) echo "unsupported ABI: $ABI" >&2; exit 2 ;;
esac
SDK="${ANDROID_HOME:-}"
[ -d "$SDK" ] || { echo "ANDROID_HOME must point to an Android SDK" >&2; exit 1; }
NDK="${ANDROID_NDK_LATEST_HOME:-}"
[ -d "$NDK" ] || { echo "ANDROID_NDK_LATEST_HOME must point to an NDK" >&2; exit 1; }
PLATFORM_DIR="$(ls -1d "$SDK"/platforms/android-* 2>/dev/null | sort -V | tail -n 1)"
BUILD_TOOLS="$(ls -1d "$SDK"/build-tools/* 2>/dev/null | sort -V | tail -n 1)"
ANDROID_JAR="$PLATFORM_DIR/android.jar"
[ -f "$ANDROID_JAR" ] && [ -x "$BUILD_TOOLS/aapt2" ] && [ -x "$BUILD_TOOLS/d8" ] || { echo "SDK platform/build-tools missing" >&2; exit 1; }
NDK_BIN="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
CC_PATH="$(ls -1 "$NDK_BIN/$TARGET"*-clang 2>/dev/null | sort -V | tail -n 1)"
[ -x "$CC_PATH" ] || { echo "NDK clang for $TARGET not found" >&2; exit 1; }
TENV="${TARGET//-/_}"
export "CC_$TENV=$CC_PATH" "AR_$TENV=$NDK_BIN/llvm-ar"
export "CARGO_TARGET_$(printf "%s" "$TARGET" | tr "[:lower:]-" "[:upper:]_")_LINKER=$CC_PATH"
echo "Building auuki_android for $TARGET..."
# The emulator's ranchu Vulkan driver advertises VK_EXT_debug_utils but its
# vkSetDebugUtilsObjectNameEXT dereferences a null pointer and SIGSEGVs. wgpu
# enables that extension only when InstanceFlags::DEBUG is set, and wgpu-types
# sets it from cfg!(debug_assertions). Compile wgpu-types alone without debug
# assertions so the debug APK renders on lavapipe; every other crate keeps its
# debug assertions and this stays a normal debug build.
cargo build --manifest-path "$ROOT/Cargo.toml" --target "$TARGET" -p auuki-android \
    --config 'profile.dev.package.wgpu-types.debug-assertions=false'
SO="$ROOT/target/$TARGET/debug/libauuki_android.so"
[ -f "$SO" ] || { echo "missing $SO" >&2; exit 1; }
python3 "$ROOT/scripts/check_android_so.py" --so "$SO" --clang "$CC_PATH" --nm "$NDK_BIN/llvm-nm" --readelf "$NDK_BIN/llvm-readelf" --require-symbol JNI_OnLoad
RUNE_KT_DIR="$(dirname "$(find "$HOME/.cargo/git/checkouts" -path '*/a781228/crates/rune/android/src/main/java/dev/rune/RuneActivity.kt' 2>/dev/null | head -n 1)" 2>/dev/null || true)"
[ -n "$RUNE_KT_DIR" ] && [ -f "$RUNE_KT_DIR/RuneActivity.kt" ] || { echo "Rune Kotlin host sources not found" >&2; exit 1; }
APP_KT_DIR="$ROOT/android/kotlin"
[ -d "$APP_KT_DIR" ] || { echo "missing app Kotlin sources at $APP_KT_DIR" >&2; exit 1; }
mapfile -t APP_KT < <(find "$APP_KT_DIR" -name '*.kt' | sort)
[ "${#APP_KT[@]}" -gt 0 ] || { echo "no Kotlin sources under $APP_KT_DIR" >&2; exit 1; }
OUT="$ROOT/target/android/auuki/$ABI"
# The signing key must outlive the per-build wipe of $OUT, or every build signs
# with a new key and `adb install -r` fails with INSTALL_FAILED_UPDATE_INCOMPATIBLE.
source "$ROOT/scripts/lib/android-debug-keystore.sh"
KEY="$(auuki_debug_keystore_path)"
ensure_android_debug_keystore "$KEY" "CN=Auuki Debug,O=Auuki,C=US" "$OUT/debug.keystore"
rm -rf "$OUT"; mkdir -p "$OUT/classes" "$OUT/dex" "$OUT/apk/lib/$ABI"
# Droidplug needs its Java classes on the dex, or btleplug's init fails with NoClassDefFound.
BTLEPLUG_ROOT="$(find "$HOME/.cargo/registry/src" -type d -path '*/btleplug-0.13.5/src/droidplug/java/src/main/java' 2>/dev/null | head -n 1)"
[ -n "$BTLEPLUG_ROOT" ] && [ -f "$BTLEPLUG_ROOT/com/nonpolynomial/btleplug/android/impl/Adapter.java" ] || { echo "btleplug Android Java sources not found" >&2; exit 1; }
# Droidplug scans with setLegacy(false), which sees only Bluetooth 5 extended advertising.
# Sensors like the Polar H10 use legacy advertising, so patch a local copy before javac.
BTLEPLUG_PATCHED="$OUT/btleplug-java"
cp -r "$BTLEPLUG_ROOT" "$BTLEPLUG_PATCHED"
sed -i 's/setLegacy(false)/setLegacy(true)/' "$BTLEPLUG_PATCHED/com/nonpolynomial/btleplug/android/impl/Adapter.java"
mapfile -t BTLEPLUG_JAVA < <(find "$BTLEPLUG_PATCHED" -name '*.java' | sort)
# Rune's host classes plus Auuki's service and application.
kotlinc -cp "$ANDROID_JAR" -jvm-target 11 -d "$OUT/classes.jar" "$RUNE_KT_DIR"/*.kt "${APP_KT[@]}"
# Droidplug's Java bridge would otherwise be missing from the dex and init would fail.
javac -source 11 -target 11 -cp "$ANDROID_JAR" -d "$OUT/classes" "${BTLEPLUG_JAVA[@]}"
python3 - "$OUT" <<'PY'
import os, sys, zipfile
out = sys.argv[1]
with zipfile.ZipFile(os.path.join(out, "classes.jar"), "a", zipfile.ZIP_DEFLATED) as jar:
    for root, _, files in os.walk(os.path.join(out, "classes")):
        for name in files:
            full = os.path.join(root, name)
            jar.write(full, os.path.relpath(full, os.path.join(out, "classes")))
PY
KOTLINC_BIN="$(command -v kotlinc)"
KOTLIN_HOME="$(cd "$(dirname "$KOTLINC_BIN")/.." && pwd)"
STD=""
for c in "$KOTLIN_HOME/lib/kotlin-stdlib.jar" "$KOTLIN_HOME/libexec/lib/kotlin-stdlib.jar"; do [ -f "$c" ] && STD="$c" && break; done
D8_INPUTS=("$OUT/classes.jar"); [ -n "$STD" ] && D8_INPUTS+=("$STD")
"$BUILD_TOOLS/d8" --lib "$ANDROID_JAR" --min-api 26 --output "$OUT/dex" "${D8_INPUTS[@]}"
"$BUILD_TOOLS/aapt2" link -I "$ANDROID_JAR" --manifest "$ROOT/android/AndroidManifest.xml" -o "$OUT/unaligned.apk"
cp "$OUT/dex/classes.dex" "$OUT/apk/classes.dex"
cp "$SO" "$OUT/apk/lib/$ABI/libauuki_android.so"
if command -v zip >/dev/null 2>&1; then
  (cd "$OUT/apk" && zip -q -r "$OUT/unaligned.apk" classes.dex "lib/$ABI/libauuki_android.so")
else
  python3 - "$OUT" "$ABI" <<'PY'
import os, sys, zipfile
out, abi = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(os.path.join(out, "unaligned.apk"), "a", zipfile.ZIP_DEFLATED) as z:
    z.write(os.path.join(out, "apk", "classes.dex"), "classes.dex")
    z.write(os.path.join(out, "apk", "lib", abi, "libauuki_android.so"), f"lib/{abi}/libauuki_android.so")
PY
fi
"$BUILD_TOOLS/zipalign" -f -p 4 "$OUT/unaligned.apk" "$OUT/aligned.apk"
APK="$OUT/auuki-$ABI.apk"
"$BUILD_TOOLS/apksigner" sign --ks "$KEY" --ks-pass pass:android --key-pass pass:android --out "$APK" "$OUT/aligned.apk"
echo "Built APK: $APK"
[ "$BUILD_ONLY" = "1" ] && exit 0
adb install -r "$APK"
adb shell am start -n dev.rune.hello/dev.rune.RuneActivity
