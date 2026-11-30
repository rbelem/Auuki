#!/usr/bin/env bash
# Headless verification for the Auuki Rune UI and its Android host.
#
# Runs every step and reports each result instead of stopping at the first failure:
#   1. cargo test -p auuki-ui -p auuki-android
#   2. cargo check --target aarch64-linux-android -p auuki-android
#   3. a real signed APK build via scripts/build-android-apk.sh (BUILD_ONLY=1)
#   4. APK inspection: required zip entries and the apksigner signature
#   5. Rune --snap/--tree renders of the home, settings and workouts scenes
#   6. scripts/check_ui_trees.py label assertions against each tree
#   7. optional device check: VERIFY_DEVICE=basic checks the running app without
#      reinstalling; VERIFY_DEVICE=1 installs and launches first. Both then drive a
#      ride over the loopback RPC and assert it wrote a valid FIT file
#   8. a pass/fail/skip summary
#
# No device, emulator or GPU is needed. A machine without a GPU uses mesa's lavapipe
# Vulkan ICD; the script finds it in the Nix store (or honours an existing
# VK_ICD_FILENAMES). It also finds libxkbcommon and libwayland in the Nix store,
# because Rune links them even for headless snapshots and devbox does not export
# them.
#
# Emulator rendering: run scripts/start-emulator-lavapipe.sh first. The AVD must
# use `-gpu lavapipe`; SwiftShader reports max_compute_workgroups_per_dimension=0,
# so Rune cannot create a device. A debug APK used to SIGSEGV in the emulator's
# vkSetDebugUtilsObjectNameEXT; scripts/build-android-apk.sh now compiles
# wgpu-types without debug assertions, so wgpu does not enable Vulkan debug utils
# and the debug APK renders. Use VERIFY_ABI=x86_64, or set
# VERIFY_DEVICE_SERIAL=emulator-5554 and let the script read the ABI. The device
# step installs the debug APK and asserts that the screencap is not a black
# surface.
#
# Android tooling is discovered, not assumed:
#   - ANDROID_HOME defaults to ~/Android/Sdk when that directory exists.
#   - ANDROID_NDK_LATEST_HOME defaults to the newest ~/Android/Sdk/ndk/*.
#   - The Android Rust target lives in a rustup toolchain that the cargo on PATH
#     may not use, so the script finds a toolchain with aarch64-linux-android std
#     and prepends its bin directory for the Android steps only.
#   - kotlinc is found at ~/.local/bin, on PATH, or in the Nix store.
#
# Environment:
#   RUNE_SNAP_SIZE=420x900     viewport passed to --size
#   VERIFY_REQUIRE_KEYS=1      also require tab-home/tab-settings/tab-workouts keys
#   VERIFY_SKIP_ANDROID=1      skip steps 2-4
#   VERIFY_SKIP_APK=1          skip the APK build and inspection, keep the cross-compile check
#   VERIFY_ABI=arm64-v8a       ABI passed to the APK build (arm64-v8a or x86_64)
#   VERIFY_DEVICE_SERIAL=...   adb serial to use for the optional device step
#   VERIFY_DEVICE=basic         check pid, foreground service and a Rune tick on device
#   VERIFY_DEVICE=hrm           basic checks, then tap the HRM switch and assert a live
#                               heart rate (needs an unlocked device and a heart-rate strap)
#   VERIFY_DEVICE=1             install and launch the APK on the attached device
#   VERIFY_HRM_TIMEOUT=90       seconds to wait for CONNECTED and a heart-rate value
#
# Exit status: 0 when every step passed or was legitimately skipped, 1 when any
# step failed. Missing SDK/NDK is a skip with a printed reason, never a pass.

set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$script_dir/.." && pwd)"
snap_dir="$root/target/snap"
snap_size="${RUNE_SNAP_SIZE:-420x900}"
abi="${VERIFY_ABI:-}"
if [ -z "$abi" ] && command -v adb >/dev/null 2>&1; then
    # Match the build to the device under test, so VERIFY_DEVICE=1 works on an
    # x86_64 emulator without also setting VERIFY_ABI.
    probe_serial="${VERIFY_DEVICE_SERIAL:-$(adb devices | awk 'NR > 1 && $2 == "device" { print $1; exit }')}"
    if [ -n "$probe_serial" ]; then
        case "$(adb -s "$probe_serial" shell getprop ro.product.cpu.abi 2>/dev/null | tr -d '\r')" in
            arm64-v8a*) abi=arm64-v8a ;;
            x86_64*) abi=x86_64 ;;
        esac
    fi
