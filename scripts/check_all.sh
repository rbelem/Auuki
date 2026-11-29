#!/usr/bin/env bash
# Run every static guardrail plus the domain tests.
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
else
    printf 'SKIP domain tests: cargo is not on PATH\n'
fi

exit "$failed"
