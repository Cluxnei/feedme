#!/bin/bash
# Makes the GitHub Release, all at once: gh uploads the files to a draft and publishes it when they are all there.
# So `latest`, which install.sh downloads from, never has half of them.
#
# Doing it again changes nothing: a release that is published with these files stays as it is, and one with
# others is an error. A draft that a run left half way is made again.
#
# Usage: scripts/publish-release.sh <version> <directory with its files> <notes>
# Needs GITHUB_REPOSITORY, and GH_TOKEN for gh.
set -euo pipefail
version=$1 files=$2 notes=$3
tag=v$version
releases=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" --jq '.[]')

published=$(jq -c --arg tag "$tag" 'select(.tag_name == $tag and (.draft | not))' <<<"$releases")
if [ -n "$published" ]; then
    theirs=$(jq -r '.assets[] | "\(.digest | ltrimstr("sha256:"))  \(.name)"' <<<"$published" | sort)
    ours=$(cd "$files" && sha256sum -- * | sort)
    if [ "$theirs" != "$ours" ]; then
        echo "::error::$tag is already published, with other files: nothing was changed."
        diff <(echo "$theirs") <(echo "$ours") || true
        exit 1
    fi
    echo "$tag is already published, with these files: nothing to do"
    exit 0
fi

while read -r id author; do
    [ -n "$id" ] || continue
    if [ "$author" != 'github-actions[bot]' ]; then
        echo "::error::There is a draft of $tag by $author: publish or delete it by hand."
        exit 1
    fi
    echo "Removing the draft that an earlier run left"
    gh api --method DELETE "repos/$GITHUB_REPOSITORY/releases/$id"
done < <(jq -r --arg tag "$tag" 'select(.tag_name == $tag and .draft) | "\(.id) \(.author.login)"' <<<"$releases")

options=()
if [[ $version == *-* ]]; then
    options+=(--prerelease)
else
    # An older line, or an old release finished late, does not become what install.sh installs.
    newest=$({ jq -r 'select((.draft or .prerelease) | not) | .tag_name' <<<"$releases"; echo "$tag"; } |
        sort -V | tail -n 1)
    [ "$newest" = "$tag" ] || options+=(--latest=false)
fi
gh release create "$tag" "$files"/* --repo "$GITHUB_REPOSITORY" --verify-tag --title "$tag" \
    --generate-notes --notes "$notes" "${options[@]}"
