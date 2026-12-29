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
check css 18432 assets/css/*.css
# As it is: it is packed already.
font=$(wc -c < assets/font.woff2)
echo "font: $font of 40960 bytes"
[ "$font" -le 40960 ] || { echo "font is over its budget" >&2; exit 1; }
# Only where a text has headings, code, formulas, alerts or footnotes.
check rich.css 2048 assets/rich.css
# Only once somebody opens an image or a diagram.
check view.js 3072 assets/view.js
# Only on a page where one can comment.
check images.js 1024 assets/images.js
# Only on a page with a diagram, and mermaid itself in a frame.
check diagram 5120 assets/diagram/*.js
check view.css 1024 assets/view.css
# Only on the pages of canvases.
check canvas.js 11264 assets/canvas/canvas.js
check canvas.css 4096 assets/canvas/canvas.css
# In each frame of a canvas.
check guard.js 1536 assets/canvas/guard.js
