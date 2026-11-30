#!/usr/bin/env python3
"""Assert that a Rune --tree dump still draws a screen's expected labels.

The tree JSON is the assertion surface: labels live in name/text/label fields,
control identities in key. Rather than depending on those exact field names,
this checker walks every string value in the document (recursively), folds
whitespace and case, and asserts each expected substring is present somewhere.
A renamed field or a new wrapper node therefore does not break the check, but a
dropped or mislabelled view does.

Usage:
    scripts/check_ui_trees.py --tree target/snap/home.json --screen home
    scripts/check_ui_trees.py --tree target/snap/foo.json --screen settings --quiet

Exit status is 0 only when every expected substring is found and the dump looks
like a real Rune tree.
"""

from __future__ import annotations

import argparse
import json
import sys

# Labels copied from the web app (src/index.html, src/workouts/workouts.js).
# Matching is case-insensitive, so the UI may render "Interval Time" while the
# expectation stays upper case like the web app's tile headings.
# Match the live auuki.com mobile screens, not the older repo screenshots.
EXPECTED: dict[str, list[str]] = {
    "home": [
        "CONTROLLABLE",
        "HRM",
        "POWER",
        "INTERVAL TIME",
        "HEART RATE",
        "TARGET",
        "ELAPSED TIME",
        "CADENCE",
        "SPEED",
        "DISTANCE",
        "SLOPE",
        "POWER LAP",
        "GRAPH",
        "WORKOUT",
        "ERG",
        "RESISTANCE",
        "SETTINGS",
        "HOME",
        "WORKOUTS",
    ],
    "settings": [
        "SETTINGS",
        "DEVICES",
        "FTP",
        "KG",
        "SET",
        "METRIC",
        "AUTO START",
        "CONTROLLABLE",
        "POWER METER",
        "SPEED AND CADENCE",
        "HEART RATE",
        "NAME",
        "POWER",
        "CADENCE",
        "SPEED",
    ],
    "workouts": [
        "WORKOUTS",
        "EDITOR",
        "RIDE REPORT",
        "PLANNED",
        "ACTIVITIES",
        "LIBRARY",
        "DIJON",
        "VO2 MAX",
    ],
}

# Keys the tab bar is expected to expose. These are checked against the key
# field when it exists; the generic substring pass above would not distinguish a
# key from any other string, and these identities are what tests drive.
EXPECTED_KEYS: dict[str, list[str]] = {
    "home": ["tab-home"],
    "settings": ["tab-settings"],
    "workouts": ["tab-workouts"],
}


def norm(value: str) -> str:
    """Fold case and collapse all whitespace, so rendered layout does not matter."""
    return " ".join(value.split()).casefold()


def walk_strings(node: object, out: list[str]) -> None:
    if isinstance(node, str):
        out.append(node)
    elif isinstance(node, dict):
        for value in node.values():
            walk_strings(value, out)
    elif isinstance(node, list):
        for value in node:
            walk_strings(value, out)


def walk_dicts(node: object, out: list[dict]) -> None:
    if isinstance(node, dict):
        out.append(node)
        for value in node.values():
            walk_dicts(value, out)
    elif isinstance(node, list):
        for value in node:
            walk_dicts(value, out)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tree", required=True, help="path to a Rune --tree JSON dump")
    parser.add_argument(
        "--screen",
        required=True,
        choices=sorted(EXPECTED),
        help="screen whose labels to assert",
    )
    parser.add_argument(
        "--require-keys",
        action="store_true",
        help="also require the tab keys in EXPECTED_KEYS (off by default)",
    )
    parser.add_argument("--quiet", action="store_true", help="only print failures")
    args = parser.parse_args()

    try:
        with open(args.tree, "r", encoding="utf-8") as fh:
            tree = json.load(fh)
    except FileNotFoundError:
        print(f"FAIL {args.screen}: tree not found: {args.tree}", file=sys.stderr)
        return 1
    except json.JSONDecodeError as exc:
        print(
            f"FAIL {args.screen}: {args.tree} is not valid JSON: {exc}", file=sys.stderr
        )
        return 1

    if not isinstance(tree, dict) or "accessibility" not in tree:
        print(
            f"FAIL {args.screen}: {args.tree} has no top-level 'accessibility' node; "
            "this does not look like a Rune tree dump",
            file=sys.stderr,
        )
        return 1

    strings: list[str] = []
    walk_strings(tree, strings)
    haystack = norm("\n".join(strings))

    missing = [item for item in EXPECTED[args.screen] if norm(item) not in haystack]

    missing_keys: list[str] = []
    if args.require_keys:
        dicts: list[dict] = []
        walk_dicts(tree, dicts)
        keys = {
            norm(str(entry["key"]))
            for entry in dicts
            if isinstance(entry.get("key"), str)
        }
        missing_keys = [
            key for key in EXPECTED_KEYS[args.screen] if norm(key) not in keys
        ]

    if missing or missing_keys:
        print(f"FAIL {args.screen}: {args.tree}", file=sys.stderr)
        if missing:
            print("  missing labels: " + ", ".join(missing), file=sys.stderr)
        if missing_keys:
            print("  missing keys: " + ", ".join(missing_keys), file=sys.stderr)
        print("  visible strings:", file=sys.stderr)
        for value in sorted({norm(v) for v in strings if norm(v)}):
            print("    - " + value, file=sys.stderr)
        return 1

    if not args.quiet:
        checked = len(EXPECTED[args.screen])
        suffix = (
            f" (+{len(EXPECTED_KEYS[args.screen])} keys)" if args.require_keys else ""
        )
        print(f"OK   {args.screen}: {checked} labels{suffix} present in {args.tree}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
