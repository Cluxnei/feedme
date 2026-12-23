#!/bin/bash
# Builds the image for the CI of a pull request: from the same Dockerfile, but hardly optimised, and with the layers
# of an earlier build when <cache> has them. Whatever is released is built by a plain `docker build`, without either.
#
# Usage: scripts/build-image-for-tests.sh <image> <cache>          reads the cache, if it is there
#        scripts/build-image-for-tests.sh --save <cache>           writes it, and makes no image
set -euo pipefail
cd "$(dirname "$0")/.."
image=$1 cache=$2
builder=feedme-tests-$$
trap 'docker buildx rm -f "$builder" >/dev/null 2>&1 || true' EXIT
# The default builder cannot write a cache to a directory. The same BuildKit as releases are packed with.
buildkit=$(sed -n 's/.*--driver-opt image=\([^ ]*\).*/\1/p' scripts/publish-image.sh)
docker buildx create --name "$builder" --driver docker-container --driver-opt "image=${buildkit:?}" >/dev/null

options=()
if [ "$image" = --save ]; then
    # Every layer (max), not only those of the image, which has none of the build's.
    options+=(--output type=cacheonly --cache-to "type=local,dest=$cache,mode=max,compression=zstd")
else
    options+=(--load --tag "$image")
    if [ -e "$cache/index.json" ]; then options+=(--cache-from "type=local,src=$cache"); fi
fi
docker buildx build . --builder "$builder" --progress plain --provenance=false \
    --build-arg CARGO_PROFILE_RELEASE_LTO=off --build-arg CARGO_PROFILE_RELEASE_OPT_LEVEL=0 "${options[@]}"
