#!/usr/bin/env bash
# Checks a built image: what is in it, the user, the read-only root, and that it
# serves and stops. Usage: image.sh <image> [port]
set -euo pipefail
image=$1 port=${2:-8000}
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "image: $1" >&2; exit 1; }

id=$(docker create "$image")
docker export "$id" > "$work/tar"
tar -tf "$work/tar" | grep -v '/$' | sort > "$work/files"
docker rm "$id" > /dev/null
# Docker itself adds the empty files in /dev and /etc.
others=$(grep -vxE '\.dockerenv|dev/console|etc/(hostname|hosts|mtab|resolv.conf)' "$work/files" | tr '\n' ' ')
[[ $others == 'NOTICE analytics etc/ssl/certs/ca-certificates.crt ' ]] || fail "unexpected files: $others"
tar -xOf "$work/tar" NOTICE | grep -q 'https://db-ip.com' || fail 'NOTICE does not name the maker of the places'
[[ $(docker image inspect -f '{{.Config.User}}' "$image") == 65532:65532 ]] || fail 'runs as root'

revision=$(docker image inspect -f '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$image")
docker image inspect -f '{{json .Config.Env}}' "$image" | grep -qF "ANALYTICS_COMMIT=${revision:-unknown}\"" || fail 'the label and the server name different commits'

# For the first start on a new server: no network, no volume, no settings.
docker run --rm --label job=rewrite --label lane=pack --network none --read-only --cap-drop ALL --memory 256m "$image" selftest > "$work/selftest" || fail 'the self test fails'
grep -q '^self test: ok' "$work/selftest" || fail "self test: $(cat "$work/selftest")"

# The same restrictions as in compose.yml.
cat > "$work/run" <<END
#!/bin/sh
exec docker run --rm --name image-smoke-$port --label job=rewrite --label lane=pack --memory 768m --network host \\
  --read-only --cap-drop ALL --security-opt no-new-privileges -v /data \\
  -e LISTEN -e PUBLIC_URL -e SECRET_KEY -e DATABASE_URL -e CLICKHOUSE_URL $image
END
chmod +x "$work/run"
"$root/tools/smoke" "$work/run" "$port" &
smoke=$!
until pid=$(docker inspect -f '{{.State.Pid}}' "image-smoke-$port" 2>/dev/null) && [[ $pid -gt 0 ]]; do
  kill -0 "$smoke" 2>/dev/null || fail 'did not start'
  sleep 0.1
done
status=$(cat "/proc/$pid/status")
grep -qP '^Uid:\t65532\t65532\t65532\t65532$' <<< "$status" || fail 'the process is not user 65532'
grep -qP '^CapEff:\t0+$' <<< "$status" || fail 'the process has capabilities'
grep -qP '^NoNewPrivs:\t1$' <<< "$status" || fail 'the process can gain privileges'
awk '$2 == "/" { print $4 }' "/proc/$pid/mounts" | grep -q '^ro,' || fail 'the root is writable'
wait "$smoke"
# To compare builds: the same sources should give the same binary.
echo "image: ok, $(docker image inspect -f '{{.Architecture}}, {{.Size}} bytes' "$image"), binary $(tar -xOf "$work/tar" analytics | sha256sum | cut -c 1-64)"
