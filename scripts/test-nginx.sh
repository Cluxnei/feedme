#!/bin/bash
# Tests deploy/nginx/feedme.conf in front of feedme, in one network namespace of their own.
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

mkdir -p "$work"/{conf.d,snippets,acme/.well-known/acme-challenge}
chmod 755 "$work"
echo challenge-answer >"$work/acme/.well-known/acme-challenge/token"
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
        -v "$work/snippets:/etc/nginx/snippets:ro" -v "$work/acme:/var/www/certbot:ro" "${certificate[@]}" \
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
begin=$(from 127.0.0.2 -N -m 2 -H "Authorization: Bearer $token" "$stream" || true)
[[ $begin == *ping* ]] || fail "the stream is buffered"
both=$(from 127.0.0.2 -N -m 17 -H "Authorization: Bearer $token" "$stream" || true)
[ "$(grep -c ping <<<"$both")" -ge 2 ] || fail "no heartbeat in 17 seconds"
passed "a stream arrives as it is sent, with a heartbeat every 15 seconds"
docker exec "$name-nginx" nginx -T 2>/dev/null | grep -q 'events/stream|mcp)' || fail "/mcp is not a stream location"
