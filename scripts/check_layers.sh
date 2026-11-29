#!/usr/bin/env bash
# Layer guardrails for the Auuki native split.
#
# Fails when:
#   1. service code references the UI crate (auuki_ui or auuki-ui).
#   2. any Rust source file exceeds 600 lines.
#
# SERVICE_DIR overrides the service source root (default: service). It exists so
# this script can be exercised before the service crate lands.
#
# Generated Rust is exempt from the line limit when its path contains
# /generated/, its name ends in _generated.rs, or its first three lines carry an
# @generated marker.

set -eo pipefail

script_dir=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$script_dir/.." && pwd)
cd "$root"

status=0
service_dir="$SERVICE_DIR"
if [ -z "$service_dir" ]; then
    service_dir="service"
fi

fail() {
    printf 'FAIL %s\n' "$*" >&2
    status=1
}

note() {
    printf 'ok   %s\n' "$*"
}

if [ -d "$service_dir" ]; then
    ui_hits=$(grep -RInE --include='*.rs' --include='Cargo.toml' \
        '(auuki_ui|auuki-ui)' "$service_dir" 2>/dev/null || true)
    if [ -n "$ui_hits" ]; then
        fail "service code references the UI crate:"
        printf '%s\n' "$ui_hits" >&2
    else
        note "service does not reference the UI crate"
    fi
else
    note "$service_dir does not exist yet; dependency direction check skipped"
fi

while IFS= read -r -d '' file; do
    case "$file" in
        */generated/*) continue ;;
        *_generated.rs) continue ;;
    esac
    if head -n 3 "$file" 2>/dev/null | grep -q '@generated'; then
        continue
    fi

    lines=$(wc -l < "$file")
    if (( lines > 600 )); then
        fail "$file has $lines lines (limit 600)"
    fi
done < <(find . -type f -name '*.rs' \
    -not -path './target/*' -not -path '*/target/*' \
    -not -path './node_modules/*' -not -path '*/vendor/*' \
    -not -path './.git/*' -print0)

if (( status == 0 )); then
    note "all Rust sources are within 600 lines"
fi

exit "$status"
