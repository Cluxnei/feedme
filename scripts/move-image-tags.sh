#!/bin/bash
# Makes 1.2, 1 and latest the published version 1.2.3. A tag only moves forward: one that is on a later version
# stays there, so that finishing an old release never takes anybody back. A version with a suffix, like
# 1.2.3-rc.1, moves none of them.
#
# Usage: scripts/move-image-tags.sh <repository> <version> <digest>
set -euo pipefail
repository=$1 version=$2 digest=$3
if [[ $version == *-* ]]; then exit 0; fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for tag in "${version%.*}" "${version%%.*}" latest; do
    if docker buildx imagetools inspect "$repository:$tag" --format '{{json .Image}}' >"$work/image" 2>"$work/error"; then
        current=$(jq -er '."linux/amd64".config.Labels."org.opencontainers.image.version"' "$work/image")
        if [ "$(printf '%s\n' "$current" "$version" | sort -V | tail -n 1)" != "$version" ]; then
            echo "$repository:$tag stays on $current"
            continue
        fi
    elif ! grep -q 'not found' "$work/error"; then
        cat "$work/error" >&2
        exit 1
    fi
    scripts/retry-not-found.sh docker buildx imagetools create --tag "$repository:$tag" "$repository@$digest" 2>&1
    found=$(scripts/retry-not-found.sh docker buildx imagetools inspect "$repository:$tag" --format '{{.Manifest.Digest}}')
    [ "$found" = "$digest" ] || { echo "$repository:$tag is $found, not $digest" >&2; exit 1; }
done
