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

1. **Two protocol definitions are not yet reconciled.** `service/src/rpc.rs` has
   `Command`, `ServiceEvent`, `RpcError`. `ui/src/protocol.rs` has `UiCommand`,
   `UiEvent`, seq-wrapped `ServiceEvent`, `SessionSnapshot`, `SessionCommand`.
   They have different shapes. Merging them is a wire-protocol design decision,
   not a mechanical edit. Do not pretend they are the same type. Next step:
   extract a `protocol/` crate with one definition and migrate both callers in
   one wave (Migrate Callers Then Delete Legacy APIs).
2. **UI cannot build inside devbox as configured.** Rune needs libxkbcommon,
   wayland, a Vulkan loader and a software driver (lavapipe on this machine).
   The UI agent built with the host rustup toolchain plus Nix store libs and
   documented exact flags in `ui/README.md`. Add these packages to devbox.json
   when a reproducible headless GPU CI path is required.
3. **UI outbox is not drained.** `State::send` queues `UiCommand` values but no
   RPC client exists yet. The snapshot path is real; the command path is a TODO.
4. **Golden element trees are not committed.** Four scenes render PNG + tree
   into ignored `target/snap`. Commit one tree per screen and diff in CI.
5. **Service snapshot is written but not restored on startup.** Crash-recovery
   policy (restore then pause, as watch.js does) is unresolved.
6. **Physics methods virtualSpeedCF / trainerSpeed are not ported.** Ride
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
