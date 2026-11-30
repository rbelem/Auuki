# Auuki native migration — analysis and plan

> **Status:** the design decisions below are current: the UI/service split, the
> state-machine table, the invariants, the deletion list and the guardrails.
> Anything counted, hashed or dated (models checked, commit hashes quoted for
> historical bugs, test counts) is evidence from when it was gathered, not a live
> claim.

## 1. Summary: risks, opportunities, toolkit, split

**Risks**
1. **No type system today.** The app is vanilla JS ES modules (not TypeScript). Types must be reconstructed. ~42.7k lines of JS/CSS/HTML and a 200+ event-name string bus (`xf`, built on `window.dispatchEvent`).
2. **Hardware APIs do not port.** Web Bluetooth, Web Serial/USB, Wake Lock, Web Worker and IndexedDB need native Rust replacements.
3. **Background work dies with the page.** The 1s worker timer, 1s/3s PropInterval timers, 60s autosave, trainer-channel auto-reconnect and daily plan sync all need a persistent service. A role link that drops is not retried.

**Opportunities**
- The core domain is a handful of bounded state machines; Rust enums + pure transitions eliminate most of the 132 historical fix commits.
- FIT profile tables (~11k lines) are data, not logic.
- Headless-first validation replaces most of the 11k-line Jest suite.

**Toolkit: Rune (corrected after evidence).** Rune does run natively on Android: `dev/ANDROID.md` documents a Kotlin host (`RuneActivity`/`RuneView`), JNI bridge over `ANativeWindow`, Choreographer, surface lifecycle machine, insets, Back handling, clipboard, document pickers and `examples/android-hello`. The top-level README listing only macOS/Windows/Linux/iOS/web is stale. Rune fits the brief better than NSH: pure Rust, explicit state machines, first-class headless mode (PNG, element-tree dumps, scripted input), GPU performance. NSH is the fallback if Rune's Android path proves immature.

**UI/service split**
- `auuki-ui` (Rune): thin view layer, owns no critical state, killable at any time.
- `auuki-service` (pure Rust): owns session, the BLE radio (trainer channel and role links), FIT recording, autosave, cloud sync (planned) and the authoritative clock. Android foreground service / detached desktop process; an iOS background mode is unbuilt.
- Typed interface: length-prefixed JSON-RPC over a loopback socket. Android runs the same socket inside the app process (`android/src/service.rs`), not a bound-service message bridge; there is no iOS crate. Commands and events are shared Rust enums in `auuki-protocol` — no string bus.

## 2. Critical explicit state machines

Checked models: `formalism/session.qnt`, `formalism/service_split.qnt`.

| Machine | States | Key transitions | Forbidden combinations |
|---|---|---|---|
| Recording | Stopped \| Started \| Paused | start, pause, resume, stop | stop with started workout |
| Workout | WStopped \| WStarted \| WDone | start, done; new workout only after WDone with intervalIndex > 0 | restart while WStarted |
| Auto-start counter | 3 → 2 → 1 → 0 → -1 | 0 resets to 3; >40 decrements; 0 fires once then latches | refire after -1 |
| Auto-pause | 0..4 + latched flag | 4 zero-power samples pause; >40 resumes | Test workouts auto-pausing |
| BLE device | Disconnected \| Connecting \| Connected \| Disconnecting | connect, disconnect, dropout + auto-reconnect | double connect; reconnect after intentional disconnect |
| Control mode | Erg \| Sim \| Resistance \| VirtualGear | step picks mode by target precedence (slope > power) | slope target outside Sim |
| Upload status | None \| Loading \| Success \| Fail per service | re-read record from IDB before writing status | status from stale cached record |
| Planned sync | stale/fresh + one today-workout selected | daily pull; break after first today workout | multiple today workouts selected |

The BLE-device row covers two shapes. The trainer channel reconnects with bounded backoff after a dropout; a role link that drops goes to `Disconnected` and stays there, and the rider is told. An intentional disconnect is never retried for either. One pure reducer in `service/src/link.rs` owns both shapes (ADR-0004); the unused `auuki-ble::device` machine is deleted.

