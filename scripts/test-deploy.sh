#!/bin/bash
# Tests deploy/ the way it runs on the host: an Ubuntu container with sshd and the forced command, a
# local registry, and this machine's Docker. Usage: scripts/test-deploy.sh <feedme image> [part]
#
# Most of it is waiting, for versions that never answer. So it is in parts, each with a host, a registry and ports of
# its own, that run at the same time: without a part, all of them do.
set -euo pipefail
cd "$(dirname "$0")/.."
image=$1 part=${2:-}
parts=(deploys interrupted restores)
case $part in
    '') exec scripts/side-by-side.sh "${parts[@]/#/scripts/test-deploy.sh $image }" ;;
    deploys) port=18950 ;;
    interrupted) port=18951 ;;
    restores) port=18952 ;;
    *) echo "the parts are: ${parts[*]}" >&2; exit 2 ;;
esac
name=feedme-deploy-test-$part
ssh_port=$((port + 100)) registry_port=$((port + 200))
registry=localhost:$registry_port/feedme
work=$(mktemp -d)

cleanup() {
    status=$?
    if [ "$status" != 0 ]; then
        docker exec "$name-server" bash -c 'tail -n 40 /home/ubuntu/apps/feedme/logs/*.log | tail -n 80' || true
    fi
    docker rm -f "$name-server" "$name-registry" "$name-neighbour" "$name-feedme-1" >/dev/null 2>&1 || true
    docker volume rm "${name}_data" >/dev/null 2>&1 || true
    docker network rm "${name}_default" >/dev/null 2>&1 || true
    docker image ls --digests --format '{{.Repository}}@{{.Digest}}' "$registry" |
        xargs -r docker image rm -f >/dev/null 2>&1 || true
    rm -rf "$work"
    exit "$status"
}
trap cleanup EXIT

passed() { echo "ok: $*"; }
fail() { echo "FAILED: $*" >&2; exit 1; }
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

# --- The host ----------------------------------------------------------------------------------------

ssh-keygen -q -t ed25519 -N '' -f "$work/key"
docker build -q -t "$name-server" - >/dev/null <<'DOCKERFILE' &
FROM ubuntu:26.04
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends openssh-server curl procps >/dev/null \
    && mkdir -p /run/sshd
COPY --from=docker:29-cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=docker:29-cli /usr/local/libexec/docker/cli-plugins/docker-compose /usr/local/libexec/docker/cli-plugins/docker-compose
DOCKERFILE
server_build=$!
docker run -d --name "$name-registry" -p "127.0.0.1:$registry_port:5000" registry:3 >/dev/null
# Somebody else's container and dangling image, which nothing here may touch.
docker run -d --name "$name-neighbour" busybox:1.37 sleep 3600 >/dev/null
dangling=$(printf 'FROM busybox:1.37\nLABEL neighbour=%s\n' "$part-$RANDOM" | docker build -q -)
neighbour=$(docker inspect -f '{{.State.StartedAt}}' "$name-neighbour")

# --- Releases ----------------------------------------------------------------------------------------

python_image=$(sed -n 's/^FEEDME_SQLITE_IMAGE=//p' deploy/bin/feedme-ctl)
for _ in $(seq 50); do curl -fs -o /dev/null "http://localhost:$registry_port/v2/" && break; sleep 0.2; done
declare -A releases
# release <version> <label>, with a Dockerfile on stdin. An image is one part's alone, as each removes its own.
release() {
    docker build -q -t "$registry:$1" --label "org.opencontainers.image.version=$2" --label "part=$part" - >/dev/null
    docker push -q "$registry:$1" >/dev/null
    releases[$1]=$registry@$(docker buildx imagetools inspect "$registry:$1" --format '{{.Manifest.Digest}}')
    docker image rm "$registry:$1" >/dev/null
}
release 1.0.0 1.0.0 <<<"FROM $image"
release 1.1.0 1.1.0 <<<"FROM $image"$'\nLABEL release=second'
# It never answers. Nor does `sleep` stop when asked, as the first process of a container: without the signal, each
# rollback would wait for the whole of stop_grace_period.
release 1.2.0 1.2.0 <<<$'FROM busybox:1.37\nSTOPSIGNAL SIGKILL\nENTRYPOINT ["sleep", "3600"]'
# One migration committed, with damage, and the next one fails.
release 1.3.0 1.3.0 <<DOCKERFILE
FROM $python_image
USER 65532:65532
ENTRYPOINT ["python3", "-c", "import sqlite3; d = sqlite3.connect('/data/platform.db'); d.execute(\"INSERT INTO schema_migrations VALUES ('9000_bad', 0)\"); d.execute('CREATE TABLE left_behind (x)'); d.commit(); raise SystemExit('migration 9001 failed')"]
DOCKERFILE
for version in 1.4.0 1.5.0 1.6.0 1.7.0; do
    release "$version" "$version" <<<"FROM $image"$'\nLABEL release='"$version"
