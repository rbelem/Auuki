#!/usr/bin/env bash
# Run every static guardrail, the domain tests and the UI golden check.
# The golden check renders Rune headlessly, so run this inside devbox
# (or any shell that provides libxkbcommon, wayland and a Vulkan ICD).
set -o pipefail

script_dir=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$script_dir/.." && pwd)

failed=0

run() {
    printf '== %s ==\n' "$*"
    "$@" || failed=1
}

run "$root/scripts/check_layers.sh"
run "$root/scripts/check_state_machines.sh"

if command -v cargo >/dev/null 2>&1; then
    run cargo test --manifest-path "$root/domain/Cargo.toml"
    if command -v python3 >/dev/null 2>&1; then
        run python3 "$root/scripts/check_ui_golden.py"
    else
        printf 'SKIP UI golden: python3 is not on PATH\n'
    fi
else
    printf 'SKIP domain tests: cargo is not on PATH\n'
    printf 'SKIP UI golden: cargo is not on PATH\n'
fi

exit "$failed"
