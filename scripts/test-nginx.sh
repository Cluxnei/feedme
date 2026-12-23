#!/bin/bash
# Tests deploy/nginx/feedme.conf in front of feedme, in one network namespace of their own: first with only the
# app, then with the site, as a release has it and as feedme-ctl installs it. Needs python3 to build the site.
# Usage: scripts/test-nginx.sh <feedme image>
set -euo pipefail
cd "$(dirname "$0")/.."
image=$1
name=feedme-nginx-test-$$
domain=feedme.example.com
work=$(mktemp -d)
trap 'docker rm -f "$name-nginx" "$name" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
passed() { echo "ok: $*"; }
fail() { echo "FAILED: $*" >&2; exit 1; }

mkdir -p "$work"/{conf.d,snippets,www/certbot/.well-known/acme-challenge}
chmod 755 "$work"
echo challenge-answer >"$work/www/certbot/.well-known/acme-challenge/token"
# The host's own snippet lists Cloudflare's ranges. Here 127.0.0.2 plays Cloudflare.
echo 'set_real_ip_from 127.0.0.2; real_ip_header CF-Connecting-IP;' >"$work/snippets/cloudflare-realip.conf"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 1 -subj "/CN=$domain" \
    -keyout "$work/privkey.pem" -out "$work/fullchain.pem" 2>/dev/null
chmod 644 "$work"/*.pem

docker run -d --name "$name" -e FEEDME_LISTEN=127.0.0.1:8950 -e FEEDME_SECURE_COOKIES=true \
    -e FEEDME_TRUST_PROXY=true "$image" >/dev/null
# nginx <docker options> -- <nginx options>
nginx() {
    local options=()
    while [ "$1" != -- ]; do options+=("$1"); shift; done
    shift
    docker run "${options[@]}" --network "container:$name" -v "$work/conf.d:/etc/nginx/conf.d:ro" \
        -v "$work/snippets:/etc/nginx/snippets:ro" -v "$work/www:/var/www:ro" "${certificate[@]}" \
        nginx:1.28 nginx "$@"
}

# As docs/operations.md installs it: first without the certificate, then whole.
certificate=()
sed "/^# https:/,\$d; s/FEEDME_DOMAIN/$domain/g" deploy/nginx/feedme.conf >"$work/conf.d/feedme.conf"
nginx --rm -- -t 2>"$work/log" || { cat "$work/log"; fail "nginx -t, before the certificate"; }
certificate=(-v "$work:/etc/letsencrypt/live/$domain:ro")
sed "s/FEEDME_DOMAIN/$domain/g" deploy/nginx/feedme.conf >"$work/conf.d/feedme.conf"
nginx --rm -- -t 2>"$work/log" || { cat "$work/log"; fail "nginx -t"; }
! grep -i warn "$work/log" || fail "nginx -t warns"
passed "nginx -t, before and after the certificate"
nginx -d --name "$name-nginx" -- -g 'daemon off;' >/dev/null

# From an address on the loopback network: 127.0.0.2 is Cloudflare, any other a direct visitor.
from() {
    local address=$1
    shift
    docker exec -i "$name-nginx" curl -sk --interface "$address" --resolve "$domain:443:127.0.0.1" \
        --resolve "$domain:80:127.0.0.1" "$@"
}
for _ in $(seq 50); do [ "$(from 127.0.0.3 "https://$domain/healthz")" = ok ] && break; sleep 0.2; done

[ "$(from 127.0.0.3 "http://$domain/.well-known/acme-challenge/token")" = challenge-answer ] || fail "ACME"
[ "$(from 127.0.0.3 -o /dev/null -w '%{http_code} %{redirect_url}' "http://$domain/w/casa/?a=b")" = \
    "301 https://$domain/w/casa/?a=b" ] || fail "redirect to https"
[ "$(from 127.0.0.3 --http2 -o /dev/null -w '%{http_code} %{http_version}' "https://$domain/healthz")" = "200 2" ] ||
    fail "http2"
passed "ACME, redirect and http2"

# --- Only the app -------------------------------------------------------------------------------------

# all <function> <arguments...>: the function on each argument, side by side, as every request is a `docker exec`.
all() {
    local each=$1 argument pids=() pid failed=
    shift
    for argument in "$@"; do "$each" "$argument" & pids+=("$!"); done
    for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
    [ -z "$failed" ] || exit 1
}
# get <path> [curl options...]: the answer's headers, in lowercase and without \r, then its body.
get() {
    from 127.0.0.2 -i -H 'CF-Connecting-IP: 198.51.100.9' "${@:2}" "https://$domain$1" | sed '1,/^\r$/{s/\r$//; /^[^ ]*:/s/^[^:]*:/\L&/}'
}
# Whose answer it is: the app says noindex on all of its own, and the site on none.
is_app() { grep -qx 'x-robots-tag: noindex' <<<"$1"; }
[[ $(get /) == *'HTTP/2 303'*'location: /login'* ]] || fail "/ is not the app's when there is no site"
for path in /pt-br/ /pt-br /es/ /es /robots.txt /media/x.mp4; do
    [[ $(get "$path") == 'HTTP/2 404'* ]] || fail "$path, without the site"
done
passed "with no site installed, everything is the app's"

# --- The site, installed as on the server ------------------------------------------------------------

scripts/build-site.sh 1.2.3 "$work/source/v1.2.3" 2>/dev/null
mkdir -p "$work/ctl" "$work/www/feedme/media"
cp -r deploy/bin "$work/ctl/"
printf '%s\n' "FEEDME_SITE_DIR='$work/www/feedme'" "FEEDME_SITE_SOURCE='file://$work/source'" >"$work/ctl/.env"
"$work/ctl/bin/feedme-ctl" site 1.2.3 "sha256:$(sha256sum "$work/source/v1.2.3/feedme-site.tar.gz" | cut -d ' ' -f 1)"
site=$work/www/feedme/site

mapfile -t urls < <(grep -o '<loc>[^<]*' "$site/sitemap.xml" | sed 's/<loc>//')
check_page() {
    local url=$1 path answer
    path=${url#https://*/}
    answer=$(get "/$path")
    [[ $answer == 'HTTP/2 200'* ]] || fail "/$path is not there"
    if is_app "$answer"; then fail "/$path tells search engines not to list it"; fi
    grep -qi "^content-security-policy: .*media-src 'self'.*frame-ancestors 'none'" <<<"$answer" || fail "/$path has no policy"
    grep -qx 'cache-control: no-cache' <<<"$answer" || fail "/$path can go stale"
    grep -qF "<link rel=\"canonical\" href=\"$url\">" <<<"$answer" || fail "/$path is not what the sitemap calls it"
    if [ -n "$path" ]; then
        [ "$(from 127.0.0.2 -o /dev/null -w '%{http_code} %{redirect_url}' "https://$domain/${path%/}?a=b")" = \
            "301 https://$domain/$path?a=b" ] || fail "/${path%/} does not lead to /$path"
    fi
}
all check_page "${urls[@]}"
[ "${#urls[@]}" -ge 33 ] || fail "only ${#urls[@]} pages in the sitemap"
for home in "" pt-br/ es/; do
    grep -q "^https://[^/]*/$home\$" <<<"$(printf '%s\n' "${urls[@]}")" || fail "/$home is not in the sitemap"