done
release 9.0.0 0.9.0 <<<"FROM $image"$'\nLABEL release=mislabelled'

wait "$server_build"
docker run -d --name "$name-server" --network host -v /var/run/docker.sock:/var/run/docker.sock \
    "$name-server" /usr/sbin/sshd -D -e -p "$ssh_port" -o ListenAddress=127.0.0.1 >/dev/null
docker exec -i "$name-server" bash -c 'mkdir -p /home/ubuntu/apps/feedme && tar -xC /home/ubuntu/apps/feedme' \
    < <(tar -cC deploy compose.yaml env.example bin)
docker exec -i "$name-server" bash -euc '
    groupadd -fg "$(stat -c %g /var/run/docker.sock)" dockerhost
    usermod -aG "$(stat -c %g /var/run/docker.sock)" -p "*" ubuntu
    cd /home/ubuntu
    { sed "s/^FEEDME_PORT=.*/FEEDME_PORT='"$port"'/; s/^FEEDME_KEEP_BACKUPS=.*/FEEDME_KEEP_BACKUPS=2/
           s/^FEEDME_HEALTH_TIMEOUT=.*/FEEDME_HEALTH_TIMEOUT=10/" apps/feedme/env.example
      echo "FEEDME_PROJECT='"$name"'"; echo "FEEDME_REPOSITORY='$registry'"; } >apps/feedme/.env
    mkdir -p .ssh
    { printf "restrict,command=\"/home/ubuntu/apps/feedme/bin/feedme-ctl ssh\" "; cat; } >.ssh/authorized_keys
    chmod 700 .ssh; chmod 600 .ssh/authorized_keys; chown -R ubuntu:ubuntu .
' <"$work/key.pub"
for _ in $(seq 50); do ssh-keyscan -p "$ssh_port" 127.0.0.1 2>/dev/null | grep -q . && break; sleep 0.2; done
# The host key is pinned under an alias, as the workflow does it.
docker exec "$name-server" cat /etc/ssh/ssh_host_ed25519_key.pub | sed 's/^/feedme /' >"$work/known_hosts"

