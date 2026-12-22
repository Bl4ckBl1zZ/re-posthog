#!/usr/bin/env bash
# Starts a small S3 store for the tests, empty, on port 22710 of this machine.
# `s3.sh stop` removes it.
set -euo pipefail
name=rewrite-replay-s3
docker rm --force "$name" >/dev/null 2>&1 || true
[ "${1:-}" = stop ] && exit 0
docker run --detach --name "$name" --label job=rewrite --label lane=replay \
    --memory 512m --publish 127.0.0.1:22710:8333 \
    chrislusf/seaweedfs:latest server -s3 -dir=/data -master.volumeSizeLimitMB=64 >/dev/null
for _ in $(seq 60); do
    if curl --silent --fail --request PUT http://127.0.0.1:22710/replay-test >/dev/null; then
        exit 0
    fi
    sleep 1
done
docker logs --tail 20 "$name"
exit 1
