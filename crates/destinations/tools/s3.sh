#!/usr/bin/env bash
# Starts an S3 store (SeaweedFS 4.59) that checks access keys, for the tests, on port 22010 of
# this machine, or leaves the one that runs. nextest calls this by itself, see
# .config/nextest.toml. `s3.sh stop` removes it.
set -euo pipefail
name=rewrite-destinations-s3
exports() {
    curl --silent --fail --aws-sigv4 aws:amz:us-east-1:s3 --user admin-key:admin-secret \
        "$@" http://127.0.0.1:22010/exports >/dev/null
}
exec 9>>"/tmp/$name.lock"
flock 9
if [ "${1:-}" != stop ] && exports; then exit 0; fi
docker rm --force "$name" >/dev/null 2>&1 || true
[ "${1:-}" = stop ] && exit 0
docker create --name "$name" --label job=rewrite --label lane=destinations \
    --memory 512m --publish 127.0.0.1:22010:8333 \
    chrislusf/seaweedfs@sha256:99e4fa17c0e5e449e75faa67957a6216b4c342f9c5ab868474c25d5f028c3aef \
    server -s3 -s3.config=/s3.json -dir=/data -master.volumeSizeLimitMB=64 >/dev/null
config=$(mktemp)
trap 'rm -f "$config"' EXIT
# Only for this container.
# The key of the tests may not make buckets, or the store would make each one that is missing.
echo '{"identities": [
    {"name": "admin", "credentials": [{"accessKey": "admin-key", "secretKey": "admin-secret"}],
     "actions": ["Admin", "Read", "Write", "List"]},
    {"name": "test", "credentials": [{"accessKey": "test-key", "secretKey": "test-secret"}],
     "actions": ["Read", "Write", "List"]}]}' >"$config"
chmod 644 "$config"
docker cp --quiet "$config" "$name:/s3.json"
docker start "$name" >/dev/null
for _ in $(seq 60); do
    if exports --request PUT; then
        exit 0
    fi
    sleep 1
done
docker logs --tail 20 "$name"
exit 1
