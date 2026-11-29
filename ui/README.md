# `auuki-ui`

Auuki's view layer: a [Rune](https://github.com/anomalyco/rune) app that draws what
`auuki-service` reports and sends it typed commands. It owns no session state, no clock and no
recording. Kill it at any frame and the service keeps running (`MIGRATION_ANALYSIS.md` §1).

The visible app is three screens that match the mobile web app at auuki.com: **Home**,
**Settings** and **Workouts**. Which one is showing is the only view-local state machine:
`Screen` in `src/lib.rs` plus the pure `tab_transition` reducer.

## Layout

| File | Holds |
|---|---|
| `src/lib.rs` | `State`, the `Screen` state machine and `tab_transition`, `view` dispatch, scenes |
| `src/home.rs` | Home: connection header, ten metric tiles, instant/workout graphs, mode selector, target stepper |
| `src/settings.rs` | Settings: FTP/weight dials, unit switches, BLE device cards |
| `src/workouts.rs` | Workouts: page tabs, planned/activities/library sections, workout rows |
| `src/chart.rs` | The Dijon workout chart, transcribed from the live web app's DOM |
| `src/design.rs` | Palette and type scale copied from `src/css/flux.css` |
| `src/icons.rs` | Icon catalogue copied from `src/index.html`'s SVG sprite |
| `src/widgets.rs` | Fixed bottom bar, page tabs, connection switches, radios and toggles |
| `src/protocol.rs` | `UiCommand` / `UiEvent` / `ServiceEvent` and the session shapes they carry |

`protocol.rs` is a stand-in until the service crate exists. **TODO(integration):** move it to
a shared `auuki-protocol` crate when `auuki-service` joins the workspace, and change the
protocol there rather than editing a copy here.

There is no transport yet. Buttons push typed commands into `State::outbox`; nothing drains it.
Networking is deliberately absent from this scaffold.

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
`--scene desynced`.

Useful flags: `--size 420x900`, `--scale 1` (default follows the host display, so a scale-2
machine writes 840x1800), `--settle` (run pending layout passes first), `--at 0.5` (virtual
time), `--theme light`.

The tree JSON is the assertion surface: keys (`tab-home`, `tab-settings`, `tab-workouts`,
`mode-erg`, `target-value`, `watch-start`, `workout-options`, ...), roles, labels and
laid-out rects. A regressed view changes that file.

## Golden element trees

Three trees are committed, one per screen:

```
ui/snapshots/home.json
ui/snapshots/settings.json
ui/snapshots/workouts.json
```

`scripts/check_ui_golden.py` renders every scene at 420×900 and diffs the new tree against
its golden. It ignores geometry (`rect`, `bounds`) and run clocks (`t`, `anim_t`,
`animating`, `loopPhase`, `time_scale`). Labels, keys, roles and styling must match.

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

Linux, x86_64, rustc 1.97.1, no GPU:

```sh
cargo check -p auuki-ui --all-targets     # clean
cargo test -p auuki-ui                    # 9 passed
cargo run -p auuki-ui -- --snap target/snap/home.png \
    --tree target/snap/home.json --scene home --size 420x900 --scale 1
# rune: 1 frames at 60 fps, layout nodes 174, glyphs 188
```

All three scenes write a PNG and a tree. The rendered Home, Settings and Workouts screens match
the live auuki.com mobile captures at 420×900, with two deliberate differences: metrics show
realistic values instead of the web app's empty `--` placeholders, and the type face is Rune's
bundled Inter because the web app's Roboto is not bundled here.

## Open risks

- The Rune API in `view` (token theme, `AppSpec`, `El` builders) is written against the pinned
  rev's `examples/hello/src/main.rs`. A bump may move it.
- `protocol.rs` shapes were derived from `MIGRATION_ANALYSIS.md`, not from a service
  implementation. Expect one reconciliation pass when `auuki-service` lands.
- Rune's `AppSpec::families` names the bundled font; installed families only serve glyph
  fallback. Matching Roboto exactly would need the Roboto bytes added to `AppSpec::fonts`.
