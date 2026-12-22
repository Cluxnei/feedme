#!/bin/bash
# Installs Zig and cargo-zigbuild, which build feedme for other systems on Linux, in a new Python environment.
# Usage: scripts/install-zig.sh <directory>, which then has them in bin/. Needs Python's venv.
set -euo pipefail
python3 -m venv "$1"

# The hashes are PyPI's, for x86_64 and aarch64 Linux.
cat >"$1/requirements.txt" <<'REQUIREMENTS'
cargo-zigbuild==0.25.1 \
    --hash=sha256:629980ec64a07528b21e0493efe88780fe7faec40a473e25fcbfcff65261b76d \
    --hash=sha256:1d6647f41e8557538f15504031eb1029ca61b7e6d892dcadb01bb03a15a3abd2
ziglang==0.17.1 \
    --hash=sha256:ea6cc5d87b033cf0aedfbc8f9549a908cae6c50ac31f1698188fa48a74524b54 \
    --hash=sha256:b7c5f02fccd40f89b999ee16a1f5ddced56e6182370f8affe494bcf8a28cf07e
REQUIREMENTS
"$1/bin/pip" install --quiet --disable-pip-version-check --only-binary :all: --require-hashes \
    -r "$1/requirements.txt"
