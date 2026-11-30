#!/usr/bin/env python3
"""Render each UI scene headlessly and diff its element tree against a golden.

Nine scenes are covered: the three screens, the empty library and the editor,
plus attached, paused, desynced and finished, so the connection states and the
workout surface are asserted as well as the layouts. A golden tree is the full
Rune --tree dump committed under ui/snapshots/. The check asserts that a screen
still draws the same structure, labels, keys and non-geometry styling.
Two kinds of field are ignored on both sides:

  * geometry (rect, bounds) moves whenever the viewport or a measured run does
  * clocks (t, anim_t, animating, loopPhase, time_scale) are run-time state

Everything else must match exactly. Rendering uses cargo, so the run needs the
devbox shell (or another environment with libxkbcommon, wayland and a Vulkan
ICD). A mismatch prints a unified diff of the normalised JSON.

Usage:
    scripts/check_ui_golden.py                 # render every scene, compare
    scripts/check_ui_golden.py --no-render     # compare existing target/snap
    scripts/check_ui_golden.py --update        # bless current renders as golden
    scripts/check_ui_golden.py --screen home   # one scene
"""

from __future__ import annotations

import argparse
import difflib
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GOLDEN_DIR = ROOT / "ui" / "snapshots"
DEFAULT_SNAP_DIR = ROOT / "target" / "snap"
# Every scene: the three screens, the connection states, and the ride-control scenes.
# `attached` and `paused` pin the Stop control's accessible name; `finished` pins the
# Save control and proves the private activity path is never rendered; `desynced` pins
# the resync banner.
SCREENS = (
    "home",
    "settings",
    "workouts",
    "workouts_empty",
    "editor",
    "attached",
    "paused",
    "desynced",
    "finished",
)

# Accessible names each scene must expose, and names it must not. The golden diff already
# catches a changed label; these make the action controls' presence explicit.
PRESENT = {
    "workouts": ("Dijon", "IMPORT", "Start workout", "Edit workout"),
    "workouts_empty": ("NO WORKOUTS", "Import a ZWO file"),
    "editor": ("Save workout", "Add interval", "New workout"),
    "attached": ("Pause", "Stop ride", "Previous interval", "Mark lap"),
    "paused": ("Resume", "Stop ride"),
    "finished": ("Start", "Save FIT"),
    "desynced": ("OUT OF SYNC", "Retry connection"),
}
ABSENT = {
    "home": ("Stop ride", "Save FIT"),
    "workouts": ("NO WORKOUTS",),
    "workouts_empty": ("Dijon",),
    "finished": ("Stop ride", "auuki-activity.fit", "/data/user"),
}

# Fields that legitimately change between machines or viewport sizes.
IGNORED_KEYS = {
    "rect",
    "bounds",
    "t",
    "anim_t",
    "animating",
    "loopPhase",
    "time_scale",
}

MAX_DIFF_LINES = 120


def normalize(node: object) -> object:
    """Drop geometry and clocks, recursively, leaving comparable content."""
    if isinstance(node, dict):
        return {
            key: normalize(value)
            for key, value in node.items()
            if key not in IGNORED_KEYS
        }
    if isinstance(node, list):
        return [normalize(value) for value in node]
    return node


def canonical(text: str) -> str:
    return json.dumps(normalize(json.loads(text)), indent=2, sort_keys=True)


def strings(node: object, out: list[str]) -> None:
    if isinstance(node, str):
        out.append(node)
    elif isinstance(node, dict):
        for value in node.values():
            strings(value, out)
    elif isinstance(node, list):
        for value in node:
            strings(value, out)


def control_problems(screen: str, text: str) -> list[str]:
    """Return accessible names that are missing or should not be drawn."""
    values = []
    strings(json.loads(text), values)
    haystack = "\n".join(values)
    missing = [name for name in PRESENT.get(screen, ()) if name not in haystack]
    forbidden = [name for name in ABSENT.get(screen, ()) if name in haystack]
    problems = []
    if missing:
        problems.append("missing controls: " + ", ".join(missing))
    if forbidden:
        problems.append("unexpected controls: " + ", ".join(forbidden))
    return problems


