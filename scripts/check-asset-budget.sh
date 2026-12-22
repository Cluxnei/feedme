#!/bin/sh
# Fails when the JS or CSS that a page loads outgrows its budget, gzipped.
set -eu
cd "$(dirname "$0")/.."

check() {
    size=$(cat "$2"/*."$1" | gzip -9 | wc -c)
    echo "$1: $size of $3 bytes gzipped"
    [ "$size" -le "$3" ] || { echo "$1 is over its budget" >&2; return 1; }
}

check js assets 5120
check css assets/css 10240
