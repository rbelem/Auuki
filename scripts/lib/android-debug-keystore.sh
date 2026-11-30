#!/usr/bin/env bash
# Stable Android debug signing identity.
#
# The build scripts wiped their output directory (which held debug.keystore) on
# every run, so each APK got a fresh key and `adb install -r` failed with
# INSTALL_FAILED_UPDATE_INCOMPATIBLE. A keystore now lives outside every build
# directory, is created only when absent, and is never deleted by a build.
#
# Recovery from a stale or corrupt keystore is explicit: move it aside and
# rebuild. This function refuses to continue with a keystore it cannot read.

# Default path for the Auuki debug key, overridable with AUUKI_DEBUG_KEYSTORE.
auuki_debug_keystore_path() {
    printf '%s' "${AUUKI_DEBUG_KEYSTORE:-$HOME/.android/auuki-debug.keystore}"
}

# ensure_android_debug_keystore <keystore> <dname> [legacy-keystore]
# Creates the keystore when missing, adopting <legacy-keystore> when present so
# an APK already installed from the old per-build layout keeps updating in
# place. Returns non-zero, with a recovery hint, when the keystore is unusable.
ensure_android_debug_keystore() {
    local key="$1" dname="$2" legacy="${3:-}"
    if [ ! -f "$key" ]; then
        mkdir -p "$(dirname "$key")" || return 1
        if [ -n "$legacy" ] && [ -f "$legacy" ]; then
            cp "$legacy" "$key" || return 1
        elif ! keytool -genkeypair -noprompt -keystore "$key" \
            -storepass android -keypass android \
            -alias androiddebugkey -keyalg RSA -keysize 2048 -validity 10000 \
            -dname "$dname" >/dev/null 2>&1; then
            printf 'error: failed to create debug keystore at %s\n' "$key" >&2
            return 1
        fi
        chmod 600 "$key" || return 1
    fi
    if ! keytool -list -keystore "$key" -storepass android -alias androiddebugkey >/dev/null 2>&1; then
        printf 'error: debug keystore at %s is unreadable or has no androiddebugkey alias.\n' "$key" >&2
        printf 'Move it aside (mv "%s" "%s.bak") and rerun the build to generate a fresh one.\n' "$key" "$key" >&2
        return 1
    fi
}
