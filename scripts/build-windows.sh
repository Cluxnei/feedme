#!/bin/bash
# Builds feedme for Windows, on Linux, with Zig as the linker and the C compiler, as build-macos.sh does: it
# carries the headers and import libraries (MinGW-w64's), so nothing comes from Microsoft's SDK. Needs rustup,
# Python's venv and zip.
#
# Usage: scripts/build-windows.sh <directory> [x86_64|aarch64], where it puts feedme-{x86_64,aarch64}-windows.zip,
# or only one of them
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "$1"
output=$(cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
scripts/install-zig.sh "$work/venv"
PATH=$work/venv/bin:$PATH

case ${2:-} in
    '') targets=(x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm) ;;
    x86_64) targets=(x86_64-pc-windows-gnu) ;;
    aarch64) targets=(aarch64-pc-windows-gnullvm) ;;
    *) echo "no such architecture: $2" >&2; exit 2 ;;
esac
rustup target add "${targets[@]}"
rustup component add llvm-tools
readobj=$(find "$(rustc --print sysroot)" -name llvm-readobj)
for target in "${targets[@]}"; do
    # Without it, the compiler's own libraries would be DLLs to ship along.
    RUSTFLAGS="-C target-feature=+crt-static" cargo zigbuild --release --locked --target "$target"
    release=target/$target/release
    file "$release/feedme.exe"
    imports=$("$readobj" --coff-imports "$release/feedme.exe" | sed -n 's/^  Name: //p' | sort -fu)
    echo "$imports"
    # What every Windows 10 and later has.
    system='advapi32|api-ms-win-[a-z0-9-]+|bcrypt|bcryptprimitives|crypt32|kernel32|ntdll|ole32|secur32|shell32|user32|userenv|ws2_32'
    if grep -viE "^($system)\.dll$" <<<"$imports"; then
        echo "::error::The binary needs a library that is not part of Windows."
        exit 1
    fi
    rm -f "$output/feedme-${target%%-*}-windows.zip"
    zip --junk-paths -X "$output/feedme-${target%%-*}-windows.zip" "$release/feedme.exe" LICENSE
done
