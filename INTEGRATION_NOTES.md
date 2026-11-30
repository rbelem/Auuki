# Integration notes (after merging impl-service, impl-domain, impl-ui)

> **Status:** the dated sections are history: what was verified at the time, not
> a current claim. Current facts: `auuki-protocol` is the single wire crate and
> both `auuki-service` and `auuki-ui` depend on it; the service writes a FIT file
> at ride stop when `AUUKI_FIT_PATH` is set, and the Kotlin host exports it since
> commit 658cb50 (ticket #4). Rune is pinned to rev
> `a781228377ff30e0335d26a5ed57d6c16e78d3c0` in the workspace `Cargo.toml`;
> `scripts/check_rune_pins.py` checks every pin.

## Verified in the unified workspace (historical evidence)

- Formal: session.qnt and service_split.qnt pass (see formalism/README.md).
- `cargo test -p auuki-service`: 10 passed.
- `cargo test -p auuki-domain`: 6 passed (3 ZWO behavior, 1 error, 2 physics).
- `./scripts/check_all.sh`: exit 0. Layers, 600-line cap, state-machine string guard.
- `cargo check -p auuki-service -p auuki-domain --all-targets`: clean.
- `cargo check -p auuki-ui --all-targets`: clean in the unified workspace (1m39s).
- `scripts/check_rune_pins.py`: Rune pins agree.
- Rune pin: `scripts/check_rune_pins.py` passes; rev a781228377ff30e0335d26a5ed57d6c16e78d3c0.

## Deliberate TODOs and risks

1. ~~**Two protocol definitions not yet reconciled.**~~ RESOLVED (commit c55afad):
   `auuki-protocol` is the single wire crate; `auuki-service` and `auuki-ui` both
   depend on it, so there is one definition and no drift.
2. ~~**UI cannot build inside devbox as configured.**~~ RESOLVED: libxkbcommon, wayland, vulkan-loader and mesa are pinned in devbox.json; `devbox run test:rust` passes (commit b0e58f2). Rune needs libxkbcommon,
   wayland, a Vulkan loader and a software driver (lavapipe on this machine).
   The UI agent built with the host rustup toolchain plus Nix store libs and
   documented exact flags in `ui/README.md`. Add these packages to devbox.json
   when a reproducible headless GPU CI path is required.
3. ~~**UI outbox is not drained.**~~ RESOLVED: `ui/src/transport.rs` drains it over loopback; a real-service handshake test proves Attach → StartRecording → Tick reaches the view (commit eb88457).
4. ~~**Golden element trees are not committed.**~~ RESOLVED: `ui/snapshots/` goldens with `scripts/check_ui_golden.py` in `check_all.sh` (commit b0e58f2). Four scenes render PNG + tree
   into ignored `target/snap`.
5. ~~**Service snapshot is written but not restored on startup.**~~ RESOLVED:
   `service/src/restore.rs` decodes `AUUKI_STATE_PATH` and pauses any live
   recording (watch.js `restoreWorkout`), keeping the workout and interval
   index. Malformed, illegal or stopped snapshots are discarded, so startup
   always succeeds. Android sets the path under its private files dir.
6. ~~**Physics methods virtualSpeedCF / trainerSpeed are not ported.**~~ RESOLVED: both ported with 7 behavior tests (commit 6f0c17a). Ride
   simulation needs them before cutover.
7. **Guardrail false positive fixed:** `#[serde(rename = "started")]` is a
   boundary translation and is now exempt in check_state_machines.sh.
8. **Formal model corrections:** three mismatches found by the service agent
   were fixed in formalism/session.qnt (commit 83f5ca5): WDone guard direction,
   auto-pause target state, and the duplicate-start invariant wording.

## Principle notes

The integration kept work isolated in three worktrees (Separate Before
Serializing Shared State), then merged in dependency order service → domain →
UI. The two add/add conflicts were Cargo.toml and Cargo.lock, resolved by making
one workspace and regenerating the lock from the pinned manifests.

## Final state (2026-11-29) — historical evidence

All five workstreams integrated and verified:

- `auuki-protocol`: one wire definition; service and UI cannot drift.
- `auuki-service`: pure session reducer, 1s clock, loopback RPC, foreground-service entry.
- `auuki-ui`: three original-matching screens, pure tab reducer, live transport; safe-area fix.
- `auuki-ble`: FTMS/FEC/CPS codecs with golden frames; 4 zero-power samples drive auto-pause through the real reducer.
- `auuki-fit`: typed writer, lap/event segmentation, 7 mutation-checked historical bug invariants.
- `auuki-domain`: full physics including virtualSpeedCF/trainerSpeed.

Verification: `cargo check --workspace --all-targets` clean; all workspace tests
pass; `scripts/verify-android-ui.sh` 12 pass / 0 fail; `scripts/check_all.sh`
exit 0; Quint sampled and Apalache bounded (10 steps) both report no
violations. The Kotlin host compiles against `android-35/android.jar`. A real
`auuki-service` killed mid-ride restarts with `recording=paused` and
`workout=started`.

Remaining open risks: BLE radio not tested against real hardware; emulator
rendering needs a lavapipe/release build. The API 33+ notification permission is
requested by `AuukiPermissionActivity`, and loopback now requires a per-process token
(`service/src/auth.rs`); neither has been exercised on a physical API 33+
device yet. The physical phone rendered the earlier APK correctly; the newest APK was validated on an emulated device whose GPU cannot render Rune's debug build.

## Second integration pass (2026-11-29 evening) — historical evidence

Closed the remaining ride blockers:

- `auuki-protocol`: `Metrics` sample and `Devices`/device commands; single wire definition.
- `auuki-service`: live metrics in snapshots, radio scan and connect, FIT file written at ride stop when `AUUKI_FIT_PATH` is set, paused snapshot restore, authenticated loopback. Reconnect with bounded backoff applies to the trainer channel only; a role link that drops is not retried (`service/src/radio/sensor.rs`).
- `auuki-ui`: Home tiles render live metrics when attached, `--` when unknown.
- `auuki-android`: runtime `POST_NOTIFICATIONS` permission activity; service starts after grant.
- Refactored `service.rs` into `net.rs` and `state.rs` to stay under the 600-line guardrail.

FIT scope of this pass: the standalone service and the tests wrote FIT at ride
stop. The Android host did not export `AUUKI_FIT_PATH` until commit 658cb50
(ticket #4), so on-device rides from this pass left no FIT file.

Verification at the time: `cargo check --workspace --all-targets` clean; all workspace tests pass; `scripts/verify-android-ui.sh` 12 pass / 0 fail; `scripts/check_all.sh` exit 0. On emulator-5554 after granting POST_NOTIFICATIONS: `AuukiService` isForeground=true and Rune ticks every second with subscribers=0.

## Cloud-sync wiring (ticket #17), 2026-11-30

The sync shell from #11 now runs inside the real service and is reachable from the UI.

- auuki-protocol carries ServiceEventBody::Sync(SyncSnapshot) and Command::Sync with connect,
  disconnect and the Strava redirect. The UI stores the snapshot and the Settings screen
  shows both services and sends the matching command.
- auuki-service always starts a sync worker, with credentials under AUUKI_CREDENTIALS_DIR
  or the per-user data directory. The worker owns
  SyncShell<TlsTransport, FileCredentialStore, SystemBrowser, ThreadSleeper>, restores stored
  bundles at startup and reports every state change to the core, which broadcasts it. The
  core never does sync I/O; upload polling and backoff sleep on the worker.
- TlsTransport uses ureq with rustls and the webpki roots. The HttpTransport trait is
  unchanged, so every provider test still replays recorded fixtures with no network.
- A finished FIT write hands its path to the worker, which uploads it to every connected
  service. The worker rereads the file at upload time (the dbe6bc8 race fix).
- Strava authorization opens the platform browser and returns through a loopback callback
  (http://127.0.0.1:<port>/oauth/strava, default port 41874). The callback feeds the code and
  state to the shell, which checks the state before any token request. A cancelled
  authorization is reset so the next connect starts fresh.

Configuration:

| Variable | Meaning |
|---|---|
| AUUKI_CREDENTIALS_DIR | Protected credential directory. Defaults to $XDG_DATA_HOME/auuki/credentials (or ~/.local/share/auuki/credentials). Android uses filesDir/credentials. |
| AUUKI_STRAVA_CLIENT_ID / AUUKI_STRAVA_CLIENT_SECRET | Strava app registration. Both are required for Strava. |
| AUUKI_STRAVA_REDIRECT_URI | Overrides the loopback redirect. Must match the Strava app registration exactly. |
| AUUKI_OAUTH_PORT | Loopback callback port (default 41874). |

Host steps that cannot be unit-tested here:

1. **Strava app registration.** Register the redirect URI above (or set the override) in the
   Strava developer console. No CI run has real Strava credentials.
2. **Browser spawn.** SystemBrowser runs xdg-open / open / cmd start / am start. The chosen
   command is unit-tested; an actual browser opening is a device check.
3. **Android credentials.** AuukiService sets AUUKI_CREDENTIALS_DIR under filesDir. The client
   id and secret must be supplied by the host (for example from a private build resource)
   before the library starts; they are not committed. Keep the credentials directory out of
   Android auto-backup.
4. **On-device redirect.** A physical or emulated browser must reach the app's loopback port.
   That is the same path the UI already uses for RPC.

Credential storage: app-private 0600 files behind CredentialStore, documented in
docs/adr/0003-protected-credential-storage.md. The redaction tests remain the guard that no
token reaches a log, the wire snapshot or the UI.

Verification for this pass: workspace tests (all targets), fmt, clippy -D warnings,
scripts/check_all.sh (including the updated Settings golden) and devbox run verify:formal.
