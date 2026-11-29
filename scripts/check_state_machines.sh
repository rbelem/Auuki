#!/usr/bin/env bash
# Fails when service Rust assigns a status string literal, such as
# status = "started" or status: "stopped".
#
# The service owns state in enums and pure transitions. A string literal that
# names a state belongs in the protocol module, where it is translated once.
#
# Exempt paths: protocol.rs, anything under protocol/, tests/, or test/, and
# files ending in _test.rs. A line carrying "state-machine: allowed" is also
# exempt, and a file whose first two lines carry "state-machine: allow-file".
#
# Known false positives:
#   - #[cfg(test)] modules that live in a production file are still scanned.
#     Move them under tests/ or add the allow comment.
#   - wire adapters that must translate a status string should live under
#     protocol/ instead of disabling the check.
#   - the status vocabulary below is fixed, so a new status word is not caught
#     until it is added to the pattern.
#   - `#[serde(rename = "started")]` and similar wire annotations are translated
#     at the boundary and are exempt.
#
# SERVICE_DIR overrides the service source root (default: service).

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

if [ ! -d "$service_dir" ]; then
    note "$service_dir does not exist yet; state-machine check skipped"
    exit 0
fi

pattern='(^|[^[:alnum:]_])([[:alnum:]_.]+)[[:space:]]*[:=][[:space:]]*"(started|stopped|paused|connecting|connected|disconnected|disconnecting|done|idle|loading|success|fail|failed)"'

while IFS= read -r -d '' file; do
    case "$file" in
        */protocol.rs|*/protocol/*|*/tests/*|*/test/*) continue ;;
        *_test.rs) continue ;;
    esac
    if head -n 2 "$file" 2>/dev/null | grep -q 'state-machine: allow-file'; then
        continue
    fi

    hits=$(grep -nE "$pattern" "$file" | grep -v 'state-machine: allowed' | grep -v '#\[serde(rename' || true)
    if [ -n "$hits" ]; then
        while IFS=: read -r line rest; do
            printf '%s:%s:%s\n' "$file" "$line" "$rest" >&2
        done <<< "$hits"
        fail "string-literal state assignment in $file"
    fi
done < <(find "$service_dir" -type f -name '*.rs' -not -path '*/target/*' -print0)

if (( status == 0 )); then
    note "no string-literal state assignments in $service_dir"
fi

exit "$status"
