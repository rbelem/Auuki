# Running the Auuki Rune app on an Android emulator

Verified on an x86_64 API 36 AVD with `-gpu lavapipe` and a **release** cdylib.

## Why the default setup fails

Two independent problems, both outside our UI code:

1. **Debug builds crash the guest Vulkan driver.** Rune creates its wgpu instance
   with `InstanceFlags::DEBUG` in debug builds; wgpu-hal then calls
   `vkSetDebugUtilsObjectNameEXT` for every texture. The emulator's
   `vulkan.ranchu.so` dereferences null in that function and the app crashes
   inside `AndroidSurface::new_renderer`. A release build leaves DEBUG off and
   avoids the call entirely.
2. **SwiftShader/gfxstream report zero compute limits.** Rune requests
   `max_compute_workgroups_per_dimension = 65535`; the emulator's default
   Vulkan/GLES adapter reports `0`, so device creation fails with
   `no GPU device: Limit 'max_compute_workgroups_per_dimension' value 65535 is better than allowed 0`
   and the SurfaceView stays black. Mesa lavapipe reports real limits.

Neither `-feature -Vulkan`, `-gpu swiftshader`, nor changing system images fixes both.

## Working commands

```sh
# 1. Start the emulator with lavapipe (resolves Nix library paths dynamically).
scripts/start-emulator-lavapipe.sh &

# 2. Build a release cdylib and package it into a signed APK.
export ANDROID_HOME="$HOME/Android/Sdk" ANDROID_NDK_LATEST_HOME="$HOME/Android/Sdk/ndk/27.2.12479018"
scripts/make-release-apk.sh x86_64

# 3. Install and launch.
adb -s emulator-5556 install -r target/android/auuki/x86_64/release-apk/auuki-release-x86_64.apk
adb -s emulator-5556 shell am start -n dev.rune.hello/dev.rune.RuneActivity
```

## Debug signing key

The build scripts sign with a debug key at `~/.android/auuki-debug.keystore`
(override with `AUUKI_DEBUG_KEYSTORE`). It lives outside `target/`, so it
survives a build or `cargo clean`, and repeated builds keep the same signing
identity. That is what makes `adb install -r` succeed over an earlier install;
a fresh key per build caused `INSTALL_FAILED_UPDATE_INCOMPATIBLE`.

The key is created only when absent and is never committed. If it becomes
corrupt, the build stops with a message; move it aside and rebuild:

```sh
mv ~/.android/auuki-debug.keystore ~/.android/auuki-debug.keystore.bak
```

The next build generates a fresh key. An APK already installed under the old
key must be uninstalled first, because Android refuses an update signed by a
different key.

On-device screenshots of all three tabs are in `target/snap/device/`.

The default headless verification (`scripts/verify-android-ui.sh`) remains the
portable check: it renders each screen through Rune `--snap`/`--tree` with
lavapipe on the host and needs no emulator. Set `VERIFY_DEVICE=1` only after
following the steps above; with a debug APK or a non-lavapipe emulator that step
is expected to fail for the reasons documented here.