done
passed "${#urls[@]} pages of the sitemap, with their own policy and caching, and without the app's noindex"

for expected in '/robots.txt text/plain; charset=utf-8' '/sitemap.xml text/xml; charset=utf-8' '/llms.txt text/plain; charset=utf-8' \
    '/favicon.svg image/svg+xml' '/heading.woff2 font/woff2' '/press/feedme-press.zip application/zip'; do
    answer=$(get "${expected%% *}" | tr -d '\0')
    grep -qx "content-type: ${expected#* }" <<<"$answer" || fail "$expected: $(grep content-type <<<"$answer")"
    if is_app "$answer"; then fail "${expected%% *} is the app's"; fi
done
[ "$(get /heading.woff2 -o /dev/null -D - | grep '^cache-control')" = 'cache-control: public, max-age=86400' ] ||
    fail "the font is not kept"
[[ $(get / -H 'Accept-Encoding: gzip' -o /dev/null -D -) == *'content-encoding: gzip'* ]] || fail "pages are not compressed"
answer=$(get /no-such-page)
if [[ $answer != 'HTTP/2 404'* ]] || ! is_app "$answer"; then fail "what the site does not have is not the app's"; fi
passed "the site's other files, and the app for what it does not have"

# Every first segment of an address in the app's source, which has to be in nginx's list. The site is given a file at
# each, as if a page of that name had been added: the app must answer all the same.
addresses=$(python3 - src/http.rs src/mcp src/web <<'PYTHON'
import pathlib, re, sys
files = [f for a in map(pathlib.Path, sys.argv[1:]) for f in ([a] if a.is_file() else a.rglob("*.rs"))]
found = {p for f in files for p in re.findall(r'\.(?:route|nest)\(\s*"/([^/"]*)', f.read_text())}
print(*sorted(found - {""}))
PYTHON
)
for known in api assets healthz login mcp w; do [[ " $addresses " == *" $known "* ]] || fail "$known not found in src/"; done
release=$(readlink -f "$site")
check_address() {
    local segment=$1 path answer
    mkdir "$release/$segment"
    echo planted | tee "$release/$segment/index.html" >"$release/$segment/page"
    for path in "/$segment" "/$segment/" "/$segment/page" "/$segment/?a=b" "/pt-br/../$segment/page" "/es/../$segment/page" "//$segment/page"; do
        answer=$(get "$path" --path-as-is)
        if [[ $answer == *planted* ]] || ! is_app "$answer"; then fail "the site takes $path from the app: add $segment to the list in feedme.conf"; fi
    done
    rm -r "${release:?}/$segment"
}
# shellcheck disable=SC2086 # one word each
all check_address $addresses
passed "a file of the site cannot take the place of: $addresses"
if python3 -Bc '
import pathlib, sys
sys.path.insert(0, "site")
import build
build.DIST = pathlib.Path(sys.argv[1])
build.PAGES["wiki"]["en"]["path"] = "workspaces/"
build.main()' "$work/dist" >/dev/null 2>"$work/log"; then fail "a guide was built at /workspaces/"; fi
grep -q "are the app's or the videos'" "$work/log" || fail "build.py failed for another reason: $(tail -n 1 "$work/log")"
passed "nor is a guide with such a name built"

