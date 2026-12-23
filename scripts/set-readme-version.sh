#!/bin/bash
# Makes the READMEs name a version, once people can install it. Usage: scripts/set-readme-version.sh 1.2.3
set -euo pipefail
cd "$(dirname "$0")/.."
readmes=(README.md README.pt-BR.md README.es.md)
version=${1-}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "usage: $0 1.2.3" >&2; exit 2; }
curl -fsSL -o /dev/null "https://github.com/Cluxnei/feedme/releases/download/v$version/SHA256SUMS" ||
    { echo "v$version is not released yet: the READMEs were not changed" >&2; exit 1; }
for readme in "${readmes[@]}"; do
    old=$(sed -nE 's|.*ghcr\.io/cluxnei/feedme:([0-9]+\.[0-9]+\.[0-9]+).*|\1|p' "$readme" | sort -u)
    [[ $old =~ ^[0-9.]+$ ]] || { echo "$readme does not name one version of the image" >&2; exit 1; }
    # The image, and the sentence about its tags, which names the version and its major.
    sed -i -E "s/${old//./\\.}/$version/g; s/\`${old%%.*}\`/\`${version%%.*}\`/g" "$readme"
done
git --no-pager diff --stat -- "${readmes[@]}"
