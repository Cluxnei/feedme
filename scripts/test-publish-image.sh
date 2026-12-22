#!/bin/bash
# Checks which tags publish-image.sh moves, in a registry that can be thrown away: it writes made-up versions.
#
# Usage: scripts/test-publish-image.sh <repository> <directory>, as for publish-image.sh.
set -euo pipefail
repository=$1 archives=$2

is() {
    found=$(docker buildx imagetools inspect "$repository:$1" --format '{{.Manifest.Digest}}')
    [ "$found" = "$2" ] || { echo "$repository:$1 is $found, not $2" >&2; exit 1; }
}

release=$(scripts/publish-image.sh "$repository" 9.8.7 "$archives")
for tag in 9.8.7 9.8 9 latest; do is "$tag" "$release"; done

candidate=$(scripts/publish-image.sh "$repository" 9.9.0-rc.1 "$archives")
[ "$candidate" != "$release" ] || { echo "both versions are the same image" >&2; exit 1; }
is 9.9.0-rc.1 "$candidate"
for tag in 9 latest; do is "$tag" "$release"; done
for tag in 9.9 9.9.0; do
    if docker buildx imagetools inspect "$repository:$tag" >/dev/null 2>&1; then
        echo "a pre-release was published as $tag" >&2
        exit 1
    fi
done
echo "9.8.7 is also 9.8, 9 and latest; 9.9.0-rc.1 is only itself"
