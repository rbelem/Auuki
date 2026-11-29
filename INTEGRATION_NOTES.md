# Integration notes (after merging impl-service, impl-domain, impl-ui)

## Verified in the unified workspace

- Formal: session.qnt and service_split.qnt pass (see formalism/README.md).
- `cargo test -p auuki-service`: 10 passed.
- `cargo test -p auuki-domain`: 6 passed (3 ZWO behavior, 1 error, 2 physics).
- `./scripts/check_all.sh`: exit 0. Layers, 600-line cap, state-machine string guard.
- `cargo check -p auuki-service -p auuki-domain --all-targets`: clean.
- `cargo check -p auuki-ui --all-targets`: clean in the unified workspace (1m39s).
- `scripts/check_rune_pins.py`: Rune pins agree.
- Rune pin: `scripts/check_rune_pins.py` passes; rev a781228377ff30e0335d26a5ed57d6c16e78d3c0.

## Deliberate TODOs and risks

1. ~~**Two protocol definitions are not yet reconciled.**~~ RESOLVED: `auuki-protocol` is the single wire crate; both service and UI use it (commit c55afad). `service/src/rpc.rs` has
   `Command`, `ServiceEvent`, `RpcError`. `ui/src/protocol.rs` has `UiCommand`,
   `UiEvent`, seq-wrapped `ServiceEvent`, `SessionSnapshot`, `SessionCommand`.
   They have different shapes. Merging them is a wire-protocol design decision,
   not a mechanical edit. Do not pretend they are the same type. Next step:
   extract a `protocol/` crate with one definition and migrate both callers in
   one wave (Migrate Callers Then Delete Legacy APIs).
2. ~~**UI cannot build inside devbox as configured.**~~ RESOLVED: libxkbcommon, wayland, vulkan-loader and mesa are pinned in devbox.json; `devbox run test:rust` passes (commit b0e58f2). Rune needs libxkbcommon,
   wayland, a Vulkan loader and a software driver (lavapipe on this machine).
   The UI agent built with the host rustup toolchain plus Nix store libs and
   documented exact flags in `ui/README.md`. Add these packages to devbox.json
   when a reproducible headless GPU CI path is required.
3. ~~**UI outbox is not drained.**~~ RESOLVED: `ui/src/transport.rs` drains it over loopback; a real-service handshake test proves Attach → StartRecording → Tick reaches the view (commit eb88457). `State::send` queues `UiCommand` values but no
   RPC client exists yet. The snapshot path is real; the command path is a TODO.
4. ~~**Golden element trees are not committed.**~~ RESOLVED: `ui/snapshots/` goldens with `scripts/check_ui_golden.py` in `check_all.sh` (commit b0e58f2). Four scenes render PNG + tree
   into ignored `target/snap`. Commit one tree per screen and diff in CI.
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

## Final state (2026-11-29)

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

Remaining open risks: BLE radio not tested against real hardware; the FIT recorder
is not yet wired into the service; emulator rendering needs a lavapipe/release
build. The API 33+ notification permission is requested by
`AuukiPermissionActivity`, and loopback now requires a per-process token
(`service/src/auth.rs`); neither has been exercised on a physical API 33+
device yet. The physical phone rendered the earlier APK correctly; the newest APK was validated on an emulated device whose GPU cannot render Rune's debug build.

## Second integration pass (2026-11-29 evening)

Closed the remaining ride blockers:

- `auuki-protocol`: `Metrics` sample and `Devices`/device commands; single wire definition.
- `auuki-service`: live metrics in snapshots, radio scan/connect/reconnect with bounded backoff, FIT file written at ride stop, paused snapshot restore, authenticated loopback.
- `auuki-ui`: Home tiles render live metrics when attached, `--` when unknown.
- `auuki-android`: runtime `POST_NOTIFICATIONS` permission activity; service starts after grant.
- Refactored `service.rs` into `net.rs` and `state.rs` to stay under the 600-line guardrail.

Verification: `cargo check --workspace --all-targets` clean; all workspace tests pass; `scripts/verify-android-ui.sh` 12 pass / 0 fail; `scripts/check_all.sh` exit 0. On emulator-5554 after granting POST_NOTIFICATIONS: `AuukiService` isForeground=true and Rune ticks every second with subscribers=0.
