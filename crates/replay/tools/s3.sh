#!/usr/bin/env bash
# Starts a small S3 store (SeaweedFS 4.59) for the tests on port 22710 of this machine, or leaves
# the one that runs. nextest calls this by itself, see .config/nextest.toml. `s3.sh stop` removes it.
set -euo pipefail
name=rewrite-replay-s3
exec 9>>"/tmp/$name.lock"
flock 9
if [ "${1:-}" != stop ] && curl --silent --fail http://127.0.0.1:22710/replay-test >/dev/null; then exit 0; fi
docker rm --force "$name" >/dev/null 2>&1 || true
[ "${1:-}" = stop ] && exit 0
docker run --detach --name "$name" --label job=rewrite --label lane=replay \
    --memory 512m --publish 127.0.0.1:22710:8333 \
    chrislusf/seaweedfs@sha256:99e4fa17c0e5e449e75faa67957a6216b4c342f9c5ab868474c25d5f028c3aef server -s3 -dir=/data -master.volumeSizeLimitMB=64 >/dev/null
for _ in $(seq 60); do
    if curl --silent --fail --request PUT http://127.0.0.1:22710/replay-test >/dev/null; then
        exit 0
    fi
    sleep 1
done
docker logs --tail 20 "$name"
exit 1
