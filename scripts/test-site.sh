#!/bin/bash
# Tests `feedme-ctl site` on releases made here: what the deploy key can ask for, a good installation, refusals,
# going back, and that the videos are never touched. Then, that `site/build.py --check` refuses the major of another
# release. Needs no Docker and no root.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
passed() { echo "ok: $*"; }
fail() { echo "FAILED: $*" >&2; exit 1; }

app=$work/app www=$work/www source=$work/releases
mkdir -p "$app" "$www/media" "$source"
chmod 755 "$work" "$www"
cp -r deploy/bin "$app/"
printf '%s\n' "FEEDME_SITE_DIR='$www'" "FEEDME_SITE_SOURCE='file://$source'" FEEDME_MIN_FREE_MB=1 >"$app/.env"
echo film >"$www/media/feedme-main-en.mp4"

ctl() { "$app/bin/feedme-ctl" "$@"; }
key() { SSH_ORIGINAL_COMMAND=$1 "$app/bin/feedme-ctl" ssh; }
# expect <text> <command...>: the command's output contains the text. Its status goes to $status.
expect() {
    local text=$1 output
    shift
    status=0
    output=$("$@" 2>&1) || status=$?
    [[ $output == *"$text"* ]] || fail "expected '$text' from '$*', got ($status): $output"
}
succeeds() { expect "$@"; [ "$status" = 0 ] || fail "'${*:2}' exited $status"; }
refuses() { expect "$@"; [ "$status" != 0 ] || fail "'${*:2}' should have failed"; }
# serves <version>: it is what nginx would serve, and nothing half done is left. The videos are there, always.
serves() {
    [ "$(cat "$www/site/index.html")" = "home of $1" ] || fail "$1 is not what is served"
    [ "$(cat "$www/media/feedme-main-en.mp4")" = film ] || fail "the videos were touched"
    [ -z "$(find "$www" -name '.*' -mindepth 1)" ] || fail "left something unfinished"
}

# release <version> [version in the archive]
declare -A digest
pack() { digest[$1]=sha256:$(sha256sum "$source/v$1/feedme-site.tar.gz" | cut -d ' ' -f 1); }
release() {
    local top=feedme-site-${2:-$1}
    mkdir -p "$work/$1/$top/press" "$source/v$1"
    echo "home of $1" >"$work/$1/$top/index.html"
    echo kit >"$work/$1/$top/press/feedme-press.zip"
    tar -czf "$source/v$1/feedme-site.tar.gz" -C "$work/$1" "$top"
    pack "$1"
}
for version in 1.0.0 1.1.0 1.2.0-rc.1 1.2.0; do release "$version"; done
release 2.0.0 1.0.0

good=${digest[1.0.0]}
for request in '' id site 'site back' "site 1.0.0 $good; id" "site 1.0.0 $good"$'\nid' "site 1.0.0 ${good%?}" \
    "site 1.0.0 ${good#sha256:}" "site v1.0.0 $good" "site ../../x $good" "site 1.0.0\$(id) $good" \
    "site --allow-downgrade 1.0.0 $good" "site 1.0.0 $good $good"; do
    refuses 'feedme: refused' key "$request"
done
if [ -e "$app/logs" ] || [ -e "$www/releases" ]; then fail "a refused request got past the check"; fi
passed "the key asks for a version by its digest, and for nothing else"

refuses 'no previous site' ctl site back
succeeds 'the site is now 1.0.0' key "site 1.0.0 $good"
serves 1.0.0
[ -z "$(find -L "$www/site/" ! -perm -o=r -o -type d ! -perm -o=x)" ] || fail "nginx could not read it"
succeeds 'already 1.0.0' key "site 1.0.0 $good"
refuses 'no previous site' ctl site back
succeeds 'the site is now 1.1.0' key "site 1.1.0 ${digest[1.1.0]}"
serves 1.1.0
succeeds 'the site is now 1.2.0-rc.1' ctl site 1.2.0-rc.1 "${digest[1.2.0-rc.1]}"
succeeds 'the site is now 1.2.0' ctl site 1.2.0 "${digest[1.2.0]}"
serves 1.2.0
[ "$(find "$www/releases" -mindepth 1 -maxdepth 1 | wc -l)" = 2 ] || fail "it did not keep two releases"
passed "installed in turn, readable by nginx, with the previous one kept"