**Liveness:** for every reachable state with the service alive, a heartbeat step is enabled regardless of UI attachment — checked structurally in `service_split.qnt`.

**Historical bugs promoted to invariants:** commit 443c7f7 (Test workouts must not auto-pause), 1c89d44 (no duplicate workout start), ac0ec21 (done workout while recording is legal), dbe6bc8 (upload race — re-read before write), c0d1d4a (one today workout), ea21917 (no duplicate laps when skipping), e92f10f (reset dt when speed source changes).

## 3. Deletion list (target 55–65% reduction)

| Delete / replace | ~Lines | Justification |
|---|---:|---|
| `src/fit/profiles/*` generated tables | 11,000 | Pure data; regenerate or use a crate. |
| `src/views/*`, `src/index.html`, `src/css/flux.css` | 10,600 | Rune renders the thin UI layer. |
| `src/ant/*` | 3,000 | Web Serial/USB stack; experimental upstream, native rewrite needed. |
| `src/ble/*` parsers | 5,000 | Replace with typed Rust decoders for the needed protocols. |
| `src/functions.js` XF bus + debounce | 800 | Replaced by typed RPC. |
| `test/` Jest suite | 11,000 | Replaced by headless snapshots + Quint properties; keep golden protocol data. |
| `src/sw.js`, manifest, worker registration | 200 | No service worker in native. |
| `src/models/auth.js`, `views/auth-forms.js` action tables | 800 | Single AuthState enum + pure transition. |

Surviving core estimate: ~12–15k lines of Rust (session, FIT codec, ZWO parser, physics, API clients, service protocol).

**Guardrails**
1. `auuki-service` must not depend on `auuki-ui` (cargo check + script).
2. No source file > 600 lines (generated files excluded).
3. Every state machine is an enum plus pure `fn transition(state, event) -> (State, Vec<Effect>)`.
4. No string-literal status assignments outside the protocol module (CI grep).
5. `devbox run verify:formal` in CI; historically fixed bugs are Quint invariants.
6. Headless snapshot + element-tree assertion for every screen.

## 4. Implementation phases

1. Scaffold — **done**: workspace `Cargo.toml`, Rune pinned to rev
   `a781228377ff30e0335d26a5ed57d6c16e78d3c0`, `devbox.json` + verified formal models.
2. Service foundation — **done**: `auuki-service` has the SessionState enum, pure
   transitions, persistent timer, loopback RPC server and foreground-service entry points.
3. UI scaffold — **done**: `auuki-ui` Rune app on the pinned `dev` rev with
   `[patch.crates-io]` in the workspace `Cargo.toml`; headless snapshots from day one.
4. Feature slices — **done** for ZWO parser, workout progression, trainer control and
   FIT recording, each with a Quint property or headless snapshot. Cloud sync has a shell and
   production wiring (TLS, OAuth handoff, RPC snapshot, upload on stop); Strava download,
   Intervals.icu OAuth and the golden FIT comparison are still open.
5. Platform packaging — **partial**: Android runs on device via `scripts/android-run.sh`.
   iOS (Xcode) and desktop packaging are unbuilt.
6. Cutover — **not started**: keep the PWA until native passes the same behavioral scenarios.

## 5. TODOs / risks that cannot be proven here

- **iOS tooling:** Xcode/iOS SDK cannot come from devbox on Linux; macOS CI required.
- **Rune rev:** the workspace `Cargo.toml` pins rev `a781228377ff30e0335d26a5ed57d6c16e78d3c0` and mirrors the full `[patch.crates-io]` list. On every bump, run `scripts/check_rune_pins.py` before committing.
- **BLE on iOS:** Rune iOS support does not grant CoreBluetooth access; native bridge work remains.
- **ANT+:** no native ANT+ radio stack exists. `ble/src/fec` only encodes ANT+ FE-C pages tunnelled over the Garmin BLE GATT service; a real ANT+ transport remains a high porting risk.
- **Liveness proof:** structural "heartbeat enabled" is not a temporal proof under unfair scheduling; run `quint verify` (Apalache) once models stabilize.
