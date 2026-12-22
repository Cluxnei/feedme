#!/bin/bash
# Tests publish-release.sh with a stand-in for gh, which answers from a file and writes down what it is asked.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }

mkdir "$work/bin" "$work/dist"
cat >"$work/bin/gh" <<'GH'
#!/bin/bash
if [ "$1 $2" = "api --paginate" ]; then exec cat "$WORK/releases"; fi
echo "$*" >>"$WORK/asked"
GH
chmod +x "$work/bin/gh"
echo one >"$work/dist/a.tar.gz"
echo two >"$work/dist/SHA256SUMS"
export WORK=$work PATH=$work/bin:$PATH GITHUB_REPOSITORY=someone/feedme

# release <version> <draft> <prerelease> [author]: one that GitHub has, with the files of dist
release() {
    local file assets=()
    for file in "$work"/dist/*; do
        assets+=("{\"name\":\"${file##*/}\",\"digest\":\"sha256:$(sha256sum "$file" | cut -d ' ' -f 1)\"}")
    done
    printf '{"id":7,"tag_name":"v%s","draft":%s,"prerelease":%s,"author":{"login":"%s"},"assets":[%s]}\n' \
        "$1" "$2" "$3" "${4:-github-actions[bot]}" "$(IFS=,; echo "${assets[*]}")"
}
# publishes <version>, with what GitHub has on stdin. What gh was asked goes to $asked.
publishes() {
    cat >"$work/releases"
    : >"$work/asked"
    status=0
    scripts/publish-release.sh "$1" "$work/dist" notes >"$work/output" 2>&1 || status=$?
    asked=$(<"$work/asked")
}

publishes 1.2.0 < <(release 1.1.0 false false)
[[ $status = 0 && $asked == "release create v1.2.0 "*a.tar.gz* && $asked != *--latest* && $asked != *--prerelease* ]] ||
    fail "a new release: $asked"
publishes 1.2.0-rc.1 < <(release 1.1.0 false false)
[[ $asked == *--prerelease* ]] || fail "a pre-release: $asked"
publishes 1.0.1 < <(release 1.10.0 false false)
[[ $asked == *--latest=false* ]] || fail "an older line became the latest: $asked"
publishes 1.2.0 < <(release 1.3.0-rc.1 false true; release 1.3.0 true false)
[[ $asked != *--latest* ]] || fail "a pre-release or a draft counted as later: $asked"
publishes 1.2.0 < <(release 1.2.0 true false)
[[ $status = 0 && $asked == "api --method DELETE repos/someone/feedme/releases/7"*"release create v1.2.0"* ]] ||
    fail "a draft left half way: $asked"
publishes 1.2.0 < <(release 1.2.0 true false ana)
[[ $status != 0 && -z $asked ]] || fail "somebody's draft was touched: $asked"
publishes 1.2.0 < <(release 1.2.0 false false)
[[ $status = 0 && -z $asked ]] || fail "a published release was touched: $asked"
release 1.2.0 false false >"$work/before"
echo changed >"$work/dist/a.tar.gz"
publishes 1.2.0 <"$work/before"
[[ $status != 0 && -z $asked && $(<"$work/output") == *'with other files'* ]] || fail "other files were accepted: $asked"
echo "ok: publish-release.sh"
