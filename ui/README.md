# `auuki-ui`

Auuki's view layer: a [Rune](https://github.com/anomalyco/rune) app that draws what
`auuki-service` reports and sends it typed commands. It owns no session state, no clock and no
recording. Kill it at any frame and the service keeps running (`MIGRATION_ANALYSIS.md` §1).

## Layout

| File | Holds |
|---|---|
| `src/main.rs` | `State` (last snapshot, attach flag, outbox), `view`, button handlers |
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

One frame to PNG plus the element tree:

```sh
mkdir -p target/snap
cargo run -p auuki-ui -- --snap target/snap/ui.png --tree target/snap/ui.json
```

A populated state instead of the empty one:

```sh
cargo run -p auuki-ui -- --snap target/snap/attached.png --scene attached
cargo run -p auuki-ui -- --snap target/snap/paused.png --scene paused
cargo run -p auuki-ui -- --snap target/snap/desynced.png --scene desynced
```

Useful flags: `--size 420x560`, `--scale 1` (default follows the host display, so a
scale-2 machine writes 840x1120), `--settle` (run pending layout passes first), `--at 0.5`
(virtual time), `--theme light`.

The tree JSON is the assertion surface: keys (`record-start`, `device-connect`, `workout-start`,
...), roles, labels and laid-out rects. A regressed view changes that file.

Protocol logic is tested without a GPU:

```sh
cargo test -p auuki-ui
```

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
  and that path's `libvulkan_lvp.so` needs its own LLVM libraries on the loader's path.
- The `devbox` package set in the repo root does not yet ship `libxkbcommon`, `wayland` or a
  Vulkan loader, so `devbox run rune:snapshot` fails at the link step there. Add them to
  `devbox.json` when the UI environment is next touched.
- Android: Rune documents a Kotlin host (`RuneActivity`/`RuneView`, JNI over `ANativeWindow`)
  in the Rune repo's `dev/ANDROID.md`, and ships `examples/android-hello`. Not wired up here
  yet; `devbox.json` has the target list.

## Verified on this machine

Linux, x86_64, rustc 1.97.1, no GPU:

```sh
cargo check -p auuki-ui --all-targets     # clean
cargo test -p auuki-ui                    # 6 passed
cargo run -p auuki-ui -- --snap target/snap/attached.png \
    --tree target/snap/attached.json --scene attached
# rune: 1 frames at 60 fps, gpu init 561.8 ms, layout nodes 30, glyphs 147
```

All four scenes (default, `attached`, `paused`, `desynced`) wrote a PNG and a tree, and the
tree carried the expected keys (`record-start`/`record-pause`/`record-resume`,
`record-stop`, `workout-start`/`workout-finish`, `device-connect`/`device-disconnect`), roles,
labels and laid-out rects.

## Open risks

- The Rune API in `view` (token theme, `AppSpec`, `El` builders) is written against the pinned
  rev's `examples/hello/src/main.rs`. A bump may move it.
- `protocol.rs` shapes were derived from `MIGRATION_ANALYSIS.md`, not from a service
  implementation. Expect one reconciliation pass when `auuki-service` lands.
