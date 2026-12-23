#!/usr/bin/env bash
# Install: refusals, a first run, a second run, and the claims about the stack.
source "$(dirname "$0")/lib.sh"
begin install 22410

# Refusals, with fake answers of the system tools.
fake() { mkdir -p "$WORK/fake"; printf '#!/bin/sh\n%s\n' "$2" > "$WORK/fake/$1"; chmod +x "$WORK/fake/$1"; }
with_fake() { # tool script pattern
  fake "$1" "$2"
  refuses "$3" env PATH="$WORK/fake:$PATH" "$DIR/analytics" install --image standin:1 --bind "127.0.0.1:$PORT"
  rm "$WORK/fake/$1"
}
with_fake docker 'exit 1' 'cannot talk to Docker'
with_fake docker 'case "$*" in "compose version"*) echo 2.20.0;; *) echo 29.0.0;; esac' 'Compose 2.20.0 is too old'
with_fake free 'echo "Mem: 1900 1 1 1 1 1"' '1900 MB of RAM'
with_fake df 'echo Filesystem; echo "/dev/x 1 1 5000 1% /"' 'only 5000 MB free'
with_fake ss 'echo LISTEN' "port $PORT is in use"
if grep -q PASSWORD "$DIR/.env"; then fail 'a refused install made secrets'; fi
refuses 'not at a released version' "$DIR/analytics" install
refuses 'cannot get the image' "$DIR/analytics" install --image localhost:1/none:1
check 'refusals'

real_path=$PATH
# Other software's variables in the shell must not end up in the installation.
export CLICKHOUSE_PASSWORD=dev POSTGRES_PASSWORD=dev SECRET_KEY=dev
fake timedatectl 'echo no'
fake chronyc 'exit 1'
export PATH=$WORK/fake:$PATH
analytics install --image standin:1 --bind "127.0.0.1:$PORT" --url https://a.example/ > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail install; }
export PATH=$real_path
grep -q 'clock is synchronised' "$WORK/out" || fail 'no warning about the clock'
grep -qx 'PUBLIC_URL=https://a.example' "$DIR/.env" || fail 'PUBLIC_URL'
[[ $(stat -c %a "$DIR/.env") == 600 ]] || fail '.env is readable by others'
[[ $(sed -n 's/^SECRET_KEY=//p' "$DIR/.env" | base64 -d | wc -c) == 32 ]] || fail 'SECRET_KEY is not 32 bytes'
check 'first install'

cp "$DIR/.env" "$WORK/env"
started() { docker inspect -f '{{.Id}} {{.State.StartedAt}}' "$(service app)" "$(service postgres)" "$(service clickhouse)"; }
before=$(started)
analytics install > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'second install'; }
cmp "$DIR/.env" "$WORK/env" || fail 'a second install changed .env'
[[ $before == "$(started)" ]] || fail 'a second install restarted services'
mv "$DIR/.env" "$WORK/env"
refuses 'passwords is gone' "$DIR/analytics" install --image standin:1
mv "$WORK/env" "$DIR/.env"
cp -r "$DIR" "$WORK/other"
refuses 'belongs to' "$WORK/other/analytics" install
check 'repeated install'

