#!/usr/bin/env bash
# Scans the published image, and every image the Dockerfile builds from or deploy/ pins, for high and critical
# vulnerabilities that have a fix. Needs grype, no Docker: it reads the registries. Exceptions are in .grype.yaml.
set -euo pipefail
cd "$(dirname "$0")/.."

built_from=$(awk '$1 == "FROM" && $2 != "scratch" { print $2 }' Dockerfile)
pinned=$(grep -rhoE '[a-z0-9./_-]+:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}' deploy)
# Finding none means the files changed shape, not that there is nothing to scan.
[ -n "$built_from" ] && [ -n "$pinned" ] || { echo "no images found in the Dockerfile or in deploy/" >&2; exit 1; }

failed=()
for image in ghcr.io/cluxnei/feedme:latest $built_from $pinned; do
    echo "== $image"
    grype "registry:$image" --config .grype.yaml --platform linux/amd64 --only-fixed --fail-on high --quiet ||
        failed+=("$image")
done
[ ${#failed[@]} = 0 ] || { echo "failed: ${failed[*]}" >&2; exit 1; }
