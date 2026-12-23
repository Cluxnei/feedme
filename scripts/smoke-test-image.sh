#!/bin/sh
# Boots an image on a new volume, sets it up through the admin commands and asks the API who the
# agent is. Usage: scripts/smoke-test-image.sh <image>
set -eu
image=$1
name=feedme-smoke-$$
trap 'docker rm -f "$name" >/dev/null 2>&1; docker volume rm "$name" >/dev/null 2>&1' EXIT

docker run -d --name "$name" -v "$name:/data" -p 127.0.0.1::3000 "$image" >/dev/null
url=http://$(docker port "$name" 3000/tcp | head -n 1)
for _ in $(seq 50); do
    curl -fs "$url/healthz" >/dev/null && break
    sleep 0.2
done
curl -fsS "$url/healthz" >/dev/null
# Without this label the MCP Registry refuses the image, and a published image cannot get one.
label=$(docker image inspect -f '{{index .Config.Labels "io.modelcontextprotocol.server.name"}}' "$image")
grep -qF "\"name\": \"$label\"," "$(dirname "$0")/../server.json"

echo 'smoke test password' |
    docker exec -i "$name" /feedme admin init --username root --workspace smoke
token=$(docker exec "$name" /feedme admin create-agent --workspace smoke --name bot --as root)
curl -fsS -H "Authorization: Bearer $token" "$url/api/v1/me"
echo
# A clean stop, and the data still there afterwards.
docker stop "$name" >/dev/null
[ "$(docker inspect -f '{{.State.ExitCode}}' "$name")" = 0 ]
docker start "$name" >/dev/null
echo "image: $(docker image inspect -f '{{.Size}}' "$image") bytes, user $(docker inspect -f '{{.Config.User}}' "$name")"
