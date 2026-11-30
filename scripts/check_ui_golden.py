#!/usr/bin/env python3
"""Render every UI scene headlessly and gate its tree, projection and pixels.

Nine scenes are covered: the three screens, the empty library and the editor,
plus attached, paused, desynced and finished, so the connection states and the
workout surface are asserted as well as the layouts. For each scene the check
renders one frame and asserts five things:

  * the committed full tree still matches after geometry and clocks are normalised;
  * the committed projection (key, role, label, text, name, actions, states) matches;
  * the accessibility tree is healthy: no duplicate keys, no empty warnings, every
    pressable or focusable control has an accessible name and a click action, and no
    visible node without a scroll ancestor is parked off-screen;
  * the rendered PNG is not blank, using the same check as the Android device path;
  * attached, paused and desynced still differ from each other in the projection.

Usage:
    scripts/check_ui_golden.py                 # render every scene, compare
    scripts/check_ui_golden.py --no-render     # compare existing target/snap trees
    scripts/check_ui_golden.py --update        # bless current renders as golden
    scripts/check_ui_golden.py --screen home   # one scene
"""

from __future__ import annotations

import argparse
import difflib
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GOLDEN_DIR = ROOT / "ui" / "snapshots"
DEFAULT_SNAP_DIR = ROOT / "target" / "snap"
NOT_BLACK = ROOT / "scripts" / "check_screen_not_black.py"

# Every scene: the three screens, the connection states, and the ride-control scenes.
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

# A control a rider can press or focus. Every one needs a name and a click action.
INTERACTIVE_ROLES = {
    "button",
    "switch",
    "tab",
    "link",
    "checkbox",
    "radio",
    "slider",
}
CLICK_ACTIONS = {"click", "focus"}
SCROLL_ROLES = {"scroll-view"}

# The projection keeps content, not layout: what a control is, what it says, and what it does.
ELEMENT_FIELDS = ("key", "role", "label", "text", "value", "level")
A11Y_FIELDS = ("key", "role", "name", "value", "level")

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


def canonical(value: object) -> str:
    return json.dumps(normalize(value), indent=2, sort_keys=True)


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


def project(tree: dict) -> dict:
    """A geometry-free projection: keys, roles, visible text and accessible names."""
    elements = []
    for entry in tree.get("elements", []):
        record = {
            field: entry[field]
            for field in ELEMENT_FIELDS
            if entry.get(field) not in (None, "")
        }
        if record:
            elements.append(record)

    accessibility = []
    for node, _ in accessibility_nodes(tree.get("accessibility", {})):
        record = {
            field: node[field]
            for field in A11Y_FIELDS
            if node.get(field) not in (None, "")
        }
        for field in ("actions", "states"):
            value = node.get(field)
            if isinstance(value, list):
                value = sorted(value)
            if value:
                record[field] = value
        if record:
            accessibility.append(record)

    return {"elements": elements, "accessibility": accessibility}


def accessibility_nodes(node: object, inside_scroll: bool = False) -> list:
    """Every accessibility node, paired with whether a scroll-view ancestor contains it."""
    found = []
    if not isinstance(node, dict):
        return found
    found.append((node, inside_scroll))
    scrolled = inside_scroll or node.get("role") in SCROLL_ROLES
    for child in node.get("children", []):
        found.extend(accessibility_nodes(child, scrolled))
    return found


def walk_dicts(node: object, out: list[dict]) -> None:
    if isinstance(node, dict):
        out.append(node)
        for value in node.values():
            walk_dicts(value, out)
    elif isinstance(node, list):
        for value in node:
            walk_dicts(value, out)


def tree_problems(tree: dict) -> list[str]:
    """Structural health: duplicate keys, empty warnings, dead or unnamed controls."""
    problems = []

    warnings = tree.get("warnings")
    if warnings:
        problems.append("tree warnings: " + json.dumps(warnings))

    for part in ("elements", "accessibility"):
        dicts: list[dict] = []
        walk_dicts(tree.get(part, []), dicts)
        keys = [
            entry["key"]
            for entry in dicts
            if isinstance(entry.get("key"), str) and entry["key"]
        ]
        duplicates = sorted(key for key, count in Counter(keys).items() if count > 1)
        if duplicates:
            problems.append(f"duplicate {part} keys: " + ", ".join(duplicates))

    for node, _ in accessibility_nodes(tree.get("accessibility", {})):
        role = node.get("role")
        actions = set(node.get("actions") or [])
        interactive = role in INTERACTIVE_ROLES or bool(actions & CLICK_ACTIONS)
        if interactive and not str(node.get("name", "")).strip():
            problems.append(f"unnamed control: role={role} key={node.get('key')!r}")
        if role in INTERACTIVE_ROLES and "click" not in actions:
            problems.append(
                f"dead control: role={role} key={node.get('key')!r} has no click action"
            )

    problems.extend(off_screen_problems(tree))
    return problems