[[ $(compose config --services | wc -l) == 3 ]] || fail 'not three services'
for name in postgres clickhouse; do
  [[ -z $(docker port "$(service $name)") ]] || fail "$name has a published port"
  [[ $(docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}' "$(service $name)") == "${COMPOSE_PROJECT_NAME}_data " ]] ||
    fail "$name is in another network"
done
[[ $(docker network inspect -f '{{.Internal}}' "${COMPOSE_PROJECT_NAME}_data") == true ]] || fail 'the data network is not internal'
for name in app postgres clickhouse; do
  docker inspect -f '{{.HostConfig.Memory}} {{.HostConfig.RestartPolicy.Name}} {{index .HostConfig.LogConfig.Config "max-size"}} {{.State.Health.Status}}' "$(service $name)" |
    grep -qE '^[1-9][0-9]+ unless-stopped 10m healthy$' || fail "limits, restart rule, log limit or health of $name"
done
[[ $(docker inspect -f '{{.HostConfig.ReadonlyRootfs}} {{.HostConfig.CapDrop}}' "$(service app)") == 'true [ALL]' ]] || fail 'the app container is not locked down'
if docker exec "$(service app)" sh -c 'echo x > /tmp/../x' 2>/dev/null; then fail 'the root is writable'; fi
docker exec "$(service app)" sh -c 'echo x > /data/x && rm /data/x' || fail '/data is not writable'
if docker exec "$(service clickhouse)" wget -q -T 3 -O /dev/null http://1.1.1.1; then fail 'ClickHouse reaches the internet'; fi
check 'three services, limits, networks, read-only root'

secret() { sed -n "s/^$1=//p" "$DIR/.env"; }
write=(analytics "$(secret CLICKHOUSE_PASSWORD)") read=(analytics_read "$(secret CLICKHOUSE_READ_PASSWORD)")
query() { # user password settings sql
  docker exec "$(service clickhouse)" wget -q --content-on-error -O - "http://127.0.0.1:8123/?database=analytics&user=$1&password=$2&$3" --post-data "$4"
}
insert="INSERT INTO events (team_id, uuid, event) SELECT 1, generateUUIDv4(), 'x' FROM numbers(3)"
query "${write[@]}" insert_deduplication_token=a "$insert"
query "${write[@]}" insert_deduplication_token=a "$insert"
[[ $(query "${read[@]}" '' 'SELECT count() FROM events') == 3 ]] || fail 'the same token was stored twice'
query "${write[@]}" insert_deduplication_token=b "$insert"
# Rows in the body, as the app sends them.
for id in 1 2; do
  query "${write[@]}" insert_deduplication_token=c \
    "INSERT INTO events (team_id, uuid, event) FORMAT JSONEachRow {\"team_id\":1,\"uuid\":\"00000000-0000-0000-0000-00000000000$id\",\"event\":\"y\"}"
done
[[ $(query "${read[@]}" '' 'SELECT count() FROM events') == 7 ]] || fail 'wrong count after repeated inserts'
check 'a batch with the same token is stored once'

# As the app asks: it also sends readonly=2.
answer=$(query "${read[@]}" 'readonly=2&max_execution_time=5' "SELECT getSetting('max_execution_time'), sum(number) FROM numbers(3)") ||
  fail 'the read user cannot set limits'
[[ $answer == $'5\t3' ]] || fail "limits per query: $answer"
# All that the query engine sends with a query, at the values it uses.
engine='readonly=2&max_threads=2&max_memory_usage=1073741824&max_execution_time=60&max_bytes_before_external_group_by=402653184'
engine+='&max_bytes_before_external_sort=402653184&max_result_rows=100000&max_result_bytes=100000000&buffer_size=1048576&wait_end_of_query=1'
answer=$(query "${read[@]}" "$engine" 'SELECT 1') || fail "the read user cannot use the settings of the query engine: $answer"
[[ $answer == 1 ]] || fail "settings of the query engine: $answer"
denied() { # sql
  local answer
  if answer=$(docker exec "$(service clickhouse)" clickhouse-client -u "${read[0]}" --password "${read[1]}" -d analytics -q "$1" 2>&1); then
    fail "the read user may: $1"
  fi
  grep -qE 'ACCESS_DENIED|READONLY' <<< "$answer" || fail "denied for another reason: $1: $answer"
}
denied "INSERT INTO events (team_id) VALUES (1)"
denied "ALTER TABLE events DELETE WHERE 1"
denied "CREATE TABLE x (a Int8) ENGINE = Memory"
denied "DROP TABLE events"
denied "SET readonly = 0"
denied "SELECT * FROM url('http://postgres:5432/', 'LineAsString', 'x String')"
denied "SELECT * FROM file('/etc/passwd', 'LineAsString', 'x String')"
denied "SELECT * FROM remote('127.0.0.1', system.one)"
denied "SELECT * FROM s3('http://bucket.s3.amazonaws.com/x', 'LineAsString', 'x String')"
denied "SELECT * FROM postgresql('postgres:5432', 'analytics', 'users', 'a', 'b')"
denied "SELECT * FROM executable('id', 'LineAsString', 'x String')"
denied "SELECT * FROM system.query_log"
denied "SYSTEM SHUTDOWN"
denied "BACKUP DATABASE analytics TO File('/backups/x.tar')"
# No limit at all, or a much higher one.
for limit in max_execution_time=0 max_execution_time=301 max_memory_usage=0 max_memory_usage=2000000000 max_threads=64; do
  answer=$(query "${read[@]}" "$limit" 'SELECT 1') && fail "the read user may set $limit"
  grep -q SETTING_CONSTRAINT_VIOLATION <<< "$answer" || fail "$limit: $answer"
done
check 'the read user only reads this database'

echo 'POSTGRES_MEMORY="600m"' >> "$DIR/.env"
sed -i "s/^HTTP_BIND=.*/HTTP_BIND='127.0.0.1:$PORT'/" "$DIR/.env"
quietly analytics install
grep -q "running at 127.0.0.1:$PORT" "$WORK/out" || fail 'quotes in .env'
[[ $(docker inspect -f '{{.HostConfig.Memory}}' "$(service postgres)") == 629145600 ]] || fail 'memory limit from .env'
check 'memory limits and quotes in .env'

# In a container that only has the socket of Docker, as a scheduled job of Dokploy:
# there the published port is another machine's.
docker run --rm --label job=rewrite --label lane=pack --memory 300m -e HELPER_OPTIONS -e COMPOSE_PROJECT_NAME -v /var/run/docker.sock:/var/run/docker.sock \
  -v "$(command -v docker):/usr/bin/docker:ro" -v /usr/libexec/docker/cli-plugins:/usr/libexec/docker/cli-plugins:ro -v "$DIR:$DIR" \
  --entrypoint "$DIR/analytics" "$POSTGRES_IMAGE" status > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'status in a container'; }
grep -q 'ready: 200' "$WORK/out" || { cat "$WORK/out"; fail 'status in a container cannot reach the app'; }
check 'status in a container'

# The optional gate: on and off without a restart of the app, so nothing waits or is lost.
gate_url=http://127.0.0.1:$((PORT + 1))
app_started() { docker inspect -f '{{.Id}} {{.State.StartedAt}}' "$(service app)" "$(service postgres)" "$(service clickhouse)"; }
app=$(app_started)
refuses 'must look like' analytics install --gate 8001
refuses 'open to other machines' analytics install --gate "0.0.0.0:$((PORT + 1))"
if grep -q '^GATE_BIND=.' "$DIR/.env"; then fail 'a refused gate is in .env'; fi
echo "GATE_BIND=0.0.0.0:$((PORT + 1))" >> "$DIR/.env"
refuses 'open to other machines' analytics install
quietly analytics install --gate "127.0.0.1:$((PORT + 1))"
[[ $(app_started) == "$app" ]] || fail 'turning the gate on restarted something'
[[ $(curl -s -o /dev/null -w '%{http_code}' "$gate_url/_health")$(curl -s -o /dev/null -w '%{http_code}' "$URL/_health") == 200200 ]] || fail 'not both addresses work'
gate=$(docker inspect -f '{{.State.StartedAt}}' "$(service gate)")
docker stop "$(service app)" > /dev/null
curl -s -m 40 -o /dev/null -w '%{http_code}' "$gate_url/_health" > "$WORK/held" & held=$!
sleep 2
[[ ! -s $WORK/held ]] || fail "not held while the app is away: $(cat "$WORK/held")"
docker start "$(service app)" > /dev/null
wait "$held" || fail 'a request while the app is away'
[[ $(cat "$WORK/held") == 200 ]] || fail "a request while the app is away: $(cat "$WORK/held")"
echo "APP_MEMORY=700m" >> "$DIR/.env"
quietly analytics install
[[ $(docker inspect -f '{{.State.StartedAt}}' "$(service gate)") == "$gate" ]] || fail 'the gate was started again with the app'
app=$(app_started)
quietly analytics install --gate off
[[ $(app_started) == "$app" ]] || fail 'turning the gate off restarted something'
[[ -z $(docker ps -aq --filter "name=^$(service gate)$") ]] || fail 'the gate is still there'
check 'the gate holds requests while the app is away; on and off without a restart of the app'

start=$SECONDS
docker stop "$(service app)" "$(service clickhouse)" "$(service postgres)" > /dev/null
codes=$(docker inspect -f '{{.State.ExitCode}}' "$(service app)" "$(service postgres)" "$(service clickhouse)" | tr '\n' ' ')
[[ $codes == '0 0 0 ' || $codes == '0 0 143 ' ]] || fail "not a clean stop: $codes"
check "clean stop in $((SECONDS - start)) s"
