#!/bin/bash
# The site as a release has it: feedme-site.tar.gz, which `feedme-ctl site` installs.
# The same commit gives the same bytes, so that a release that is run again does not differ from itself.
# Usage: scripts/build-site.sh <version> <directory to put it in>
set -euo pipefail
version=$1
mkdir -p "$2"
out=$(cd "$2" && pwd)
cd "$(dirname "$0")/.."
python3 site/build.py --check >&2
# The commit's time, not a fixed one: nginx makes the ETag of a file's time and size, and a page that changed
# without changing size would be taken for the one a browser has.
changed=$(git log -1 --format=%ct)
tar -C site/dist --create --sort=name --format=ustar --mtime="@$changed" --owner=0 --group=0 --numeric-owner \
    --mode=u=rwX,go=rX --transform "s,^\\.,feedme-site-$version," . | gzip -9n >"$out/feedme-site.tar.gz"
