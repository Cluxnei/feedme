#!/bin/sh
# Brings the version of mermaid named in assets/vendor/mermaid.txt, and checks that it is the one recorded there.
# To update it: write the new version and the `integrity` that https://registry.npmjs.org/mermaid/VERSION gives,
# run this with --record, look at every kind of diagram, and commit the three files.
set -eu
cd "$(dirname "$0")/../assets/vendor"
field() { sed -n "s/^$1 //p" mermaid.txt; }
version=$(field version)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL "https://registry.npmjs.org/mermaid/-/mermaid-$version.tgz" -o "$work/package.tgz"
got="sha512-$(openssl dgst -sha512 -binary "$work/package.tgz" | base64 | tr -d '\n')"
[ "$got" = "$(field integrity)" ] || { echo "the package is not the one that npm published: $got" >&2; exit 1; }
tar xzf "$work/package.tgz" -C "$work" package/dist/mermaid.min.js package/LICENSE
sum=$(sha256sum "$work/package/dist/mermaid.min.js" | cut -d' ' -f1)
if [ "${1-}" = --record ]; then
    sed -i "s/^sha256 .*/sha256 $sum/" mermaid.txt
fi
[ "$sum" = "$(field sha256)" ] || { echo "mermaid.min.js is not the one recorded: $sum" >&2; exit 1; }
cp "$work/package/dist/mermaid.min.js" mermaid.min.js
cp "$work/package/LICENSE" mermaid.LICENSE
echo "mermaid $version, $(gzip -9 <mermaid.min.js | wc -c) bytes gzipped"
