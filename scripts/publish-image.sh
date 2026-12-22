#!/bin/bash
# Pushes the multi-arch image, from binaries that are already built: the runtime stage of the Dockerfile,
# with its build stage replaced by a directory. Prints the image's digest.
#
# 1.2.3 also becomes 1.2, 1 and latest. A version with a suffix, like 1.2.3-rc.1, moves none of them.
#
# Usage: scripts/publish-image.sh <repository> <version> <directory>, which holds
# feedme-x86_64-unknown-linux-musl.tar.gz and feedme-aarch64-unknown-linux-musl.tar.gz.
set -euo pipefail
repository=$1 version=$2 archives=$3
work=$(mktemp -d)
builder=feedme-publish-$$
trap 'docker buildx rm -f "$builder" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT

# The default builder cannot push by digest. Host network, to reach a registry on localhost.
docker buildx create --name "$builder" --driver docker-container --driver-opt network=host >/dev/null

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
        --output "type=image,name=$repository,push-by-digest=true,name-canonical=true,push=true" >&2
    digests+=("$repository@$(jq -er '."containerimage.digest"' "$work/$arch.json")")
done

tags=("$version")
if [[ $version != *-* ]]; then tags+=("${version%.*}" "${version%%.*}" latest); fi
docker buildx imagetools create --builder "$builder" "${tags[@]/#/--tag=$repository:}" "${digests[@]}" >&2

digest=
for tag in "${tags[@]}"; do
    found=$(docker buildx imagetools inspect --builder "$builder" "$repository:$tag" --format '{{.Manifest.Digest}}')
    if [ "$found" != "${digest:=$found}" ]; then
        echo "$repository:$tag is $found, not $digest" >&2
        exit 1
    fi
done
echo "$digest"
