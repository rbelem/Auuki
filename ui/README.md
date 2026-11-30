# `auuki-ui`

Auuki's view layer: a [Rune](https://github.com/anomalyco/rune) app that draws what
`auuki-service` reports and sends it typed commands. It owns no session state, no clock and no
recording. Kill it at any frame and the service keeps running (`MIGRATION_ANALYSIS.md` §1).

The visible app is three screens that match the mobile web app at auuki.com: **Home**,
**Settings** and **Workouts**. Which one is showing is the only view-local state machine:
`Screen` in `src/lib.rs` plus the pure `tab_transition` reducer.

## Layout

| File               | Holds                                                                                                      |
| ------------------ | ---------------------------------------------------------------------------------------------------------- |
| `src/lib.rs`       | `State`, the `Screen` state machine and `tab_transition`, `view` dispatch, scenes                          |
| `src/home.rs`      | Home: truthful connection header and status strip, ten metric tiles, graphs, mode selector, target stepper |
| `src/settings.rs`  | Settings: editable FTP/weight dials, units/theme/volume/auto controls                                      |
| `src/devices.rs`   | Live device cards, scan results and the role chooser                                                       |
| `src/workouts.rs`  | Workouts: page tabs, planned/activities/library sections, workout rows                                     |
| `src/chart.rs`     | The Dijon workout chart, transcribed from the live web app's DOM                                           |
| `src/design.rs`    | Palette and type scale copied from `src/css/flux.css`                                                      |
| `src/icons.rs`     | Icon catalogue copied from `src/index.html`'s SVG sprite                                                   |
| `src/widgets.rs`   | Fixed bottom bar (play, Stop with confirmation, Save), page tabs, connection switches, radios and toggles  |
| `src/export.rs`    | Copies the finished FIT to the host's save dialog; never renders or logs its path                          |
| `src/transport.rs` | Length-prefixed JSON over loopback: reader thread, `Waker` wakeups, `RpcError`                             |
| `src/tests.rs`     | Unit tests, socket round trips and one live handshake with the real service                                |

The wire types live in the `protocol/` crate, shared with `auuki-service`. `lib.rs` re-exports
the crate as `auuki_ui::protocol`; change the protocol there, never in a copy here.

## Talking to the service

`State` owns a `Transport` and nothing authoritative. Each frame, `poll` (`State::pump`) does
three things in order:

1. Drain the reader thread into `State::apply`. Errors and gaps set `needs_resync`; a stale
   event is dropped, never replayed.
2. If `needs_resync`, send `Command::Resync`. After a disconnect the sequence is forgotten and
   the next connection resyncs, so a restarted service that numbers from one again is fine.
3. Send the outbox, oldest first. Button handlers only ever push into it.

A failed connection is a normal state: `attached` is false, the view keeps drawing its
defaults, and a retry is scheduled one second later. On Android the service runs in the same
app process, so loopback is the whole bridge; on desktop run `auuki-service` beside the UI.

Headless renders (`--snap`, `--tree`, `--script`) skip the transport, so a snapshot never
depends on a service being up.

## The Rune pin

Rune is pre-release and its API moves. This workspace pins one `dev` revision and does not
follow `dev`:

- `Cargo.toml` → `[workspace.dependencies] rune` and every line of `[patch.crates-io]`.
- Current pin: `a781228377ff30e0335d26a5ed57d6c16e78d3c0`.

Cargo does not inherit `[patch.crates-io]` from a dependency, so all Rune lines must name the
same URL **and** the same `rev`. A mismatch builds a second copy of Rune whose types do not
match the first.

### Bumping Rune

1. Pick a `dev` rev: `git ls-remote https://github.com/anomalyco/rune refs/heads/dev`.
2. Read Rune's root `Cargo.toml` at that rev and update `rune` **and** the patch list to match
   it exactly (additions and removals).
3. Check the pins offline, before committing:

   ```sh
   git -C path/to/rune show <rev>:Cargo.toml > rune-Cargo.toml
   python3 scripts/check_rune_pins.py --rune-manifest rune-Cargo.toml
   ```

   `scripts/check_rune_pins.py` is Rune's own script, copied verbatim at the pinned rev. It
   verifies one URL and rev on every Rune line, that the patch list matches Rune's, and that
   `Cargo.lock` resolves every Rune source to one commit.

4. Run a build so `Cargo.lock` moves to the new rev, and watch for
   `Patch ... was not used in the crate graph` warnings. Each one is a wrong URL, a wrong rev,
   or a patch Rune no longer needs.

## Headless snapshots

