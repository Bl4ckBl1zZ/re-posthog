#!/bin/bash
# Runs PostHog's own MIT `feature-flags` server for generate.mjs, in the `rewrite` distro:
#   flags_server.sh <work dir of build.py> start    Postgres on 21030, Redis on 21031, the server on 21032, all on loopback
#   flags_server.sh <work dir of build.py> stop
# Both containers are empty and thrown away; nothing else on the machine is touched.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
PG=postgres://postgres:oracle@127.0.0.1:21030/postgres
stop() {
    [ -f /tmp/sdk-oracle-flags.pid ] && kill "$(cat /tmp/sdk-oracle-flags.pid)" 2>/dev/null || true
    rm -f /tmp/sdk-oracle-flags.pid
    docker rm -f -v sdk-oracle-pg sdk-oracle-redis >/dev/null 2>&1 || true
}
stop
[ "$2" = start ] || exit 0
docker run -d --name sdk-oracle-pg --label job=rewrite --memory 512m --tmpfs /var/lib/postgresql/data -e POSTGRES_PASSWORD=oracle -p 127.0.0.1:21030:5432 postgres:15.12 >/dev/null
docker run -d --name sdk-oracle-redis --label job=rewrite --memory 128m --tmpfs /data -p 127.0.0.1:21031:6379 redis:7-alpine redis-server --save '' >/dev/null
for _ in $(seq 60); do docker exec sdk-oracle-pg psql -h 127.0.0.1 -U postgres -c 'select 1' >/dev/null 2>&1 && break; sleep 1; done
docker exec -i sdk-oracle-pg psql -q -h 127.0.0.1 -U postgres -v ON_ERROR_STOP=1 < "$HERE/schema.sql"
# The project over its flag quota, until the year 2100.
docker exec sdk-oracle-redis redis-cli ZADD @posthog/quota-limits/feature_flag_requests 4102444800 phc_fixture_quota_flags >/dev/null
# Every setting that is not an address keeps the default of the code, except the v4 response, which PostHog Cloud has on.
export TZ=UTC ADDRESS=127.0.0.1:21032 READ_DATABASE_URL=$PG WRITE_DATABASE_URL=$PG PERSONS_READ_DATABASE_URL=$PG PERSONS_WRITE_DATABASE_URL=$PG
export REDIS_URL=redis://127.0.0.1:21031/ COOKIELESS_REDIS_HOST=127.0.0.1 COOKIELESS_REDIS_PORT=21031 FLAGS_V4_RESPONSE_ENABLED=true RUST_LOG=warn
export MAXMIND_DB_PATH="$1/share/GeoLite2-City.mmdb"
export HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 NO_PROXY=127.0.0.1
setsid nohup "${1%/ref}/target/debug/feature-flags" > /tmp/sdk-oracle-flags.log 2>&1 < /dev/null &
echo $! > /tmp/sdk-oracle-flags.pid
for _ in $(seq 60); do curl -sf http://127.0.0.1:21032/_readiness >/dev/null && { echo ready; exit 0; }; sleep 1; done
tail -20 /tmp/sdk-oracle-flags.log; exit 1