key_ssh() {
    ssh -F none -i "$work/key" -p "$ssh_port" -o IdentitiesOnly=yes -o BatchMode=yes \
        -o StrictHostKeyChecking=yes -o "UserKnownHostsFile=$work/known_hosts" -o HostKeyAlias=feedme \
        "${ssh_options[@]}" ubuntu@127.0.0.1 "$@"
}
ssh_options=()
deploy() { key_ssh "deploy $1 ${releases[$1]}"; }
# As the person who has the host.
ctl() { docker exec -u ubuntu -w /home/ubuntu/apps/feedme "$name-server" bin/feedme-ctl "$@"; }
host() { docker exec -u ubuntu -w /home/ubuntu/apps/feedme "$name-server" bash -c "$1"; }
feedme() { docker exec -i "$name-feedme-1" /feedme "$@"; }
add_agent() { feedme admin create-agent --workspace casa --name "$1" --as ana >/dev/null; }
# agents [file]: the agents in the running database, or in a backup
agents() {
    host "cat ${1:-/dev/null}" | docker run --rm -i --user 65532:65532 -v "${name}_data:/data" \
        "$python_image" python3 -c '
import io, sqlite3, sys, tarfile
data = sys.stdin.buffer.read()
database = sqlite3.connect(":memory:" if data else "/data/platform.db")
if data: database.deserialize(tarfile.open(fileobj=io.BytesIO(data)).extractfile("platform.db").read())
assert database.execute("PRAGMA integrity_check").fetchone() == ("ok",)
print(" ".join(sorted(row[0] for row in database.execute("SELECT name FROM agents"))))'
}
running() { docker inspect -f '{{.Config.Image}} {{.State.Status}}' "$name-feedme-1"; }
runs() { [ "$(running)" = "${releases[$1]} running" ] || fail "$1 is not what runs: $(running)"; }
in_volume() { docker run --rm --user 65532:65532 -v "${name}_data:/data" "$python_image" "$@"; }
volume_has() { docker run --rm -v "${name}_data:/data:ro" "$python_image" test -s "/data/$1"; }
# A replaced database that cannot be archived, and the way out that docs/operations.md gives.
plant_damaged() { in_volume sh -c 'echo the only copy >/data/replaced.db'; }
damaged_is_there() { [ "$(in_volume cat /data/replaced.db)" = 'the only copy' ] || fail "the only copy was lost"; }
take_damaged_out() {
    host 'rm -rf backups/damaged.db; docker compose cp feedme:/data/replaced.db backups/damaged.db' >/dev/null 2>&1
    [ "$(host 'cat backups/damaged.db')" = 'the only copy' ] || fail "the damaged database was not copied out"
    docker run --rm --volume "${name}_data:/data" busybox:1.37 sh -c 'rm -rf /data/replaced.db*'
}
# first_deploy: 1.0.0, with a person, a workspace and an agent
first_deploy() {
    succeeds 'running 1.0.0' deploy 1.0.0
    runs 1.0.0
    echo 'a test password' | feedme admin init --username ana --workspace casa >/dev/null
    add_agent first
}

# The parts are functions that are not indented, for the Python in them.

# --- What the key can do -----------------------------------------------------------------------------