`--snap`, `--tree`, `--script` and `--scene` are Rune's own flags. `rune::run` parses them
before the app starts a window, so this crate adds no CLI of its own. Debug builds always parse
them; release builds need the `tooling` feature, which `Cargo.toml` enables.

One frame to PNG plus the element tree, one command per screen:

```sh
mkdir -p target/snap
cargo run -p auuki-ui -- --snap target/snap/home.png --tree target/snap/home.json --scene home --size 420x900 --scale 1
cargo run -p auuki-ui -- --snap target/snap/settings.png --tree target/snap/settings.json --scene settings --size 420x900 --scale 1
cargo run -p auuki-ui -- --snap target/snap/workouts.png --tree target/snap/workouts.json --scene workouts --size 420x900 --scale 1
```

The protocol scenes still exercise the subscribe path: `--scene attached`, `--scene paused`,
`--scene finished`, `--scene desynced`. `attached` and `paused` draw the Stop control;
`finished` draws the Save control and proves the private activity path is never rendered.

Useful flags: `--size 420x900`, `--scale 1` (default follows the host display, so a scale-2
machine writes 840x1800), `--settle` (run pending layout passes first), `--at 0.5` (virtual
time), `--theme light`.

The tree JSON is the assertion surface: keys (`tab-home`, `tab-settings`, `tab-workouts`,
`mode-erg`, `target-value`, `watch-start`, `ride-stop`, `ride-stop-confirm`,
`ride-stop-cancel`, `save-fit`, `save-status`, `workout-options`, ...), roles, labels and
laid-out rects. A regressed view changes that file.

## Golden element trees

Seven trees are committed: the three screens plus the ride-control and connection-state scenes.

```
ui/snapshots/home.json
ui/snapshots/settings.json
ui/snapshots/workouts.json
ui/snapshots/attached.json
ui/snapshots/paused.json
ui/snapshots/desynced.json
ui/snapshots/finished.json
```

`scripts/check_ui_golden.py` renders every scene at 420×900 and diffs the new tree against
its golden. It ignores geometry (`rect`, `bounds`) and run clocks (`t`, `anim_t`,
`animating`, `loopPhase`, `time_scale`). Labels, keys, roles and styling must match.

Each scene also commits a projection golden, `ui/snapshots/<scene>.projection.json`, which
keeps only `key`, `role`, `label`, `text`, `name`, `value`, `actions` and `states`. The
projection is the stable assertion surface: the full tree is free to grow a wrapper or move a
node, while a lost label, a renamed key or an unplugged control still fails. The check also
fails a duplicate key, a tree warning, a pressable control with no accessible name or no click
action, a visible node parked outside the viewport without a scroll ancestor, and a blank PNG.
`attached`, `paused` and `desynced` must differ in their projections, so a state that stops
drawing its difference is caught.

```sh
devbox run check:ui                       # render and compare all three
python3 scripts/check_ui_golden.py --screen home
python3 scripts/check_ui_golden.py --no-render   # compare existing target/snap trees
```

After a deliberate visual change, review the diff and bless it with
`python3 scripts/check_ui_golden.py --update`, then commit the changed goldens.
`scripts/check_all.sh` runs the same check.

Protocol logic is tested without a GPU:

```sh
cargo test -p auuki-ui
```

That also covers the tab state machine: a new tab emits one `TabEffect::Show`, the current tab
emits none, and `select_tab` applies the result to `State`.

## Keyboard shortcuts

The window key handler is `ui/src/keys.rs`, installed through `AppSpec::on_key`. It matches
the PWA's ride controls and calls the same functions the buttons call:

| Key       | Action                                              |
| --------- | --------------------------------------------------- |
| Up        | Increase the active target (starts ERG at 180 W)    |
| Down      | Decrease the active target                          |
| E         | ERG mode, restoring the last ERG target             |
| R         | Resistance mode, restoring the last level           |
| S         | Slope mode, restoring the last grade                |
| Space     | Start, pause or resume the recording                |
| L         | Mark a lap                                          |

Rune routes a key to the focused control first, then to the window handler, so a focused text
field keeps its letters, arrows and Space and no shortcut fires while the rider is typing. A
modified key is never a ride shortcut. The mode keys obey the same lock as the mode cells.

## Screen awake

While a recording is started or paused, the Android host holds
`WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON` on the visible activity. The Rust core
publishes its recording state through an observer (`service/src/service.rs`), the
`auuki-android` host mirrors it in an atomic exposed over JNI, and `AuukiApplication` applies
the flag on resume and clears it on pause or stop. The desktop build has no host idle-inhibit
API in the pinned Rune, so it degrades to normal platform behaviour.

