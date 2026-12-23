#!/bin/sh
# Fails when the JS or CSS that a page loads outgrows its budget, gzipped.
set -eu
cd "$(dirname "$0")/.."

check() {
    name=$1 budget=$2
    shift 2
    size=$(cat "$@" | gzip -9 | wc -c)
    echo "$name: $size of $budget bytes gzipped"
    [ "$size" -le "$budget" ] || { echo "$name is over its budget" >&2; return 1; }
}

# What every page loads.
check js 5120 assets/live.js
check css 10240 assets/css/*.css
# Only where a text has headings, code, formulas, alerts or footnotes.
check rich.css 1536 assets/rich.css
# Only once somebody opens an image or a diagram.
check view.js 3072 assets/view.js
check view.css 1024 assets/view.css
