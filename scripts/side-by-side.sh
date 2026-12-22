#!/bin/bash
# Runs commands at the same time, then prints what each of them said, and at what second. All of them run to their
# end, and it fails if any did. Usage: scripts/side-by-side.sh '<command>' '<command>'...
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pids=() failed=()
for command in "$@"; do
    n=${#pids[@]}
    (
        SECONDS=0
        { bash -c "$command" 2>&1 || { status=$?; echo "exit status $status"; exit "$status"; }; echo "done"; } |
            while IFS= read -r line; do printf '%4d s  %s\n' "$SECONDS" "$line"; done >"$work/$n"
    ) &
    pids+=("$!")
done
commands=("$@")
for n in "${!pids[@]}"; do
    status=0
    wait "${pids[$n]}" || status=$?
    printf '\n== %s\n' "${commands[$n]}"
    cat "$work/$n"
    [ "$status" = 0 ] || failed+=("${commands[$n]}")
done
[ ${#failed[@]} = 0 ] || { printf 'FAILED: %s\n' "${failed[@]}" >&2; exit 1; }