deploys() {
digest=${releases[1.0.0]}
for request in '' 'bash -i' 'id' 'backup' 'restore x' "deploy latest $digest" "deploy v1.0.0 $digest" \
    "deploy 1.0 $digest" "deploy 01.0.0 $digest" "deploy --allow-downgrade 1.0.0 $digest" \
    "deploy 1.0.0 $digest; id" "deploy 1.0.0 $digest"$'\nid' "deploy 1.0.0\$(id) $digest" \
    "deploy ../../x $digest" "deploy 1.0.0 $registry:1.0.0" "deploy 1.0.0 ${digest%?}" \
    "deploy 1.0.0 busybox@${digest#*@}" "deploy 1.0.0 ghcr.io/someone/else@${digest#*@}" \
    'site back' "site --allow-downgrade 1.0.0 ${digest#*@}" "site 1.0.0 ${digest#*@}; id" "site 1.0.0 $digest"; do
    refuses 'feedme: refused' key_ssh "$request"
done
host '[ ! -e logs ]' || fail "a refused request got past the check"
ssh_options=(-o ExitOnForwardFailure=yes -W 127.0.0.1:"$ssh_port")
refuses 'prohibited' key_ssh
ssh_options=(-tt)
refuses 'PTY allocation request failed' key_ssh id
ssh_options=()
# The site has a test of its own, scripts/test-site.sh. Here, only that the key gets to it.
refuses 'there is no directory for the site' key_ssh "site 1.0.0 ${digest#*@}"
passed "the deploy key runs nothing but a valid deploy"
sed 's/ [^ ]*$/ AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/; s/ssh-ed25519 .* /ssh-ed25519 /' \
    "$work/known_hosts" >"$work/other"
cp "$work/known_hosts" "$work/good"; cp "$work/other" "$work/known_hosts"
refuses 'Host key verification failed' deploy 1.0.0
cp "$work/good" "$work/known_hosts"
passed "another host key is refused"

# order <a> <b>: a is older than b, and not the other way round.
order() {
    host "export LC_ALL=C; eval \"\$(sed -n '/^older() {/,/^}/p' bin/feedme-ctl)\"
        older $1 $2 && ! older $2 $1 && ! older $1 $1" || fail "$1 should be older than $2"
}
order 1.0.0-rc.1 1.0.0-rc.2
order 1.0.0-rc.2 1.0.0
order 1.0.0-rc.1 1.0.0
order 1.0.0-rc.2 1.0.0-rc.10
order 1.0.0 1.0.1-rc.1
order 1.9.0 1.10.0
passed "versions are in order, pre-releases before their release"

# --- Deploys -----------------------------------------------------------------------------------------

refuses 'no previous version to go back to' deploy 1.2.0
host 'grep -qx FEEDME_IMAGE= .env && docker compose down && docker compose down --volumes' ||
    fail "docker compose down, after a failed first deploy"
[ -z "$(docker ps -aq --filter "name=$name-feedme-1")" ] || fail "down left the container"
passed "a failed first deploy can be taken down"

first_deploy
passed "first deploy"

settings=$(docker inspect -f '{{.HostConfig.ReadonlyRootfs}} {{.HostConfig.CapDrop}} {{.HostConfig.SecurityOpt}} {{.HostConfig.Memory}} {{.HostConfig.PortBindings}} {{.HostConfig.LogConfig.Config}}' "$name-feedme-1")
[ "$settings" = "true [ALL] [no-new-privileges:true] 402653184 map[3000/tcp:[{127.0.0.1 $port}]] map[max-file:3 max-size:10m]" ] ||
    fail "the container's limits: $settings"
passed "the container is confined"

# Writes go on during the backup, and the newest are only in the -wal.
(for n in $(seq 12); do add_agent "during-$n"; done) &
writer=$!
succeeds 'backup: backups/daily-' ctl backup
wait "$writer"
backup=$(host 'ls backups/daily-*-1.0.0.tar.gz')
[[ $(agents "$backup") == *first* ]] || fail "the backup misses an agent"
# Each with the file of its workspace, whole.
host "cat $backup" | docker run --rm -i "$python_image" python3 -c '
import io, sqlite3, sys, tarfile
backup = tarfile.open(fileobj=io.BytesIO(sys.stdin.buffer.read()))
files = [name for name in backup.getnames() if name.startswith("workspaces/")]
assert len(files) == 1, files
database = sqlite3.connect(":memory:")
database.deserialize(backup.extractfile(files[0]).read())
assert database.execute("PRAGMA integrity_check").fetchone() == ("ok",)' || fail "the backup misses the workspace"
passed "backup while feedme runs and is written to"

# As the standard input of a shell, which goes on with what comes after.
rest=$(printf 'bin/feedme-ctl backup\nbin/feedme-ctl status\necho the rest ran\n' |
    docker exec -i -u ubuntu -w /home/ubuntu/apps/feedme "$name-server" bash -s)
[[ $rest == *'backup: backups/daily-'*'the rest ran'* ]] || fail "it read the script that called it: $rest"
passed "a script that calls it goes on"

started=$(docker inspect -f '{{.State.StartedAt}}' "$name-feedme-1")
succeeds 'already running 1.0.0' deploy 1.0.0
[ "$started" = "$(docker inspect -f '{{.State.StartedAt}}' "$name-feedme-1")" ] || fail "it restarted"
passed "deploying what runs changes nothing"

deploy 1.1.0 >"$work/one" & one=$!
deploy 1.1.0 >"$work/two" & two=$!
wait "$one" || true
wait "$two" || true
# The other one waits its turn, and gives up after a minute, which happens on a slow machine.
cat "$work/one" "$work/two" >"$work/both"
if [ "$(grep -c 'feedme: starting 1.1.0' "$work/both")" != 1 ] ||
    ! grep -q 'feedme: running 1.1.0' "$work/both" ||
    ! grep -qE 'already running 1.1.0|another deploy, backup or restore is running' "$work/both"; then
    fail "the deploys were not one at a time: $(cat "$work/both")"
fi
runs 1.1.0
[[ $(agents) == *first* ]] || fail "the upgrade lost data"
passed "a good deploy, and one at a time"

refuses 'refused: 1.0.0 is older than 1.1.0' deploy 1.0.0
refuses 'refused: the image is not version 9.0.0' deploy 9.0.0
runs 1.1.0
passed "a downgrade and a wrong version are refused"

add_agent before-unhealthy
refuses 'rolled back to 1.1.0, which is healthy' deploy 1.2.0
runs 1.1.0
[[ $(agents) == *before-unhealthy* ]] || fail "the rollback lost data"
passed "an unhealthy version is rolled back"

# A database replaced earlier, still waiting to be archived: the rollback needs its place, not its loss.
in_volume python3 -c "
import glob, os, sqlite3
os.makedirs('/data/replaced.db/workspaces')
for file in ['platform.db'] + glob.glob('workspaces/*.db', root_dir='/data'):
    sqlite3.connect('/data/' + file).backup(sqlite3.connect('/data/replaced.db/' + file))"
add_agent before-migration
refuses 'put back the copy from before' deploy 1.3.0
runs 1.1.0
[[ $(agents) == *before-migration* ]] || fail "the restored database misses the last write"
if docker run --rm -v "${name}_data:/data:ro" "$python_image" ls /data | grep -vx 'platform.db\(-wal\|-shm\)\?\|workspaces\|\.lock'; then
    fail "files left in the volume"
fi
! docker run --rm --user 65532:65532 -v "${name}_data:/data" "$python_image" python3 -c \
    'import sqlite3; print(sqlite3.connect("/data/platform.db").execute("SELECT name FROM sqlite_schema").fetchall())' |
    grep -q left_behind || fail "the failed migration is still in the database"
[ "$(host 'ls backups/replaced-* | wc -l')" = 2 ] || fail "a replaced database was not archived"
[[ $(agents "$(host 'ls backups/replaced-* | head -n 1')") == *before-unhealthy* &&
    $(agents "$(host 'ls backups/replaced-* | head -n 1')") != *before-migration* ]] ||
    fail "the database replaced earlier was lost"
[[ $(agents "$(host 'ls backups/replaced-* | tail -n 1')") == *before-migration* ]] ||
    fail "the migrated database was not archived"
passed "a failed migration is rolled back, database included, and an older replaced one kept"

# break_command <command> <condition>: on the host, it fails when the condition holds, until mended.
# feedme-ctl looks in /usr/local/sbin first.
break_command() {
    docker exec -i "$name-server" bash -c "cat >/usr/local/sbin/$1 && chmod 755 /usr/local/sbin/$1" <<BROKEN
#!/bin/bash
if $2; then echo "broken by the test" >&2; exit 125; fi
PATH=/usr/local/bin:/usr/bin:/bin exec $1 "\$@"
BROKEN
}
mend() { docker exec "$name-server" rm "/usr/local/sbin/$1"; }
# stopped_at <version>: it runs nothing, and the deploy of that version is still there to be resolved.
stopped_at() {
    [ "$(running)" = "${releases[$1]} exited" ] || fail "it did not stop there: $(running)"
    host "grep -q '^$1 ' deploying && grep -qx FEEDME_VERSION=$1 .env" || fail "it did not stay at $1"
    [ -z "$(host 'ls -A | grep "^\.env\."')" ] || fail "left a half-written .env"
}
migrated() {
    [[ $(in_volume python3 -c 'import sqlite3; print(sqlite3.connect("/data/platform.db").execute("SELECT name FROM sqlite_schema").fetchall())') == *left_behind* ]]
}

add_agent before-broken-docker
# shellcheck disable=SC2016 # it is for the shell over there
break_command docker '[ "${*: -2:1}" = exists ] && [ -e /home/ubuntu/apps/feedme/deploying ]'
refuses 'CANNOT TELL WHETHER 1.3.0 MIGRATED THE DATABASE' deploy 1.3.0
stopped_at 1.3.0
if ! volume_has undo.db || ! migrated; then fail "it changed the databases"; fi
refuses 'cannot tell whether there is a replaced.db' ctl resolve back
refuses 'cannot tell whether there is an undo.db' ctl resolve keep
stopped_at 1.3.0
volume_has undo.db || fail "the database from before was lost"
mend docker
succeeds 'put back the copy from before' ctl resolve back
runs 1.1.0
[[ $(agents) == *before-broken-docker* ]] || fail "the restored database misses the last write"
! migrated || fail "the failed migration is still in the database"
passed "a rollback that cannot see the volume starts nothing, and can be finished"

add_agent before-broken-env
# shellcheck disable=SC2016 # it is for the shell over there
break_command mv '[ "${*: -1}" = .env ] && grep -qx FEEDME_VERSION=1.1.0 "${*: -2:1}"'
refuses 'COULD NOT GO BACK TO 1.1.0' deploy 1.3.0
stopped_at 1.3.0
mend mv
succeeds 'rolled back to 1.1.0' ctl resolve back
runs 1.1.0
host "grep -qx FEEDME_PORT=$port .env" || fail "a setting was lost"
[[ $(agents) == *before-broken-env* ]] || fail "the restored database misses the last write"
! migrated || fail "the failed migration is still in the database"
passed "a rollback that cannot write .env starts nothing, and can be finished"

docker stop "$name-feedme-1" >/dev/null
host "echo '1.2.0 ${releases[1.2.0]} 1.1.0 ${releases[1.1.0]} -' >deploying"
succeeds 'interrupted' deploy 1.1.0
runs 1.1.0
passed "a deploy interrupted before the new version started is finished first"
}

