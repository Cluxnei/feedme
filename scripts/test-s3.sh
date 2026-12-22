#!/bin/bash
# Runs the tests of attached files again, with the files in a real S3 service in a container: versitygw,
# which is small and keeps objects as plain files. Only for tests: it says nothing about what to run feedme with.
set -euo pipefail
cd "$(dirname "$0")/.."
# versitygw v1.12.0
image=versity/versitygw@sha256:6c597c8e9f7aa4ea25ebc1c414349949d1b385a08eac84705e1ec2a876bb8158
name=feedme-s3-test
export FEEDME_TEST_S3_KEY=feedme-test FEEDME_TEST_S3_SECRET=only-for-these-tests

trap 'docker rm -f "$name" >/dev/null 2>&1' EXIT
docker run -d --name "$name" -p 127.0.0.1::7070 --tmpfs /data:mode=1777 \
    -e ROOT_ACCESS_KEY="$FEEDME_TEST_S3_KEY" -e ROOT_SECRET_KEY="$FEEDME_TEST_S3_SECRET" \
    "$image" --port :7070 posix /data >/dev/null
address=$(docker port "$name" 7070/tcp | head -n 1)
export FEEDME_TEST_S3_ENDPOINT=http://$address
made=
for _ in $(seq 50); do
    if curl -fs -X PUT --user "$FEEDME_TEST_S3_KEY:$FEEDME_TEST_S3_SECRET" --aws-sigv4 aws:amz:us-east-1:s3 \
        "$FEEDME_TEST_S3_ENDPOINT/feedme-test"; then made=1; break; fi
    sleep 0.2
done
[ -n "$made" ] || { docker logs "$name" >&2; exit 1; }
cargo test --locked --test attachments
