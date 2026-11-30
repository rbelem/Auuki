#!/usr/bin/env bash
# Start an x86_64 Android emulator with Mesa lavapipe as the guest Vulkan driver.
# Rune needs real compute limits (SwiftShader/gfxstream report 0). On a NixOS host
# the emulator also needs a chain of Nix-store libraries on LD_LIBRARY_PATH.
set -euo pipefail
EMU_DIR="${ANDROID_HOME:-$HOME/Android/Sdk}/emulator"
[ -d "$EMU_DIR" ] || { echo "Android emulator not found in $EMU_DIR" >&2; exit 1; }
LIBPATH="$EMU_DIR/lib64:$EMU_DIR/lib64/qt/lib:$EMU_DIR"
# Append directories for every library the emulator binary cannot otherwise resolve.
for round in $(seq 1 60); do
  missing=$(LD_LIBRARY_PATH="$LIBPATH" ldd "$EMU_DIR/qemu/linux-x86_64/qemu-system-x86_64" 2>/dev/null | awk '/not found/{print $1}' | sort -u)
  [ -z "$missing" ] && break
  changed=0
  for lib in $missing; do
    p=$(dirname "$(find /nix/store -maxdepth 5 -name "$lib" 2>/dev/null | head -1)" 2>/dev/null)
    if [ -n "$p" ] && [ "$p" != "." ]; then
      case ":$LIBPATH:" in *":$p:"*) ;; *) LIBPATH="$LIBPATH:$p"; changed=1;; esac
    fi
  done
  [ "$changed" -eq 0 ] && { echo "unresolved emulator libs: $missing" >&2; exit 1; }
done
export LD_LIBRARY_PATH="$LIBPATH${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export QT_QPA_PLATFORM=offscreen
cd "$EMU_DIR"
# Emulator 37 rejects a bare AVD name; it needs -avd <name>.
exec ./emulator -avd "${AVD_NAME:-medium_phone}" -no-audio -no-window -gpu lavapipe -no-snapshot-load "$@"
