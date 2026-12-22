#!/bin/bash
# Runs a command that reads what was just pushed to a registry: ghcr.io can answer "not found" for a moment after
# it took a push. Tries 6 times, waiting 1, 2, 4, 8 and 16 seconds in between. Any other failure is final at once.
# Do not use it to ask whether something exists.
#
# Usage: scripts/retry-not-found.sh <command...>. RETRY_DELAY is the first wait, for the tests.
set -euo pipefail
delay=${RETRY_DELAY:-1} attempts=6
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for ((attempt = 1; ; attempt++)); do
    status=0
    "$@" >"$work/output" 2>"$work/error" || status=$?
    cat "$work/error" >&2
    if [ "$status" = 0 ]; then
        cat "$work/output"
        exit 0
    fi
    grep -q 'not found' "$work/error" || exit "$status"
    if [ "$attempt" = "$attempts" ]; then
        echo "still not found after $attempts attempts" >&2
        exit "$status"
    fi
    echo "not found yet: trying again in ${delay}s" >&2
    sleep "$delay"
    delay=$((delay * 2))
done
