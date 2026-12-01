#!/usr/bin/env bash
# Print a Race Controller app key for AUUKI_RCS_KEY_HEX.
#
#   scripts/rcs-key.sh gen    random 32-byte scalar (captures, debugging)
#   scripts/rcs-key.sh test   the generic test key used by the unit tests
#
# The app key is ephemeral by default; setting AUUKI_RCS_KEY_HEX at build time
# only makes a session reproducible. Never ship the test key.
set -euo pipefail
case "${1:-gen}" in
  gen)
    if command -v openssl >/dev/null 2>&1; then
      openssl rand -hex 32
    else
      head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n'
      echo
    fi
    ;;
  test)
    printf '42%.0s' $(seq 1 32)
    echo
    ;;
  *)
    echo "usage: $0 [gen|test]" >&2
    exit 2
    ;;
esac