fi
abi="${abi:-arm64-v8a}"

mkdir -p "$snap_dir"

pass=0
fail=0
skip=0
results=()

record_pass() {
    pass=$((pass + 1))
    results+=("PASS  $1")
    echo "PASS  $1"
}

record_fail() {
    fail=$((fail + 1))
    results+=("FAIL  $1")
    echo "FAIL  $1" >&2
}

record_skip() {
    skip=$((skip + 1))
    results+=("SKIP  $1")
    echo "SKIP  $1"
}

# Print the first path matching a shell glob, or nothing. Nix store hashes change,
# so every lookup is a pattern, never a fixed path.
first_glob() {
    shopt -s nullglob
    local matches=($1)
    shopt -u nullglob
    if [ ${#matches[@]} -gt 0 ]; then
        printf '%s\n' "${matches[0]}"
    fi
}

# Put a directory on the front of a path-like variable, once.
prepend_path() {
    local var="$1"
    local dir="$2"
    [ -n "$dir" ] || return 0
    local current
    current="${!var:-}"
    case ":$current:" in
        *":$dir:"*) return 0 ;;
    esac
    export "$var=$dir${current:+:$current}"
}

# A rustup toolchain whose sysroot has the Android std library. The cargo on PATH
# may be a Nix package with only the host target, so prefer this one for Android.
find_android_cargo() {
    local toolchain
    for toolchain in "$HOME"/.rustup/toolchains/*; do
        if [ -x "$toolchain/bin/cargo" ] && [ -d "$toolchain/lib/rustlib/aarch64-linux-android/lib" ]; then
            printf '%s\n' "$toolchain/bin/cargo"
            return 0
        fi
    done
}

# --- host library discovery -------------------------------------------------
# Rune's winit/xkbcommon dependency makes the linker ask for -lxkbcommon even
# though a headless --snap run never opens a window. On NixOS these live only in
# the store, so make them discoverable without hardcoding a hash.
xkb_so="$(first_glob '/nix/store/*libxkbcommon-1.13.2/lib/libxkbcommon.so')"
if [ -z "$xkb_so" ]; then
    xkb_so="$(first_glob '/nix/store/*libxkbcommon-*/lib/libxkbcommon.so')"
fi
wayland_so="$(first_glob '/nix/store/*wayland-1.24.0/lib/libwayland-client.so')"
if [ -z "$wayland_so" ]; then
    wayland_so="$(first_glob '/nix/store/*wayland-*/lib/libwayland-client.so')"
fi
xkb_dir=""
wayland_dir=""
[ -n "$xkb_so" ] && xkb_dir="$(dirname "$xkb_so")"
[ -n "$wayland_so" ] && wayland_dir="$(dirname "$wayland_so")"

prepend_path LIBRARY_PATH "$xkb_dir"
prepend_path LIBRARY_PATH "$wayland_dir"
prepend_path LD_LIBRARY_PATH "$xkb_dir"
prepend_path LD_LIBRARY_PATH "$wayland_dir"

if [ -z "$xkb_dir" ]; then
    echo "note: libxkbcommon not found in /nix/store; linking only works if the host already provides it" >&2
fi

# --- software Vulkan driver --------------------------------------------------
mesa_so="$(first_glob '/nix/store/*mesa-*/lib/libvulkan_lvp.so')"
vulkan_so="$(first_glob '/nix/store/*vulkan-loader-*/lib/libvulkan.so.1')"
mesa_dir=""
vulkan_dir=""
[ -n "$mesa_so" ] && mesa_dir="$(dirname "$mesa_so")"
[ -n "$vulkan_so" ] && vulkan_dir="$(dirname "$vulkan_so")"
prepend_path LD_LIBRARY_PATH "$mesa_dir"
prepend_path LD_LIBRARY_PATH "$vulkan_dir"

if [ -z "${VK_ICD_FILENAMES:-}" ]; then
    icd="$(first_glob '/nix/store/*mesa-*/share/vulkan/icd.d/lvp_icd.x86_64.json')"
    if [ -n "$icd" ]; then
        export VK_ICD_FILENAMES="$icd"
    fi
fi

# --- Android toolchain discovery --------------------------------------------
if [ -z "${ANDROID_HOME:-}" ] && [ -d "$HOME/Android/Sdk" ]; then
    export ANDROID_HOME="$HOME/Android/Sdk"
fi
if [ -z "${ANDROID_NDK_LATEST_HOME:-}" ] && [ -n "${ANDROID_HOME:-}" ] && [ -d "$ANDROID_HOME/ndk" ]; then
    newest_ndk="$(ls -1d "$ANDROID_HOME"/ndk/*/ 2>/dev/null | sort -V | tail -n 1 || true)"
    if [ -n "$newest_ndk" ]; then
        export ANDROID_NDK_LATEST_HOME="${newest_ndk%/}"
    fi
fi

android_cargo="$(find_android_cargo || true)"
android_bin=""
[ -n "$android_cargo" ] && android_bin="$(dirname "$android_cargo")"

kotlinc_path="$(first_glob '/nix/store/*kotlin-2.2.20/bin/kotlinc')"
if [ -z "$kotlinc_path" ]; then
    kotlinc_path="$(command -v kotlinc || true)"
fi
kotlin_dir=""
[ -n "$kotlinc_path" ] && kotlin_dir="$(dirname "$kotlinc_path")"

# PATH for the Android steps: Android-capable rustc first, then kotlin and adb.
android_path="$PATH"
[ -n "$kotlin_dir" ] && android_path="$kotlin_dir:$android_path"
[ -n "$android_bin" ] && android_path="$android_bin:$android_path"
[ -d "$HOME/.local/bin" ] && android_path="$HOME/.local/bin:$android_path"

echo "== environment"
echo "   host cargo:         $(command -v cargo || echo MISSING)"
if command -v cargo >/dev/null 2>&1; then
    echo "   host cargo version: $(cargo --version)"
fi
echo "   android cargo:      ${android_cargo:-<not found; Android target std missing>}"
echo "   kotlinc:            ${kotlinc_path:-<not found>}"
echo "   libxkbcommon:       ${xkb_dir:-<not found>}"
echo "   libwayland-client:  ${wayland_dir:-<not found>}"
echo "   lavapipe:           ${mesa_so:-<not found>}"
echo "   VK_ICD_FILENAMES:   ${VK_ICD_FILENAMES:-<unset>}"
echo "   ANDROID_HOME:       ${ANDROID_HOME:-<unset>}"
echo "   ANDROID_NDK_HOME:   ${ANDROID_NDK_LATEST_HOME:-<unset>}"

# --- 1. host tests -----------------------------------------------------------
echo
if ! command -v cargo >/dev/null 2>&1; then
    record_fail "cargo test: cargo is not on PATH"
else
    echo "== 1/7 cargo test -p auuki-ui -p auuki-android"
    if (cd "$root" && cargo test -p auuki-ui -p auuki-android); then
        record_pass "cargo test -p auuki-ui -p auuki-android"
    else
        record_fail "cargo test -p auuki-ui -p auuki-android"
    fi
fi

# --- 2. Android cross-compile check -----------------------------------------
echo
echo "== 2/7 cargo check --target aarch64-linux-android -p auuki-android"
if [ -z "${ANDROID_HOME:-}" ] || [ ! -d "${ANDROID_HOME:-}" ]; then
    record_skip "android check: ANDROID_HOME is unset or not a directory (install the Android SDK, then rerun)"
elif [ -z "${ANDROID_NDK_LATEST_HOME:-}" ] || [ ! -d "${ANDROID_NDK_LATEST_HOME:-}" ]; then
    record_skip "android check: ANDROID_NDK_LATEST_HOME is unset or not a directory (install the NDK, then rerun)"
elif [ -z "$android_cargo" ]; then
    record_fail "android check: no rustup toolchain with aarch64-linux-android std (rustup target add aarch64-linux-android)"
elif [ "${VERIFY_SKIP_ANDROID:-0}" = "1" ]; then
    record_skip "android check: disabled by VERIFY_SKIP_ANDROID=1"
else
    ndk_bin="$ANDROID_NDK_LATEST_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
    cc_path="$(first_glob "$ndk_bin/aarch64-linux-android*-clang")"
    if [ -z "$cc_path" ]; then
        record_fail "android check: NDK present but no aarch64-linux-android clang under $ndk_bin"
    elif (cd "$root" && PATH="$android_path" \
            CC_aarch64_linux_android="$cc_path" \
            AR_aarch64_linux_android="$ndk_bin/llvm-ar" \
            CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$cc_path" \
            cargo check --target aarch64-linux-android -p auuki-android); then
        record_pass "cargo check --target aarch64-linux-android -p auuki-android"
    else
        record_fail "cargo check --target aarch64-linux-android -p auuki-android"
    fi
fi

# --- 3. real APK build -------------------------------------------------------
echo
echo "== 3/7 build signed APK ($abi)"
if [ "${VERIFY_SKIP_ANDROID:-0}" = "1" ] || [ "${VERIFY_SKIP_APK:-0}" = "1" ]; then
    record_skip "apk build: disabled by VERIFY_SKIP_ANDROID/VERIFY_SKIP_APK"
elif [ -z "${ANDROID_HOME:-}" ] || [ ! -d "${ANDROID_HOME:-}" ] || [ -z "${ANDROID_NDK_LATEST_HOME:-}" ] || [ ! -d "${ANDROID_NDK_LATEST_HOME:-}" ]; then
    record_skip "apk build: ANDROID_HOME and ANDROID_NDK_LATEST_HOME are required"
elif [ -z "$kotlinc_path" ]; then
    record_fail "apk build: kotlinc not found (install kotlin or set PATH)"
elif (cd "$root" && PATH="$android_path" BUILD_ONLY=1 bash scripts/build-android-apk.sh "$abi"); then
    record_pass "build-android-apk.sh $abi (BUILD_ONLY=1)"
else
    record_fail "build-android-apk.sh $abi (BUILD_ONLY=1)"
fi

# --- 4. APK inspection -------------------------------------------------------
echo
echo "== 4/7 inspect APK"
apk="$root/target/android/auuki/$abi/auuki-$abi.apk"
if [ "${VERIFY_SKIP_ANDROID:-0}" = "1" ] || [ "${VERIFY_SKIP_APK:-0}" = "1" ]; then
    record_skip "apk inspect: disabled by VERIFY_SKIP_ANDROID/VERIFY_SKIP_APK"
elif [ ! -f "$apk" ]; then
    record_fail "apk inspect: $apk does not exist"
else
    if python3 - "$apk" "$abi" <<'PY'
import sys
import zipfile

apk, abi = sys.argv[1], sys.argv[2]
native = "lib/" + abi + "/libauuki_android.so"
required = {"classes.dex", "AndroidManifest.xml", native}
with zipfile.ZipFile(apk) as archive:
    names = set(archive.namelist())
    missing = sorted(required - names)
    if missing:
        print("missing entries: " + ", ".join(missing))
        raise SystemExit(1)
    size = archive.getinfo(native).file_size
    if size < 1_000_000:
        print("native library is suspiciously small: %d bytes" % size)
        raise SystemExit(1)
    print("entries ok: classes.dex, AndroidManifest.xml, %s (%d bytes)" % (native, size))
PY
    then
        record_pass "apk entries (classes.dex, manifest, native lib)"
    else
        record_fail "apk entries (classes.dex, manifest, native lib)"
    fi

    signer="$(first_glob "${ANDROID_HOME:-/nonexistent}/build-tools/*/apksigner")"
    if [ -z "$signer" ]; then
        record_skip "apk signature: apksigner not found under ANDROID_HOME/build-tools"
    elif "$signer" verify --print-certs "$apk" >/dev/null 2>&1; then
        record_pass "apk signature verifies with apksigner"
    else
        record_fail "apk signature does not verify with apksigner"
    fi

    aapt2_bin="$(first_glob "${ANDROID_HOME:-/nonexistent}/build-tools/*/aapt2")"
    if [ -z "$aapt2_bin" ]; then
        record_skip "apk badging: aapt2 not found under ANDROID_HOME/build-tools"
    else
        badging="$("$aapt2_bin" dump badging "$apk" 2>/dev/null || true)"
        if printf '%s\n' "$badging" | grep -q "package: name='dev.rune.hello'" &&
            printf '%s\n' "$badging" | grep -q "launchable-activity: name='dev.rune.RuneActivity'" &&
            printf '%s\n' "$badging" | grep -q "application: label='Auuki'" &&
            printf '%s\n' "$badging" | grep -q "native-code: '$abi'"; then
            record_pass "apk badging (package, RuneActivity, label Auuki, native-code $abi)"
        else
            record_fail "apk badging (package, activity, label, native-code)"
            printf '%s\n' "$badging" >&2
        fi
    fi
fi

# --- 5 and 6. render + label assertions -------------------------------------
scenes=(home settings workouts)
require_keys=()
if [ "${VERIFY_REQUIRE_KEYS:-0}" = "1" ]; then
    require_keys=(--require-keys)
fi

echo
for scene in "${scenes[@]}"; do
    tree="$snap_dir/$scene.json"
    png="$snap_dir/$scene.png"
    rm -f "$tree" "$png"

    echo "== 5/7 render scene '$scene' -> target/snap/$scene.json"
    render_ok=0
    if ! command -v cargo >/dev/null 2>&1; then
        record_fail "render $scene: cargo is not on PATH"
        continue
    fi
    if (cd "$root" && cargo run --quiet -p auuki-ui -- \
            --snap "$png" --tree "$tree" --scene "$scene" \
            --size "$snap_size" --scale 1 --settle); then
        if [ -s "$tree" ] && [ -s "$png" ]; then
            render_ok=1
            record_pass "render $scene (target/snap/$scene.png + $scene.json)"
        else
            record_fail "render $scene: command succeeded but did not write both files"
        fi
    else
        record_fail "render $scene: renderer exited non-zero (missing scene, or no GPU/lavapipe)"
    fi

    [ "$render_ok" = "1" ] || continue

    echo "== 6/7 check labels for '$scene'"
    if ! command -v python3 >/dev/null 2>&1; then
        record_fail "check $scene: python3 is not on PATH"
    elif python3 "$root/scripts/check_ui_trees.py" --tree "$tree" --screen "$scene" "${require_keys[@]}"; then
        record_pass "check $scene labels"
    else
        record_fail "check $scene labels (tree did not contain every expected label)"
    fi
done

# --- HRM device assertion ---------------------------------------------------
# `uiautomator dump` reads the accessibility tree Rune exposes to Android: the
# same labels, roles, keys and bounds as a headless --tree dump, in device
# pixels. The HRM switch is the node labelled "Heart rate monitor connection";
# after a tap its status word must read CONNECTED and the HEART RATE tile below
# it must show a bpm instead of the `--` placeholder.
hrm_device_check() {
    local serial="$1"
    local tree="$snap_dir/android-hrm.xml"
    local timeout="${VERIFY_HRM_TIMEOUT:-90}"
    local stay_on detail status

    if ! command -v python3 >/dev/null 2>&1; then
        record_fail "device hrm: python3 is not on PATH"
        return
    fi

    # Samsung Freecess kills the app when the screen sleeps mid-check. Keep the
    # screen on only for the duration, then restore the user's setting.
    stay_on="$(adb -s "$serial" shell settings get global stay_on_while_plugged_in 2>/dev/null | tr -d '\r')"
    case "$stay_on" in
        "" | null) stay_on=0 ;;
    esac
    adb -s "$serial" shell svc power stayon true >/dev/null 2>&1 || true
    adb -s "$serial" shell input keyevent KEYCODE_WAKEUP >/dev/null 2>&1 || true

    detail="$(python3 - "$serial" "$tree" "$timeout" <<'PY'
import re
import subprocess
import sys
import time
import xml.etree.ElementTree as ET

serial, tree_path, timeout = sys.argv[1], sys.argv[2], float(sys.argv[3])
remote = "/sdcard/auuki-window.xml"


def adb(*args):
    return subprocess.run(
        ["adb", "-s", serial, *args], capture_output=True, text=True, timeout=30
    )


def parse(xml):
    root = ET.fromstring(xml)
    nodes = []
    for node in root.iter("node"):
        text = " ".join((node.get("text") or "").split())
        desc = " ".join((node.get("content-desc") or "").split())
        match = re.fullmatch(
            r"\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]", node.get("bounds") or ""
        )
        nodes.append(
            {
                "text": text,
                "desc": desc,
                "rect": tuple(map(int, match.groups())) if match else None,
                "clickable": node.get("clickable") == "true",
            }
        )
    return nodes


def dump():
    result = adb("shell", "uiautomator", "dump", remote)
    if result.returncode != 0:
        raise RuntimeError(
            result.stderr.strip() or result.stdout.strip() or "uiautomator dump failed"
        )
    result = adb("exec-out", "cat", remote)
    if result.returncode != 0 or not result.stdout.strip():
        raise RuntimeError("could not read the uiautomator dump")
    with open(tree_path, "w", encoding="utf-8") as handle:
        handle.write(result.stdout)
    return parse(result.stdout)


def label(node):
    return (node["desc"] or node["text"]).casefold()


def inside(node, x, y):
    rect = node["rect"]
    return bool(rect) and rect[0] <= x <= rect[2] and rect[1] <= y <= rect[3]


def hrm_switch(nodes):
    for node in nodes:
        if "heart rate monitor connection" in label(node):
            return node
    # Fallback: the clickable row that contains the HRM label text.
    for text_node in nodes:
        if label(text_node) != "hrm" or not text_node["rect"]:
            continue
        rect = text_node["rect"]
        x, y = (rect[0] + rect[2]) // 2, (rect[1] + rect[3]) // 2
        candidates = [node for node in nodes if node["clickable"] and inside(node, x, y)]
        if candidates:
            return min(
                candidates,
                key=lambda node: (node["rect"][2] - node["rect"][0])
                * (node["rect"][3] - node["rect"][1]),
            )
    # Last resort: a build that exposes only the label still taps the row.
    for text_node in nodes:
        if label(text_node) == "hrm" and text_node["rect"]:
            return text_node
    return None


def tap(node):
    if not node["rect"]:
        return False
    rect = node["rect"]
    x, y = (rect[0] + rect[2]) // 2, (rect[1] + rect[3]) // 2
    return adb("shell", "input", "tap", str(x), str(y)).returncode == 0


def connected(nodes):
    return any(
        re.search(r"(?:^|\s)connected(?:\s|$)", label(node)) for node in nodes
    )


def heart_rate(nodes):
    tile = next(
        (node for node in nodes if label(node) == "heart rate" and node["rect"]), None
    )
    if tile is None:
        return None
    left, _, right, bottom = tile["rect"]
    values = []
    for node in nodes:
        value = label(node)
        if not re.fullmatch(r"\d{1,3}", value) or not node["rect"]:
            continue
        rect = node["rect"]
        x = (rect[0] + rect[2]) // 2
        # The value sits directly below its label in the same tile column.
        if left <= x <= right and rect[1] >= bottom - 2:
            values.append((rect[1], int(value)))
    return min(values)[1] if values else None


def wait_for(predicate, seconds):
    deadline = time.monotonic() + seconds
    last = None
    while time.monotonic() < deadline:
        time.sleep(1.0)
        try:
            last = dump()
        except Exception:
            continue
        if predicate(last):
            return True, last
    return False, last


def describe(nodes):
    if nodes is None:
        return "no tree"
    return "connected=%s heart_rate=%s" % (connected(nodes), heart_rate(nodes))


def main():
    try:
        nodes = dump()
    except Exception as error:
        print("could not dump the accessibility tree: %s" % error)
        return 1
    switch = hrm_switch(nodes)
    if switch is None:
        print("HRM switch is not in the accessibility tree")
        return 1

    # The switch toggles. A link that is already up is tapped off first, so the
    # final tap is always the connect action the ticket wants to verify.
    if connected(nodes):
        if not tap(switch):
            print("could not tap the HRM switch")
            return 1
        off, nodes = wait_for(lambda tree: not connected(tree), max(10, timeout / 4))
        if not off:
            print("HRM link stayed connected after a tap (%s)" % describe(nodes))
            return 1
        switch = hrm_switch(nodes) or switch

    if not tap(switch):
        print("could not tap the HRM switch")
        return 1

    ok, nodes = wait_for(
        lambda tree: connected(tree) and heart_rate(tree) is not None, timeout
    )
    if not ok:
        print("no live heart rate after %ds (%s)" % (timeout, describe(nodes)))
        return 1

    bpm = heart_rate(nodes)
    if not 20 <= bpm <= 250:
        print("heart rate out of range: %d bpm" % bpm)
        return 1
    print("switch reached CONNECTED, heart rate %d bpm" % bpm)
    return 0


sys.exit(main())
PY
)" && status=0 || status=$?

    adb -s "$serial" shell settings put global stay_on_while_plugged_in "$stay_on" >/dev/null 2>&1 || true

    if [ "$status" -eq 0 ]; then
        record_pass "device hrm ($serial): $detail"
    else
        record_fail "device hrm ($serial): ${detail:-assertion failed}"
    fi
}

# --- FIT device assertion ---------------------------------------------------
# A ride started and stopped through the loopback RPC must leave a valid FIT file in
# the app's private files directory. The helper reads it back with `adb run-as`, so
# the installed build must be debuggable; the manifest sets that for verification.
fit_device_check() {
    local serial="$1"
    if ! command -v python3 >/dev/null 2>&1; then
        record_fail "device fit: python3 is not on PATH"
    elif python3 "$root/scripts/check_device_fit.py" --serial "$serial"; then
        record_pass "device fit ($serial): ride stopped into a valid FIT file"
    else
        record_fail "device fit ($serial): no valid FIT file after a ride"
    fi
}

# --- 7. optional device install and launch ----------------------------------
echo
device_mode="${VERIFY_DEVICE:-0}"
if [ "$device_mode" = "basic" ] || [ "$device_mode" = "hrm" ]; then
    echo "== 7/7 basic device check (no install)"
    if ! command -v adb >/dev/null 2>&1; then
        record_fail "device basic: adb is not on PATH"
    else
        serial="${VERIFY_DEVICE_SERIAL:-$(adb devices | awk 'NR > 1 && $2 == "device" { print $1; exit }')}"
        if [ -z "$serial" ]; then
            record_fail "device basic: no adb device attached"
        else
            if [ "$device_mode" = "hrm" ]; then
                # A sleeping screen is a killed app on Samsung. Wake it and bring the
                # activity back before asserting, instead of failing on a dead process.
                adb -s "$serial" shell input keyevent KEYCODE_WAKEUP >/dev/null 2>&1 || true
                adb -s "$serial" shell am start -W -n dev.rune.hello/dev.rune.RuneActivity >/dev/null 2>&1 || true
                sleep 2
            fi
            pid="$(adb -s "$serial" shell pidof dev.rune.hello 2>/dev/null | tr -d '\r' || true)"
            svc="$(adb -s "$serial" shell dumpsys activity services dev.rune.hello 2>/dev/null || true)"
            tick="$(adb -s "$serial" logcat -d -t 500 2>/dev/null | grep 'I Rune.*tick=' | tail -n 1 || true)"
            reasons=""
            [ -n "$pid" ] || reasons="$reasons no-process"
            printf '%s' "$svc" | grep -q 'isForeground=true' || reasons="$reasons service-not-foreground"
            [ -n "$tick" ] || reasons="$reasons no-tick"
            if [ -z "$reasons" ]; then
                record_pass "device basic ($serial): pid=$pid, foreground service, $tick"
                if [ "$device_mode" = "hrm" ]; then
                    hrm_device_check "$serial"
                fi
                fit_device_check "$serial"
            else
                record_fail "device basic ($serial):$reasons"
            fi
        fi
    fi
elif [ "${VERIFY_DEVICE:-0}" != "1" ]; then
    if command -v adb >/dev/null 2>&1; then
        attached="$(adb devices | awk 'NR > 1 && $2 == "device" { print $1 }' | paste -sd, -)"
        if [ -n "$attached" ]; then
            record_skip "device run: attached ($attached); rerun with VERIFY_DEVICE=1 to install and launch"
        else
            record_skip "device run: no adb device attached (APK built but not installed)"
        fi
    else
        record_skip "device run: adb not on PATH"
    fi
elif ! command -v adb >/dev/null 2>&1; then
    record_fail "device run: adb is not on PATH"
else
    echo "== 7/7 device install and launch"
    serial="${VERIFY_DEVICE_SERIAL:-$(adb devices | awk 'NR > 1 && $2 == "device" { print $1; exit }')}"
    if [ -z "$serial" ]; then
        record_fail "device run: no adb device attached"
    else
        device_abi="$(adb -s "$serial" shell getprop ro.product.cpu.abi 2>/dev/null | tr -d '\r')"
        case "$device_abi" in
            arm64-v8a*) device_abi=arm64-v8a ;;
            x86_64*) device_abi=x86_64 ;;
            *) device_abi="" ;;
        esac
        if [ -z "$device_abi" ]; then
            record_fail "device run: unsupported device ABI"
        else
            # The debug APK renders on the lavapipe emulator: build-android-apk.sh
            # compiles wgpu-types without debug assertions, so wgpu does not enable
            # Vulkan debug utils (the emulator's vkSetDebugUtilsObjectNameEXT
            # SIGSEGVs). Prefer it over a release APK, whose signature can differ.
            dev_apk="$root/target/android/auuki/$device_abi/auuki-$device_abi.apk"
            if [ ! -f "$dev_apk" ]; then
                record_fail "device run: $dev_apk missing; build it with VERIFY_ABI=$device_abi"
            else
                # A previous build may be signed with a different debug key; a clean
                # install keeps VERIFY_DEVICE=1 deterministic.
                adb -s "$serial" uninstall dev.rune.hello >/dev/null 2>&1 || true
                if adb -s "$serial" install -r "$dev_apk" >/dev/null 2>&1; then
                    # Grant the runtime permissions the service needs, so the
                    # transparent permission activity does not cover the Home screen.
                    for permission in ACCESS_FINE_LOCATION BLUETOOTH_SCAN BLUETOOTH_CONNECT POST_NOTIFICATIONS; do
                        adb -s "$serial" shell pm grant dev.rune.hello "android.permission.$permission" >/dev/null 2>&1 || true
                    done
                    adb -s "$serial" logcat -c 2>/dev/null || true
                    adb -s "$serial" shell am force-stop dev.rune.hello 2>/dev/null || true
                    adb -s "$serial" shell am start -W -n dev.rune.hello/dev.rune.RuneActivity >/dev/null 2>&1 || true
                    sleep 10
                    # An empty match is the success case; pipefail would otherwise
                    # abort the script on the grep that finds nothing.
                    pid="$(adb -s "$serial" shell pidof dev.rune.hello 2>/dev/null | tr -d '\r' || true)"
                    resumed="$(adb -s "$serial" shell dumpsys activity activities 2>/dev/null | grep -E 'topResumedActivity|mResumedActivity' | head -n 1 || true)"
                    rune_log="$(adb -s "$serial" logcat -d -t 400 2>/dev/null | grep -E 'Rune.*surface attach failed|Fatal signal|FATAL EXCEPTION' | tail -n 3 || true)"
                    screen_ok=0
                    for _ in 1 2 3 4 5; do
                        adb -s "$serial" exec-out screencap -p > "$snap_dir/android-$device_abi.png" 2>/dev/null || true
                        if python3 "$root/scripts/check_screen_not_black.py" "$snap_dir/android-$device_abi.png" >/dev/null 2>&1; then
                            screen_ok=1
                            break
                        fi
                        sleep 3
                    done
                    if [ -n "$pid" ] && printf '%s' "$resumed" | grep -q "dev.rune.hello" && [ -z "$rune_log" ] && [ "$screen_ok" = "1" ]; then
                        record_pass "device run ($serial, $device_abi): installed, launched, resumed, no GPU error, non-black screen"
                        fit_device_check "$serial"
                    else
                        record_fail "device run ($serial, $device_abi): process=${pid:-<none>} resumed=$resumed screen=${screen_ok}"
                        if [ -n "$rune_log" ]; then
                            printf '%s\n' "$rune_log" >&2
                        fi
                        if [ "$screen_ok" != "1" ] && [ -f "$snap_dir/android-$device_abi.png" ]; then
                            python3 "$root/scripts/check_screen_not_black.py" "$snap_dir/android-$device_abi.png" >&2 || true
                        fi
                    fi
                else
                    record_fail "device run: adb install failed for $dev_apk"
                fi
            fi
        fi
    fi
fi

# --- summary ----------------------------------------------------------------
echo
echo "== summary"
for line in "${results[@]}"; do
    echo "   $line"
done
echo "   passed=$pass failed=$fail skipped=$skip"

if [ "$fail" -ne 0 ]; then
    echo "RESULT: FAILED ($fail step(s))" >&2
    exit 1
fi
echo "RESULT: OK"