head -c 300000 /dev/urandom >"$work/www/feedme/media/film.mp4"
from 127.0.0.2 -D "/dev/stderr" -r 1000-1999 "https://$domain/media/film.mp4" 2>"$work/headers" >"$work/part"
cmp "$work/part" <(tail -c +1001 "$work/www/feedme/media/film.mp4" | head -c 1000) || fail "not the range asked for"
for line in 'HTTP/2 206' 'content-range: bytes 1000-1999/300000' 'content-type: video/mp4' 'cache-control: public, max-age=2592000'; do
    grep -qi "^$line" "$work/headers" || fail "a range of a video, without '$line': $(cat "$work/headers")"
done
[[ $(get /media/film.mp4 -I) == *'accept-ranges: bytes'* ]] || fail "videos do not say that they take ranges"
[[ $(get /media/none.mp4) == 'HTTP/2 404'* && $(get /media/) == 'HTTP/2 404'* ]] || fail "a video that is not there"
passed "videos are served in ranges, and kept by browsers"

# --- The app, behind both ----------------------------------------------------------------------------

# attempt <address> <curl options...>: the status of one failed login.
attempt() {
    local address=$1 page cookie csrf
    shift
    page=$(from "$address" -i "https://$domain/login")
    grep -qi '^set-cookie: feedme_login=.*; Secure' <<<"$page" || fail "the cookie is not Secure"
    cookie=$(sed -n 's/^set-cookie: \(feedme_login=[^;]*\).*/\1/Ip' <<<"$page")
    # The first form's: the language switcher has a field with the same token.
    csrf=$(grep -o 'name="csrf"[^>]*value="[^"]*"' <<<"$page" | sed -n '1{s/.*value="//; s/"$//; p}')
    from "$address" -o /dev/null -w '%{http_code}' -H "Cookie: $cookie" --data-urlencode "csrf=$csrf" \
        -d 'username=nobody&password=wrong password' "$@" "https://$domain/login"
}
# A different claim about the address each time, from one address: five attempts count, the sixth is refused.
direct='' proxied=''
for n in $(seq 6); do
    direct+="$(attempt 127.0.0.3 -H "X-Forwarded-For: 192.0.2.$n" -H "CF-Connecting-IP: 192.0.2.$n" -H "X-Real-IP: 192.0.2.$n") "
    proxied+="$(attempt 127.0.0.2 -H "X-Forwarded-For: 192.0.2.$n" -H 'CF-Connecting-IP: 198.51.100.1') "
done
[[ $direct =~ ^((4[0-9][0-9]\ ){5})429\ $ && ${BASH_REMATCH[1]} != *429* ]] || fail "a direct visitor escapes throttling: $direct"
[ "$proxied" = "$direct" ] || fail "a visitor through Cloudflare escapes throttling: $proxied"
other=$(attempt 127.0.0.2 -H 'CF-Connecting-IP: 198.51.100.2')
[ "$other" != 429 ] || fail "visitors through Cloudflare are throttled as one"
passed "each visitor is throttled on their own, whatever address they claim"

echo 'a test password' | docker exec -i "$name" /feedme admin init --username ana --workspace casa >/dev/null
token=$(docker exec "$name" /feedme admin create-agent --workspace casa --name bot --as ana)
stream=https://$domain/api/v1/workspaces/casa/events/stream
from 127.0.0.2 -N -m 17 -H "Authorization: Bearer $token" "$stream" >"$work/stream" &
long=$!
begin=$(from 127.0.0.2 -N -m 2 -H "Authorization: Bearer $token" "$stream" || true)
[[ $begin == *ping* ]] || fail "the stream is buffered"
wait "$long" || true
[ "$(grep -c ping "$work/stream")" -ge 2 ] || fail "no heartbeat in 17 seconds"
passed "a stream arrives as it is sent, with a heartbeat every 15 seconds"

