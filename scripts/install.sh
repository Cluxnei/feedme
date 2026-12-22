#!/bin/sh
# Installs feedme's latest release for this user, without root:
#
#   curl -fsSL https://github.com/Cluxnei/feedme/releases/latest/download/install.sh | sh
#
# FEEDME_VERSION=1.2.3 chooses a version; FEEDME_INSTALL_DIR a directory other than ~/.local/bin.
set -eu

fail() {
    echo "feedme install: $*" >&2
    exit 1
}

checksum() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        fail "needs sha256sum or shasum to verify the download"
    fi
}

platform() {
    os=$(uname -s) arch=$(uname -m)
    # A shell under Rosetta says x86_64 on an Apple silicon Mac.
    if [ "$os" = Darwin ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
        arch=arm64
    fi
    case $arch in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) fail "there is no build for $arch" ;;
    esac
    case $os in
        Linux) echo "$arch-unknown-linux-musl" ;;
        Darwin) echo "$arch-apple-darwin" ;;
        *) fail "there is no build for $os" ;;
    esac
}

# Everything is in a function called on the last line, so that half a download does nothing.
main() {
    command -v curl >/dev/null 2>&1 || fail "needs curl"
    target=$(platform)
    archive=feedme-$target.tar.gz

    releases=${FEEDME_RELEASES_URL:-https://github.com/Cluxnei/feedme/releases}
    if [ -n "${FEEDME_VERSION-}" ]; then
        url=$releases/download/v${FEEDME_VERSION#v}
    else
        url=$releases/latest/download
    fi
    if [ -n "${FEEDME_INSTALL_DIR-}" ]; then
        directory=$FEEDME_INSTALL_DIR
    else
        directory=${HOME:?}/.local/bin
    fi

    mkdir -p "$directory" || fail "cannot create $directory; choose another with FEEDME_INSTALL_DIR"
    # Beside its destination, so that the last step is a rename: never half a binary, even over a
    # running one.
    work=$(mktemp -d "$directory/.feedme-install.XXXXXX") || fail "cannot write to $directory"
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' HUP INT TERM

    echo "Downloading feedme for $target"
    for file in "$archive" SHA256SUMS; do
        curl -fsSL --retry 2 -o "$work/$file" "$url/$file" || fail "cannot download $url/$file"
    done
    expected=$(awk -v file="$archive" '$2 == file || $2 == "*" file { print $1 }' "$work/SHA256SUMS")
    [ -n "$expected" ] || fail "SHA256SUMS does not list $archive"
    [ "$(checksum "$work/$archive")" = "$expected" ] || fail "the checksum of $archive does not match"

    tar -xzf "$work/$archive" -C "$work" feedme || fail "cannot unpack $archive"
    chmod 755 "$work/feedme"
    version=$("$work/feedme" --version) ||
        fail "feedme for $target does not run on this machine, so nothing was installed or replaced." \
            "Please report it: https://github.com/Cluxnei/feedme/issues"
    mv -f "$work/feedme" "$directory/feedme"
    echo "Installed $version in $directory/feedme"
    case :$PATH: in
        *":$directory:"*) ;;
        *) echo "Add $directory to your PATH to run it as feedme" ;;
    esac
}

main