# --- Interrupted deploys -----------------------------------------------------------------------------

interrupted() {
first_deploy
succeeds 'running 1.1.0' deploy 1.1.0

# interrupt <version>: deploys it and kills feedme-ctl once the new version runs. Then the new version
# migrates, as far as feedme-ctl can tell, and takes a write.
interrupt() {
    deploy "$1" >/dev/null 2>&1 & local deploying=$!
    until [ "$(running 2>/dev/null)" = "${releases[$1]} running" ]; do sleep 0.1; done
    docker exec "$name-server" pkill -KILL -f "feedme-ctl deploy $1"
    wait "$deploying" || true
    host '[ -e deploying ]' || fail "the deploy was over before it could be interrupted"
    for _ in $(seq 100); do curl -fs -o /dev/null "http://127.0.0.1:$port/healthz" && break; sleep 0.2; done
    docker run --rm --user 65532:65532 -v "${name}_data:/data" "$python_image" python3 -c "
import sqlite3
database = sqlite3.connect('/data/platform.db', timeout=30)
database.execute('INSERT INTO schema_migrations VALUES (?, 0)', ('9000_$1',))
database.commit()"
    add_agent "written-on-${1//./-}"
}

interrupt 1.4.0
# A crash: Docker does not restart what `docker kill` stopped.
docker run --rm --privileged --pid host busybox:1.37 \
    kill -9 "$(docker inspect -f '{{.State.Pid}}' "$name-feedme-1")"
for _ in $(seq 100); do [ "$(docker inspect -f '{{.RestartCount}}' "$name-feedme-1")" = 0 ] || break; sleep 0.2; done
[ "$(docker inspect -f '{{.RestartCount}}' "$name-feedme-1")" != 0 ] || fail "it did not restart"
succeeds 'running 1.5.0' deploy 1.5.0
runs 1.5.0
[[ $(agents) == *written-on-1-4-0* ]] || fail "finishing an interrupted deploy lost writes"
passed "an interrupted deploy that served, and restarted, keeps its writes"

interrupt 1.6.0
docker stop "$name-feedme-1" >/dev/null
refuses 'a person has to choose' deploy 1.7.0
refuses 'a person has to choose' deploy 1.7.0
[ "$(running)" = "${releases[1.6.0]} exited" ] || fail "it did not stop there: $(running)"
if ! volume_has undo.db || ! volume_has platform.db || ! host '[ -e deploying ]'; then
    fail "it did not keep both databases"
fi
[[ $(agents) == *written-on-1-6-0* ]] || fail "it changed the database"
plant_damaged
refuses 'stopped, with nothing changed' ctl resolve back
damaged_is_there
if ! volume_has undo.db || ! host '[ -e deploying ]'; then fail "resolve back changed something"; fi
take_damaged_out
succeeds 'rolled back to 1.5.0' ctl resolve back
runs 1.5.0
[[ $(agents) != *written-on-1-6-0* && $(agents) == *written-on-1-4-0* ]] || fail "back is not the database from before"
[[ $(agents "$(host 'ls backups/replaced-* | tail -n 1')") == *written-on-1-6-0* ]] || fail "back lost the writes"

interrupt 1.6.0
docker stop "$name-feedme-1" >/dev/null
refuses 'a person has to choose' deploy 1.7.0
succeeds 'kept 1.6.0, which is healthy' ctl resolve keep
runs 1.6.0
[[ $(agents) == *written-on-1-6-0* ]] || fail "keep lost the writes"
[[ $(agents "$(host 'ls backups/undo-* | tail -n 1')") != *written-on-1-6-0* ]] || fail "keep lost the database from before"
refuses 'nothing to choose' ctl resolve keep
succeeds 'running 1.7.0' deploy 1.7.0
passed "an interrupted deploy that does not answer is left to a person, who can keep it or go back"
}