# Read whole: with `grep -q`, which stops at the first match, nginx dies of its closed pipe now and then, and `pipefail`
# makes that a failure.
installed=$(docker exec "$name-nginx" nginx -T 2>/dev/null)
[[ $installed == *'events/stream|mcp)'* ]] || fail "/mcp is not a stream location"
answer=$(from 127.0.0.2 -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
        "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}' "https://$domain/mcp")
[[ $answer == *'"serverInfo"'* ]] || fail "MCP does not answer: $answer"
passed "MCP answers"

# An agent sends a file to an address that MCP gives, and nobody who reads the logs could.
from 127.0.0.2 -o /dev/null -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    -d '{"title":"with a file"}' "https://$domain/api/v1/workspaces/casa/cards"
upload=$(from 127.0.0.2 -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
    -H 'Accept: application/json, text/event-stream' -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
        "name":"attach_file","arguments":{"card":"CAS-1"}}}' "https://$domain/mcp" | grep -o "https://$domain/upload/[^/]*/")
[ -n "$upload" ] || fail "MCP gives no address to send files to"
answer=$(from 127.0.0.2 -X PUT --data-binary 'line one' "${upload}note.txt")
[[ $answer == *'text/plain'*'note.txt'* ]] || fail "a file does not arrive: $answer"
grep -q 'proxy_request_buffering off' <<<"$(sed -n '/location ^~ \/upload\/ {/,/}/p' <<<"$installed")" ||
    fail "/upload/ waits for the whole file"
secret=$(basename "$upload")
# logged <text>: whether nginx has written it anywhere. Reads to the end: with pipefail, a grep -q that stops at what
# it finds would make a yes look like a no.
logged() {
    { docker logs "$name-nginx" 2>&1; docker exec "$name-nginx" sh -c 'cat $(find /var/log/nginx -type f)' </dev/null 2>/dev/null; } |
        grep -F -- "$1" >/dev/null
}
logged '/api/v1/workspaces/casa/cards' || fail "no request is logged, so this shows nothing"
if logged "$secret"; then fail "an upload address is in nginx's log"; fi
passed "a file reaches an upload address, which is in no log"

# A person signs in, and / is the app's for them alone.
jar=(-b /tmp/jar -c /tmp/jar)
csrf=$(from 127.0.0.2 "${jar[@]}" "https://$domain/login" | grep -o 'name="csrf"[^>]*value="[^"]*"' | sed -n '1{s/.*value="//; s/"$//; p}')
from 127.0.0.2 "${jar[@]}" -o /dev/null -H 'CF-Connecting-IP: 198.51.100.3' --data-urlencode "csrf=$csrf" \
    -d username=ana --data-urlencode 'password=a test password' "https://$domain/login"
answer=$(get / "${jar[@]}")
[[ $answer == 'HTTP/2 303'*'location: /w/casa/board'* ]] || fail "/ is not the app's for somebody signed in: $answer"
answer=$(get /)
[[ $answer == 'HTTP/2 200'*'<h1>'* ]] || fail "/ is not the site's for a visitor"
etag=$(sed -n 's/^etag: //p' <<<"$answer")
[[ $(get / -H "If-None-Match: $etag") == 'HTTP/2 304'* ]] || fail "a page that has not changed is sent again"
[[ $(get / "${jar[@]}" -H "If-None-Match: $etag") == 'HTTP/2 303'* ]] || fail "a browser that kept the site's / never sees the app's"
[[ $(get /w/casa/board "${jar[@]}") == 'HTTP/2 200'* ]] || fail "the board"
for path in /pt-br/ /es/; do
    [[ $(get "$path" "${jar[@]}") == 'HTTP/2 200'* ]] || fail "$path is not for somebody signed in"
done
passed "login, and / is the app's with a session and the site's without"

live=$(from 127.0.0.2 "${jar[@]}" -N -m 3 "https://$domain/w/casa/events" &
    sleep 1
    from 127.0.0.2 -o /dev/null -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
        -d '{"title":"seen live"}' "https://$domain/api/v1/workspaces/casa/cards"
    wait) || true
[[ $live == *$'\ndata:'* ]] || fail "a change does not reach an open page: $live"
passed "a change reaches an open page while it is open"

# Last, since nothing answers after it.
docker stop "$name" >/dev/null
[[ $(get /healthz) == 'HTTP/2 502'* ]] || fail "feedme still answers"
from 127.0.0.2 -o /dev/null -X PUT --data-binary x "${upload}late.txt" || true
logged '/healthz' || fail "nginx does not log that feedme does not answer, so this shows nothing"
if logged "$secret"; then fail "an upload address is in nginx's log of errors"; fi
passed "nor is it logged when feedme does not answer"
