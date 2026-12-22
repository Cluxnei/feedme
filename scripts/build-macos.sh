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

# The hashes are PyPI's, for x86_64 and aarch64 Linux.
cat >"$work/requirements.txt" <<'REQUIREMENTS'
cargo-zigbuild==0.25.1 \
    --hash=sha256:629980ec64a07528b21e0493efe88780fe7faec40a473e25fcbfcff65261b76d \
    --hash=sha256:1d6647f41e8557538f15504031eb1029ca61b7e6d892dcadb01bb03a15a3abd2
ziglang==0.17.1 \
    --hash=sha256:ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54 \
    --hash=sha256:b7c5f02fccd40f89b999ee16a1f5ddced56e6182370f8affe494bcf8a28cf07e
REQUIREMENTS
python3 -m venv "$work/venv"
"$work/venv/bin/pip" install --quiet --disable-pip-version-check --only-binary :all: --require-hashes \
    -r "$work/requirements.txt"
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
