#!/usr/bin/env bash
# Quint 0.33.0 in devbox cannot parse `invariant`; verify.sh uses 0.35.0 via npx.
set -euo pipefail
cd "$(dirname "$0")/.."
for f in formalism/*.qnt; do
    npx --yes @informalsystems/quint@0.35.0 typecheck "$f"
done