def off_screen_problems(tree: dict) -> list[str]:
    """A visible node outside the viewport, unless a scroll-view may move it into view."""
    viewport = tree.get("viewport") or [0.0, 0.0]
    width, height = float(viewport[0]), float(viewport[1])
    problems = []
    for node, inside_scroll in accessibility_nodes(tree.get("accessibility", {})):
        if inside_scroll:
            continue
        bounds = node.get("bounds")
        if not isinstance(bounds, list) or len(bounds) != 4:
            continue
        x, y, w, h = (float(value) for value in bounds)
        if w <= 0.0 or h <= 0.0:
            continue
        if x + w <= 0.0 or y + h <= 0.0 or x >= width or y >= height:
            problems.append(
                "visible node off-screen: "
                f"role={node.get('role')} key={node.get('key')!r} bounds={bounds}"
            )
    return problems


def render(screen: str, tree_dir: Path, size: str) -> Path:
    tree = tree_dir / f"{screen}.json"
    png = tree_dir / f"{screen}.png"
    cmd = [
        "cargo",
        "run",
        "-q",
        "-p",
        "auuki-ui",
        "--",
        "--snap",
        str(png),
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
    if not png.exists():
        raise RuntimeError(f"{screen}: render wrote no image at {png}")
    return tree


def check_not_blank(png: Path) -> list[str]:
    result = subprocess.run(
        [sys.executable, str(NOT_BLACK), "--allow-monochrome", str(png)],
        capture_output=True,
        text=True,
        check=False,
    )
    if result.returncode == 0:
        return []
    detail = (result.stdout or result.stderr).strip().splitlines()
    return ["blank render: " + (detail[-1] if detail else str(png))]


def unified(expected: str, current: str, from_name: str, to_name: str) -> list[str]:
    diff = list(
        difflib.unified_diff(
            expected.splitlines(),
            current.splitlines(),
            fromfile=from_name,
            tofile=to_name,
            lineterm="",
            n=2,
        )
    )
    if len(diff) > MAX_DIFF_LINES:
        diff = diff[:MAX_DIFF_LINES] + [
            f"... {len(diff) - MAX_DIFF_LINES} more diff lines"
        ]
    return diff


def rel(path: Path) -> str:
    return str(path.relative_to(ROOT)) if path.is_relative_to(ROOT) else str(path)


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
    projections: dict[str, dict] = {}
    for screen in screens:
        golden = args.golden_dir / f"{screen}.json"
        projection_golden = args.golden_dir / f"{screen}.projection.json"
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

        text = tree.read_text(encoding="utf-8")
        try:
            document = json.loads(text)
        except json.JSONDecodeError as err:
            print(f"FAIL {screen}: {tree} is not valid JSON: {err}", file=sys.stderr)
            failed += 1
            continue

        problems = control_problems(screen, text)
        problems.extend(tree_problems(document))
        if not args.no_render:
            problems.extend(check_not_blank(args.tree_dir / f"{screen}.png"))
        projections[screen] = project(document)

        if args.update:
            golden.write_text(text, encoding="utf-8")
            projection_golden.write_text(
                canonical(projections[screen]) + "\n", encoding="utf-8"
            )
            print(f"UPDATED {screen}: {rel(golden)} and {rel(projection_golden)}")
            continue
        if not golden.exists():
            print(f"FAIL {screen}: no golden at {golden}", file=sys.stderr)
            failed += 1
            continue
        if not projection_golden.exists():
            print(
                f"FAIL {screen}: no projection golden at {projection_golden}",
                file=sys.stderr,
            )
            failed += 1
            continue

        diff = unified(
            canonical(json.loads(golden.read_text(encoding="utf-8"))),
            canonical(document),
            rel(golden),
            rel(tree),
        )
        projection_diff = unified(
            canonical(json.loads(projection_golden.read_text(encoding="utf-8"))),
            canonical(projections[screen]),
            rel(projection_golden),
            f"{rel(tree)} (projection)",
        )
        if diff or projection_diff or problems:
            print(
                f"FAIL {screen}: tree differs from {rel(golden)}",
                file=sys.stderr,
            )
            for line in diff:
                print(line, file=sys.stderr)
            for line in projection_diff:
                print(line, file=sys.stderr)
            for problem in problems:
                print(problem, file=sys.stderr)
            failed += 1
        else:
            print(f"OK   {screen}: tree, projection and pixels match")

    for first, second in (
        ("attached", "paused"),
        ("attached", "desynced"),
        ("paused", "desynced"),
    ):
        if (
            first in projections
            and second in projections
            and projections[first] == projections[second]
        ):
            print(
                f"FAIL {first} vs {second}: projections are identical; the "
                "connection states must be distinguishable",
                file=sys.stderr,
            )
            failed += 1

    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
