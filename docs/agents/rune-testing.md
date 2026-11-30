# Rune UI testing: how anomaly does it, and what Auuki should adopt

Research date: 2026-11-30. Sources cloned read-only:

| Repo                      | Rev              | Clone                         |
| ------------------------- | ---------------- | ----------------------------- |
| `anomalyco/opencode-rune` | `0dd456c5`       | `ghq`                         |
| `anomalyco/hex`           | `921d05d0`       | `ghq`                         |
| `anomalyco/crypt` (Inbox) | `d512a217`       | `ghq`                         |
| `anomalyco/rune`          | `64e3882` (r575) | `/tmp/opencode/research/rune` |

The same toolkit, three opposite strategies.

## Three strategies

|                 | **opencode-rune**                                                               | **hex**                                                | **crypt / Inbox**                     |
| --------------- | ------------------------------------------------------------------------------- | ------------------------------------------------------ | ------------------------------------- |
| Automated tests | **none, by policy** (arch-check rule 7 rejects `#[test]`, `tests.rs`, `tests/`) | ~283 `#[test]` in `src/rune_ui`                        | 216 `#[test]` (logic) + `tools/tear`  |
| UI assertions   | none; human/agent reads `--tree`                                                | in-process `Runtime<Ui>` + `rt.elements()` + AccessKit | out-of-process JSON tree replay       |
| Pixels          | non-empty PNG smoke only                                                        | 232 tolerant goldens (12/255, <=0.2% bad)              | **no** pixel tests                    |
| Fixtures        | `fixture.json`, scenes, 111 stories                                             | `SCENES`, `Service::Fixture`                           | 119 scenes over the real `Event` enum |
| CI              | guardrails + package + smoke                                                    | fmt/clippy on PR; goldens on the Linux workflow        | check/clippy/full tests on 3 OSes     |

**hex tests the renderer and the pixels. crypt tests the state machine and the tree. opencode-rune tests neither and says so.**

## The shared evidence toolkit (Rune tooling)

All three rely on the same flags, which Auuki already uses in part:

| Flag                                     | What it does                                                                         |
| ---------------------------------------- | ------------------------------------------------------------------------------------ |
| `--snap <png>`                           | offscreen render with the real renderer on a virtual clock                           |
| `--tree <json>`                          | presentation + accessibility tree: `key/path/role/rect/label/text/name/value/action` |
| `--script <json>`                        | replay key/coordinate input                                                          |
| `--at <time>`                            | render at a fixed virtual clock instant                                              |
| `--settle`                               | advance the virtual clock until animations stop                                      |
| `--video`, `--trace`, `--crop`, `--html` | motion evidence and contact sheets                                                   |

Determinism rules that matter: `RUNE_SYSTEM_FONTS=off` for identical text metrics, a fixed `now`, and Mesa lavapipe (`VK_ICD_FILENAMES=.../lvp_icd.json`) for headless GPU.

## Patterns worth adopting in Auuki, in order

1. **Golden a projection, not the whole tree.** Snapshot `key/role/label/text/name/value/level` per element. Full documents churn on every Rune rev; a projection stays stable and still catches dead controls.
2. **Scene coverage gate.** Every scene in `SCENES` must have a golden. Auuki now goldens `home/settings/workouts/workouts_empty/editor` and `attached/paused/desynced/finished`.
3. **Tree health assertions.** Duplicate keys, empty `warnings`, visible nodes off-screen. This is how hex catches structural regressions without pixels.
4. **`--settle` + `RUNE_SYSTEM_FONTS=off`** on every snapshot run.
5. **`check_screen_not_black` on every snap**, not only Android. A blank render currently passes.
6. **Model-based replay over the ride state machine.** Port crypt's `tear` idea: replay `--script` recordings of start/pause/lap/stop/target changes and assert the tree at each step. Auuki has `--script` but no recorded sequences.
7. **Motion invariant.** No element may still request frames after settle (hex's `every_scene_stops_asking_for_frames`).
8. **Accessibility assertions on every action control.** The Home pager dots render as buttons with no accessible name today.
9. **Release gate on first run.** Run the onboarding/empty-state path headlessly in CI, as hex does.
10. **Debug/release parity** for any generated artifact (crypt's `--html-batch` byte-identical gate).

## What not to copy

- opencode-rune's zero-test policy: it depends on a human or agent eyeballing evidence and a large static guardrail suite; Auuki has a hardware/service boundary that benefits from assertions.
- Full-document pixel goldens across Rune revs: brittle. Prefer the projection.
- Pixel tests that run only on one OS in a non-PR workflow.

## Auuki gaps this audit exposed

- Every scene in `SCENES` (nine today, including `workouts_empty` and `editor`) commits both a
  full-tree golden and a projection golden (`ui/snapshots/<scene>.projection.json`). `attached`,
  `paused` and `desynced` must differ in the projection, so a state that stops drawing its
  difference fails the gate.
- The tree gate asserts duplicate keys, empty warnings, visible nodes outside the viewport
  without a scroll ancestor, an accessible name on every pressable or focusable control, and a
  click action on every interactive role.
- `check_screen_not_black` runs on every headless snapshot, not only in the Android device path.
- Still missing: a scripted press that drives a control through `--script` and asserts the
  resulting tree (SET dials, toggles), and recorded input replay over the ride state machine.

Full per-repo reports (repo map, excerpts, CI commands) were produced under `/tmp/opencode/rune-research/` and are intentionally not committed; this file is the durable summary.
