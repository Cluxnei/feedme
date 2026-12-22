#!/bin/bash
# Checks what publish-image.sh and move-image-tags.sh do to a registry that can be thrown away: they write
# made-up versions.
#
# Usage: scripts/test-publish-image.sh <repository> <directory>, as for publish-image.sh.
set -euo pipefail
repository=$1 archives=$2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }

is() {
    found=$(docker buildx imagetools inspect "$repository:$1" --format '{{.Manifest.Digest}}')
    [ "$found" = "$2" ] || fail "$repository:$1 is $found, not $2"
}
missing() { ! docker buildx imagetools inspect "$repository:$1" >/dev/null 2>&1 || fail "there is a $1"; }
publish() { scripts/publish-image.sh "$repository" "$1" "${2:-$archives}"; }
move() { scripts/move-image-tags.sh "$repository" "$@"; }

release=$(publish 9.8.7)
for tag in 9.8 9 latest; do missing "$tag"; done
move 9.8.7 "$release"
for tag in 9.8.7 9.8 9 latest; do is "$tag" "$release"; done

# A re-run, with the same binaries, and with others.
[ "$(publish 9.8.7)" = "$release" ] || fail "publishing again made another image"
is 9.8.7 "$release"
for arch in x86_64 aarch64; do
    mkdir "$work/$arch"
    tar -xzf "$archives/feedme-$arch-unknown-linux-musl.tar.gz" -C "$work/$arch"
    echo other >>"$work/$arch/feedme"
    tar -czf "$work/feedme-$arch-unknown-linux-musl.tar.gz" -C "$work/$arch" feedme
done
if publish 9.8.7 "$work" 2>"$work/error"; then fail "replaced a published version"; fi
grep 'already published, from other binaries' "$work/error"
is 9.8.7 "$release"

candidate=$(publish 9.9.0-rc.1)
[ "$candidate" != "$release" ] || fail "both versions are the same image"
move 9.9.0-rc.1 "$candidate"
is 9.9.0-rc.1 "$candidate"
for tag in 9.8 9 latest; do is "$tag" "$release"; done
for tag in 9.9 9.9.0; do missing "$tag"; done

# One of an older line, finished late.
older=$(publish 9.7.10)
move 9.7.10 "$older"
is 9.7 "$older"
for tag in 9.8 9 latest; do is "$tag" "$release"; done

# A registry that does not find what it has just been given, as ghcr.io did for v1.0.0: this docker says so for the
# first $LAG times that a tag is made.
mkdir "$work/bin"
cat >"$work/bin/docker" <<'DOCKER'
#!/bin/bash
if [ "$1 $2 $3" = "buildx imagetools create" ] && [ "$(wc -l <"$ASKED")" -lt "$LAG" ]; then
    echo asked >>"$ASKED"
    echo "ERROR: just pushed: not found" >&2
    exit 1
fi
PATH=${PATH#*:} exec docker "$@"
DOCKER
chmod +x "$work/bin/docker"
lagging() { : >"$work/asked"; env PATH="$work/bin:$PATH" ASKED="$work/asked" RETRY_DELAY=0 LAG="$1" "${@:2}"; }
late=$(lagging 2 scripts/publish-image.sh "$repository" 9.8.8 "$archives")
is 9.8.8 "$late"
lagging 2 scripts/move-image-tags.sh "$repository" 9.8.8 "$late"
for tag in 9.8 9 latest; do is "$tag" "$late"; done
if lagging 100 scripts/publish-image.sh "$repository" 9.8.9 "$archives" 2>"$work/error"; then fail "gave no error"; fi
grep 'still not found after 6 attempts' "$work/error"
[ "$(wc -l <"$work/asked")" = 6 ] || fail "it did not stop at 6 attempts"
missing 9.8.9
# Any other failure is not tried again.
# shellcheck disable=SC2016 # it is for the inner shell
if scripts/retry-not-found.sh sh -c 'echo x >>"$0"; echo denied >&2; exit 3' "$work/tries" 2>/dev/null; then fail "hid a failure"; fi
[ "$(wc -l <"$work/tries")" = 1 ] || fail "tried again after another failure"

echo "ok: a registry that lags is waited for, up to a limit"
echo "ok: a version is published once, and 9.8, 9 and latest only move forward"
