#!/bin/bash
# Builds feedme for macOS, on Linux: Zig is the linker and the C compiler, and carries what it needs of macOS
# (libSystem and the C headers). Nothing comes from Apple's SDK. Needs rustup and Python's venv.
#
# Usage: scripts/build-macos.sh <directory>, where it puts feedme-{aarch64,x86_64}-apple-darwin.tar.gz
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "$1"
output=$(cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

scripts/install-zig.sh "$work/venv"
PATH=$work/venv/bin:$PATH

targets=(aarch64-apple-darwin x86_64-apple-darwin)
rustup target add "${targets[@]}"
for target in "${targets[@]}"; do
    # The oldest macOS that rustc supports, as in a build on a Mac. By itself, Zig asks for a much later one.
    # Read without the variable it is for, which rustc would only repeat.
    deployment_target=$(env -u MACOSX_DEPLOYMENT_TARGET rustc --print deployment-target --target "$target")
    export "${deployment_target:?}"
    # Its warning that there is no xcrun is expected: that is what Zig is here for.
    cargo zigbuild --release --locked --target "$target"
    release=target/$target/release
    file "$release/feedme"
    cp LICENSE "$release/"
    tar -czf "$output/feedme-$target.tar.gz" --owner=0 --group=0 -C "$release" feedme LICENSE
done
