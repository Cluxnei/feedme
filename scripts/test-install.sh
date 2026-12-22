#!/bin/bash
# Tests scripts/install.sh against archives as a release has them, served locally.
# Usage: scripts/test-install.sh <directory with feedme-<target>.tar.gz for this platform and SHA256SUMS>
set -euo pipefail
cd "$(dirname "$0")/.."
dist=$(cd "$1" && pwd)
work=$(mktemp -d)
trap 'kill "$server" 2>/dev/null || true; rm -rf "$work"' EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }

mkdir -p "$work"/site/{latest/download,download/v1.2.3,download/v5.5.5,download/v6.6.6} "$work/home"
cp "$dist"/feedme-*.tar.gz "$dist/SHA256SUMS" "$work/site/latest/download"
cp "$dist"/feedme-*.tar.gz "$dist/SHA256SUMS" "$work/site/download/v1.2.3"
cp "$dist/SHA256SUMS" "$work/site/download/v6.6.6"
for archive in "$dist"/feedme-*.tar.gz; do
    (cat "$archive"; echo tampered) >"$work/site/download/v6.6.6/${archive##*/}"
done
# Binaries that arrive whole and do not run.
printf '#!/bin/sh\nexit 1\n' >"$work/feedme"
chmod +x "$work/feedme"
for archive in "$dist"/feedme-*.tar.gz; do
    tar -czf "$work/site/download/v5.5.5/${archive##*/}" -C "$work" feedme
    echo "$(shasum -a 256 "$work/site/download/v5.5.5/${archive##*/}" | cut -d ' ' -f 1)  ${archive##*/}"
done >"$work/site/download/v5.5.5/SHA256SUMS"
port=18970
python3 -m http.server "$port" --bind 127.0.0.1 --directory "$work/site" >/dev/null 2>&1 &
server=$!
export FEEDME_RELEASES_URL=http://127.0.0.1:$port HOME=$work/home
for _ in $(seq 50); do curl -fs -o /dev/null "$FEEDME_RELEASES_URL/" && break; sleep 0.2; done

[ "$(id -u)" != 0 ] || fail "run this without root, as the script is"
sh scripts/install.sh | grep "Installed feedme .* in $HOME/.local/bin/feedme"
"$HOME/.local/bin/feedme" --version
FEEDME_VERSION=1.2.3 FEEDME_INSTALL_DIR=$work/other sh scripts/install.sh | grep 'Installed feedme'
if FEEDME_VERSION=v6.6.6 FEEDME_INSTALL_DIR=$work/tampered sh scripts/install.sh 2>"$work/error"; then
    fail "installed a tampered archive"
fi
grep 'checksum of .* does not match' "$work/error"
[ -z "$(ls -A "$work/tampered")" ] || fail "left files behind"
if FEEDME_VERSION=4.0.4 sh scripts/install.sh 2>"$work/error"; then fail "installed nothing"; fi
grep 'cannot download' "$work/error"
if FEEDME_VERSION=5.5.5 sh scripts/install.sh 2>"$work/error"; then fail "installed a binary that does not run"; fi
grep 'does not run on this machine' "$work/error"
"$HOME/.local/bin/feedme" --version || fail "the one that was installed is gone"
[ "$(ls -A "$HOME/.local/bin")" = feedme ] || fail "left files behind"
echo "ok: install.sh"
