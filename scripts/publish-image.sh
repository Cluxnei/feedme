#!/bin/bash
# Pushes the multi-arch image, from binaries that are already built: the runtime stage of the Dockerfile,
# with its build stage replaced by a directory. Prints the image's digest.
#
# It is published as 1.2.3 and nothing else; move-image-tags.sh does the rest. A version that is there already is
# never replaced: the same binaries at the same commit make the same digest, so doing this twice changes nothing,
# and other binaries are refused.
#
# Usage: scripts/publish-image.sh <repository> <version> <directory>, which holds
# feedme-x86_64-unknown-linux-musl.tar.gz and feedme-aarch64-unknown-linux-musl.tar.gz.
set -euo pipefail
repository=$1 version=$2 archives=$3
work=$(mktemp -d)
builder=feedme-publish-$$
trap 'docker buildx rm -f "$builder" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT

# The default builder cannot push by digest. Host network, to reach a registry on localhost. Pinned, because
# another BuildKit may pack the same files into another digest.
docker buildx create --name "$builder" --driver docker-container --driver-opt network=host \
    --driver-opt image=moby/buildkit:v0.35.2@sha256:806a47f64ca083ba5729962932a9a5221cce2caf09948e20e671161835091f0c >/dev/null
# Every time in the image is the commit's.
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
export SOURCE_DATE_EPOCH

digests=()
for platform in amd64:x86_64 arm64:aarch64; do
    arch=${platform%:*} stage=$work/${platform%:*}
    mkdir -p "$stage/src/target/release" "$stage/data"
    tar -xzf "$archives/feedme-${platform#*:}-unknown-linux-musl.tar.gz" \
        -C "$stage/src/target/release" feedme
    docker buildx build . --builder "$builder" --platform "linux/$arch" --build-context "build=$stage" \
        --label "org.opencontainers.image.version=$version" \
        --label "org.opencontainers.image.revision=$(git rev-parse HEAD)" \
        --label org.opencontainers.image.source=https://github.com/Cluxnei/feedme \
        --label org.opencontainers.image.licenses=MIT \
        --provenance=false --sbom=false --metadata-file "$work/$arch.json" \
        --output "type=image,name=$repository,push-by-digest=true,name-canonical=true,push=true,rewrite-timestamp=true" >&2
    digests+=("$(jq -er '."containerimage.digest"' "$work/$arch.json")")
done

if docker buildx imagetools inspect --builder "$builder" --raw "$repository:$version" >"$work/published" 2>"$work/error"; then
    if [ "$(jq -r '.manifests[].digest' "$work/published" | sort)" != "$(printf '%s\n' "${digests[@]}" | sort)" ]; then
        echo "$repository:$version is already published, from other binaries: nothing was changed." >&2
        echo "To finish a release, use 'Re-run failed jobs', which keeps its binaries, not 'Re-run all jobs'." >&2
        exit 1
    fi
    echo "$repository:$version is already published, and is this image" >&2
elif grep -q 'not found' "$work/error"; then
    scripts/retry-not-found.sh docker buildx imagetools create --builder "$builder" --tag "$repository:$version" \
        "${digests[@]/#/$repository@}" >&2
else
    cat "$work/error" >&2
    exit 1
fi
scripts/retry-not-found.sh docker buildx imagetools inspect --builder "$builder" "$repository:$version" \
    --format '{{.Manifest.Digest}}'