# --- Restore -----------------------------------------------------------------------------------------

restores() {
first_deploy
succeeds 'backup: backups/daily-' ctl backup
backup=$(host 'ls backups/daily-*-1.0.0.tar.gz')
succeeds 'running 1.6.0' deploy 1.6.0
succeeds 'running 1.7.0' deploy 1.7.0
add_agent before-migration

host "head -c 3000 $backup >backups/cut.tar.gz; echo no | gzip >backups/other.db.gz"
refuses 'not usable: nothing was changed' ctl restore backups/cut.tar.gz
refuses 'not usable: nothing was changed' ctl restore backups/other.db.gz
plant_damaged
started=$(docker inspect -f '{{.State.StartedAt}}' "$name-feedme-1")
refuses 'stopped, with nothing changed' ctl restore "$backup"
refuses 'stopped, with nothing changed' ctl deploy --allow-downgrade 1.0.0 "${releases[1.0.0]}"
damaged_is_there
# Nor by the tool itself, whoever calls it.
docker exec -i "$name-server" cat /home/ubuntu/apps/feedme/bin/sqlite-tool.py >"$work/tool.py"
refuses 'there is a replaced.db already' in_volume python3 -c "$(<"$work/tool.py")" swap feedme.db
damaged_is_there
runs 1.7.0
[ "$started" = "$(docker inspect -f '{{.State.StartedAt}}' "$name-feedme-1")" ] || fail "feedme was stopped"
take_damaged_out
passed "a replaced database that cannot be archived is never overwritten"
succeeds "restored" ctl restore "$backup"
runs 1.7.0
[[ $(agents) == *first* && $(agents) != *before-migration* ]] || fail "the backup is not what runs"
[[ $(agents "$(host 'ls backups/replaced-* | tail -n 1')") == *before-migration* ]] ||
    fail "the replaced database was not kept"
succeeds "healthy" ctl status
passed "restore, keeping the database it replaced"

# A backup of feedme 1 is one database. It is converted as feedme starts, and what it replaced goes back in its place.
before=$(agents)
docker exec -i -u ubuntu -w /home/ubuntu/apps/feedme "$name-server" sh -c 'cat >backups/old.db.gz' \
    <tests/released/v1.2.0/feedme.db.gz
succeeds "restored" ctl restore backups/old.db.gz
runs 1.7.0
[ "$(agents | wc -w)" = 6 ] || fail "not all agents of feedme 1 are there: $(agents)"
volume_has feedme.v1.db || fail "the database of feedme 1 was not kept"
[ "$(feedme admin status | head -n 1)" = "2 workspaces" ] || fail "$(feedme admin status)"
replaced=$(host 'ls backups/replaced-*.tar.gz | tail -n 1')
succeeds "restored" ctl restore "$replaced"
[ "$(agents)" = "$before" ] || fail "going back from it lost data"
passed "a backup of feedme 1 is restored and converted"

# One workspace whose file is damaged keeps nobody from their backups, nor from the deploys below.
feedme admin create-workspace --slug broken --as ana >/dev/null
docker stop "$name-feedme-1" >/dev/null
in_volume python3 -c "
import os, sqlite3
id, = sqlite3.connect('/data/platform.db').execute(\"SELECT id FROM workspaces WHERE slug = 'broken'\").fetchone()
open(f'/data/workspaces/{id}.db', 'w').write('damaged')
[os.remove(f'/data/workspaces/{id}.db{end}') for end in ('-wal', '-shm') if os.path.exists(f'/data/workspaces/{id}.db{end}')]"
docker start "$name-feedme-1" >/dev/null
for _ in $(seq 100); do curl -fs -o /dev/null "http://127.0.0.1:$port/healthz" && break; sleep 0.2; done
damaged=$(ctl backup 2>&1) || fail "a damaged workspace stops the backup: $damaged"
[[ $damaged == *"IS DAMAGED"*"backup: backups/daily-"* ]] || fail "it does not tell of a damaged workspace: $damaged"
passed "a damaged workspace is told of, and the others are backed up"

# --- Attached files ----------------------------------------------------------------------------------

token=$(feedme admin create-agent --workspace casa --name filer --as ana 2>/dev/null)
agent() {
    docker exec -i -e FEEDME_URL=http://127.0.0.1:3000 -e FEEDME_TOKEN="$token" "$name-feedme-1" /feedme "$@"
}
card=$(agent card create Files --json | grep -o '"key":"[^"]*"' | head -n 1 | cut -d '"' -f 4)
# attach <name>: prints the file's id. Its author has one too, in the same answer.
attach() {
    printf 'content of %s' "$1" | agent card attach "$card" - --name "$1" --json |
        python3 -c 'import json, sys; print(json.load(sys.stdin)["items"][0]["id"])'
}
one=$(attach one.txt)
succeeds 'files: 1 new' ctl backup
two=$(attach two.txt)
succeeds 'files: 1 new' ctl backup
succeeds 'files: 0 new' ctl backup
backup=$(host 'ls backups/daily-* | tail -n 1')
agent attachment remove "$one" >/dev/null
# The damaged workspace is told of, and the files of the others are deleted.
refuses 'files were deleted, and not all of the workspace' feedme admin delete-removed-files
[ -z "$(in_volume find /data/files -name "$one")" ] || fail "the file is still in the volume"
# It leaves the copy later than the volume, and comes back with a database that knows it.
succeeds 'files: 0 new' ctl backup
host "ls backups/files-removed/*/$one" >/dev/null || fail "the copy of the removed file is gone"
succeeds "restored" ctl restore "$backup"
for file in "$one:one.txt" "$two:two.txt"; do
    [ "$(agent attachment get "${file%%:*}" -o -)" = "content of ${file#*:}" ] || fail "${file#*:} did not come back"
done
passed "backups copy each file once, and a restore brings back the ones that are gone"

# --- A person's downgrade, and a dropped connection --------------------------------------------------

succeeds 'running 1.0.0' ctl deploy --allow-downgrade 1.0.0 "${releases[1.0.0]}"
runs 1.0.0
passed "a person can go back a version"
ssh_options=(-n)
deploy 1.7.0 >"$work/dropped" 2>&1 & dropped=$!
until grep -q pulling "$work/dropped"; do sleep 0.1; done
kill "$dropped"
for _ in $(seq 60); do host 'grep -q "^FEEDME_VERSION=1.7.0" .env && [ ! -e deploying ]' && break; sleep 0.5; done
runs 1.7.0
succeeds "healthy" ctl status
passed "a deploy outlives its connection"
}

"$part"

# --- What each part left alone -----------------------------------------------------------------------

for _ in 1 2; do ctl backup >/dev/null; sleep 1; done
[ "$(host 'ls backups/daily-* | wc -l')" = 2 ] || fail "old backups were not removed"
[ "$(docker image ls --digests -q "$registry" | wc -l)" -le 2 ] || fail "old images were not removed"
docker image inspect "$dangling" >/dev/null || fail "an image that is not feedme's was removed"
[ "$neighbour" = "$(docker inspect -f '{{.State.StartedAt}}' "$name-neighbour")" ] || fail "the neighbour restarted"
docker image rm "$dangling" >/dev/null
passed "old backups and images removed, the neighbours untouched"