## Platform notes

- Linux build-time packages: `libxkbcommon-dev` and `libwayland-dev` (Debian/Ubuntu names).
  Windowed runs also need `libxkbcommon-x11`; headless `--snap` runs need neither a display
  nor that library.
- A machine with no GPU needs a software Vulkan driver (mesa's `lavapipe`). Without one the
  process exits before rendering with
  `no GPU adapter: No suitable graphics adapter found ... vulkan drivers/libraries could not be loaded`:
  ```sh
  export VK_ICD_FILENAMES=/path/to/lvp_icd.x86_64.json   # lavapipe's ICD manifest
  ```
  and the loader itself (`libvulkan.so.1`) needs to be on `LD_LIBRARY_PATH`.
- `devbox.json` ships `libxkbcommon`, `wayland`, `vulkan-loader` and `mesa` (lavapipe), and
  its init hook exports `LD_LIBRARY_PATH` and `VK_ICD_FILENAMES` from the devbox profile.
  `devbox run rune:snapshot`, `devbox run check:ui` and `devbox run test:rust` therefore link
  and render headlessly with no manual Nix flags.
- Android: Rune documents a Kotlin host (`RuneActivity`/`RuneView`, JNI over `ANativeWindow`)
  in the Rune repo's `dev/ANDROID.md`, and ships `examples/android-hello`. `android/src/lib.rs`
  launches the same `State` + `view` at 420×900 and `rune::android_main!` wires the entry point.

## Verified on this machine

Linux, x86_64, rustc 1.99, no GPU:

```sh
cargo test -p auuki-ui                      # 14 passed, including one live service handshake
cargo check -p auuki-ui -p auuki-android --all-targets   # clean
cargo run -p auuki-ui -- --snap target/snap/home.png \
    --tree target/snap/home.json --scene home --size 420x900 --scale 1
# rune: 1 frames at 60 fps, layout nodes 174, glyphs 185
```

The UI targets need a linker path for `libxkbcommon` and `libwayland`; the devbox profile does
not carry them, so pass `LIBRARY_PATH` (Nix store) as `scripts/verify-android-ui.sh` does.

All three scenes write a PNG and a tree, and the label check passes for each. The rendered
Home, Settings and Workouts screens match the live auuki.com mobile captures at 420×900, with
two deliberate differences: metrics the protocol does not carry show `--` while attached to a
service (the sample values remain for the detached view), and the type face is Rune's bundled
Inter because the web app's Roboto is not bundled here.

## Platform notes

- Linux build-time packages: `libxkbcommon-dev` and `libwayland-dev` (Debian/Ubuntu names).
  Windowed runs also need `libxkbcommon-x11`; headless `--snap` runs need neither a display
  nor that library.
- A machine with no GPU needs a software Vulkan driver (mesa's `lavapipe`). Without one the
  process exits before rendering with
  `no GPU adapter: No suitable graphics adapter found ... vulkan drivers/libraries could not be loaded`:
  ```sh
  export VK_ICD_FILENAMES=/path/to/lvp_icd.x86_64.json   # lavapipe's ICD manifest
  ```
  and the loader itself (`libvulkan.so.1`) needs to be on `LD_LIBRARY_PATH`.
- The `devbox` package set in the repo root does not yet ship `libxkbcommon`, `wayland` or a
  Vulkan loader, so `devbox run rune:snapshot` fails at the link step there. Add them to
  `devbox.json` when the UI environment is next touched.
- Android: `dev.rune.AuukiService` owns the service in a `connectedDevice` foreground service
  and the UI attaches over loopback in the same process. `android/kotlin/` holds the two
  Kotlin files; `scripts/build-android-apk.sh` compiles them with Rune's host sources.

## Open risks

- The Rune API in `view` (token theme, `AppSpec`, `El` builders) is written against the pinned
  rev's `examples/hello/src/main.rs`. A bump may move it.
- The protocol has no field for power, cadence, speed, heart rate or distance, so those tiles
  show `--` on a live ride. Adding them to `SessionSnapshot` is the next protocol change.
- Loopback has no authentication: any app on an Android device can reach `127.0.0.1:41873` if
  it has the INTERNET permission. A token handshake or a Unix socket removes that.
- The service keeps its session in memory on Android; a process death loses an in-progress
  ride, and the snapshot file is written but never restored (`INTEGRATION_NOTES.md` #5).
- `AppSpec::families` names the bundled font; installed families only serve glyph fallback.
- The Kotlin service is compiled and packaged by the APK build, but no device or emulator run
  has confirmed the foreground notification and the JNI bridge on hardware yet.