def render(screen: str, tree_dir: Path, size: str) -> Path:
    tree = tree_dir / f"{screen}.json"
    cmd = [
        "cargo",
        "run",
        "-q",
        "-p",
        "auuki-ui",
        "--",
        "--snap",
        str(tree_dir / f"{screen}.png"),
        "--tree",
        str(tree),
        "--scene",
        screen,
        "--size",
        size,
        "--scale",
        "1",
    ]
    result = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, check=False)
    if result.returncode != 0:
        tail = "\n".join((result.stderr or result.stdout).splitlines()[-15:])
        raise RuntimeError(
            f"{screen}: render failed (exit {result.returncode})\n{tail}"
        )
    if not tree.exists():
        raise RuntimeError(f"{screen}: render wrote no tree at {tree}")
    return tree


def compare(screen: str, tree: Path, golden: Path) -> list[str]:
    """Return a printable diff, empty when the trees match."""
    current = canonical(tree.read_text(encoding="utf-8"))
    expected = canonical(golden.read_text(encoding="utf-8"))
    if current == expected:
        return []

    diff = list(
        difflib.unified_diff(
            expected.splitlines(),
            current.splitlines(),
            fromfile=str(golden.relative_to(ROOT)),
            tofile=str(tree.relative_to(ROOT) if tree.is_relative_to(ROOT) else tree),
            lineterm="",
            n=2,
        )
    )
    if len(diff) > MAX_DIFF_LINES:
        diff = diff[:MAX_DIFF_LINES] + [
            f"... {len(diff) - MAX_DIFF_LINES} more diff lines (rerun with --update only after reviewing)"
        ]
    return diff


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--screen",
        action="append",
        choices=SCREENS,
        help="screen to check (repeatable; default all)",
    )
    parser.add_argument(
        "--tree-dir",
        type=Path,
        default=DEFAULT_SNAP_DIR,
        help="where rendered trees are written (default target/snap)",
    )
    parser.add_argument(
        "--golden-dir",
        type=Path,
        default=GOLDEN_DIR,
        help="committed golden trees (default ui/snapshots)",
    )
    parser.add_argument(
        "--size",
        default="420x900",
        help="viewport passed to --size (default 420x900)",
    )
    parser.add_argument(
        "--no-render",
        action="store_true",
        help="compare the trees already in --tree-dir instead of rendering",
    )
    parser.add_argument(
        "--update",
        action="store_true",
        help="copy the rendered trees over the goldens (bless a reviewed change)",
    )
    args = parser.parse_args()

    screens = args.screen or list(SCREENS)
    args.tree_dir.mkdir(parents=True, exist_ok=True)
    args.golden_dir.mkdir(parents=True, exist_ok=True)

    failed = 0
    for screen in screens:
        golden = args.golden_dir / f"{screen}.json"
        try:
            tree = (
                args.tree_dir / f"{screen}.json"
                if args.no_render
                else render(screen, args.tree_dir, args.size)
            )
        except RuntimeError as err:
            print(f"FAIL {screen}: {err}", file=sys.stderr)
            failed += 1
            continue

        if args.update:
            golden.write_text(tree.read_text(encoding="utf-8"), encoding="utf-8")
            print(f"UPDATED {screen}: {golden.relative_to(ROOT)}")
            continue
        if not golden.exists():
            print(f"FAIL {screen}: no golden at {golden}", file=sys.stderr)
            failed += 1
            continue

        problems = control_problems(screen, tree.read_text(encoding="utf-8"))
        diff = compare(screen, tree, golden)
        if diff or problems:
            print(
                f"FAIL {screen}: tree differs from {golden.relative_to(ROOT)}",
                file=sys.stderr,
            )
            for line in diff:
                print(line, file=sys.stderr)
            for problem in problems:
                print(problem, file=sys.stderr)
            failed += 1
        else:
            print(f"OK   {screen}: tree matches {golden.relative_to(ROOT)}")

    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