refuses 'is older than 1.2.0' key "site 1.1.0 ${digest[1.1.0]}"
refuses 'another digest' key "site 2.0.0 $good"
refuses 'not the site of version 2.0.0' key "site 2.0.0 ${digest[2.0.0]}"
refuses 'cannot download' key "site 4.0.4 $good"
serves 1.2.0
# An archive that would write, or point, outside of its directory.
bad() {
    mkdir -p "$source/v$1"
    tar -czPf "$source/v$1/feedme-site.tar.gz" -C "$work/1.2.0" "${@:2}"
    pack "$1"
    refuses 'refused' ctl site "$1" "${digest[$1]}"
    [ ! -e "$www/escaped" ] || fail "it wrote outside"
    serves 1.2.0
}
bad 3.0.0 --transform 's,.*press.*,feedme-site-3.0.0/../../../escaped,;s,^feedme-site-1.2.0,feedme-site-3.0.0,' feedme-site-1.2.0
ln -s /etc "$work/1.2.0/feedme-site-1.2.0/link"
bad 3.0.1 --transform 's,^feedme-site-1.2.0,feedme-site-3.0.1,rh' feedme-site-1.2.0
passed "refused, with nothing changed: older, another digest, another version, no release, a hostile archive"

succeeds 'the site is now 1.2.0-rc.1 again' ctl site back
serves 1.2.0-rc.1
succeeds 'the site is now 1.2.0 again' ctl site back
serves 1.2.0
succeeds 'the site is now 1.0.0' ctl site --allow-downgrade 1.0.0 "$good"
serves 1.0.0
passed "a person can go back, and forward again"

# Cut short while it unpacked: the next one starts over.
mkdir "$www/releases/.new" && echo half >"$www/releases/.new/index.html" && echo half >"$www/releases/.new.tar.gz"
ln -s releases/nothing "$www/.site.new"
succeeds 'the site is now 1.1.0' ctl site 1.1.0 "${digest[1.1.0]}"
serves 1.1.0
passed "an interrupted installation is started over"

# Somebody who asks for the site all the time never finds it missing or mixed.
(while [ ! -e "$work/stop" ]; do cat "$www/site/index.html" || echo missing; done >"$work/seen" 2>&1) &
reader=$!
for version in 1.2.0 1.1.0 1.2.0 1.1.0; do ctl site --allow-downgrade "$version" "${digest[$version]}" >/dev/null; done
touch "$work/stop"
wait "$reader"
[ "$(sort -u "$work/seen" | grep -cvE '^home of 1\.[12]\.0$')" = 0 ] || fail "seen meanwhile: $(sort "$work/seen" | uniq -c)"
passed "the change is atomic"

# The site that is built names today's major: the commands on it are not all in the image of another one.
copy=$work/copy
mkdir "$copy"
cp -r site deploy assets skills LICENSE Cargo.toml README*.md "$copy/"
build() { python3 "$copy/site/build.py" --check; }
at() { sed -i -E "0,/^version = .*/s//version = \"$1\"/" "$copy/Cargo.toml"; }
now=$(sed -nE '0,/^version = "([0-9]+)\..*/s//\1/p' Cargo.toml)
next=$((now + 1))
succeeds "" build
grep -q "ghcr.io/cluxnei/feedme:$now\$" "$copy/site/dist/self-host/index.html" || fail "the guide names another image"
# One in each place, in each way to name it. Alone, so that no other one is what fails.
while IFS='|' read -r file text; do
    cp "$copy/$file" "$work/before"
    printf '%s\n' "$text" >>"$copy/$file"
    refuses "$file" build
    cp "$work/before" "$copy/$file"
done <<END
site/self-host/compose.yaml|image: ghcr.io/cluxnei/feedme:$next
site/guides/team.es.html|La etiqueta <code>$next</code>
site/guides/team.en.html|Every $next.x release
deploy/env.example|# ghcr.io/cluxnei/feedme:$next.0.1
README.pt-BR.md|\`$next\` e \`latest\` avançam
END
# The READMEs name a major once it is released: until then, they stay on the one before.
at "$next.0.0"
succeeds "" build
grep -q "ghcr.io/cluxnei/feedme:$next\$" "$copy/site/dist/self-host/index.html" || fail "the guide stayed behind"
at "$next.0.1"
refuses "README.md" build
passed "nothing names another major than today's"

# A board starts with columns in the language that its commands were read in.
at "$(sed -nE 's/^version = "(.*)"/\1/p' Cargo.toml | head -n 1)"
succeeds "" build
for file in site/es.html site/guides/self-host.pt-br.html README.es.md; do
    cp "$copy/$file" "$work/before"
    sed -i -E 's/ --language (es|pt-BR)//' "$copy/$file"
    refuses "$file" build
    cp "$work/before" "$copy/$file"
done
passed "every language's commands make a board in it"
