#!/bin/sh
# Runs scripts/guard.py with the Python there is. On Windows, `python3` may be a stub that only opens the store.
#
#   scripts/guard.sh install    # once in a clone: checks every commit and every push from then on
root=$(cd "$(dirname "$0")/.." && pwd) || exit 2
for python in python3 python py; do
    # Its input is the hook's, so not for this one to read.
    if "$python" -c 'import sys; sys.exit(sys.version_info < (3, 9))' </dev/null >/dev/null 2>&1; then
        exec "$python" -B "$root/scripts/guard.py" "$@"
    fi
done
echo "guard: Python 3.9 or later is missing, so nothing was checked. Install it from https://python.org, and try again." >&2
exit 2
