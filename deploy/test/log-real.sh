#!/usr/bin/env bash
# Parts of the data that do not fit together, with the real image: a volume that is not
# mounted, no log, an older copy of it, Postgres from an older backup, a backup of an
# older version. The app must refuse or go on, and never start empty.
# Usage: [PARTS="volume age"] log-real.sh <old image> <new image> [volume|age|postgres|version]. Without a
# part, all of them or those in PARTS, at the same time. The old image is a version before migration 0036.
if [[ -z ${3:-} ]]; then
  set -euo pipefail
  pids=() failed=0
  read -ra parts <<< "${PARTS:-volume age postgres version}"
  for part in "${parts[@]}"; do bash "$0" "$1" "$2" "$part" 2>&1 | sed -u "s/^/$part: /" & pids+=($!); done
  for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
  exit $failed
fi
source "$(dirname "$0")/lib.sh"
old=$1 new=$2 part=$3
case $part in volume) port=22484 ;; age) port=22485 ;; postgres) port=22486 ;; version) port=22487 ;; *) echo "no part $part" >&2; exit 2 ;; esac
begin "log-$part" "$port"
# Also the right volume, while another one is in its place.
destroy() { compose down -v --timeout 5; docker volume rm -f "${COMPOSE_PROJECT_NAME}_app-data" > /dev/null; }
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
status() { curl -s -m 10 -o /dev/null -w '%{http_code}' "$@"; }
capture() { status -X POST -H 'content-type: application/json' -d '{"api_key":"phc_x","batch":[{"event":"a","distinct_id":"b"}]}' "$URL/batch/"; }
ready() {
  local _
  for _ in {1..90}; do if [[ $(status "$URL/_ready") == 200 ]]; then return; fi; sleep 1; done
  docker logs --tail 20 "$(service app)"
  fail 'not ready'
}
complete() { # file...
  local _
  cat "$@" > "$WORK/all"
  for _ in {1..90}; do if (stored "$WORK/all") 2> /dev/null; then break; fi; sleep 1; done
  stored "$WORK/all"
  [[ $(ch -q 'SELECT count() = uniqExact(uuid) FROM events FINAL') == 1 ]] || fail 'events are stored twice'
  for _ in {1..30}; do if client check 2> /dev/null; then return; fi; sleep 1; done
  client check
}
# It stays up, takes nothing, shows what is stored, and says why.
refused() { # text in its output
  local _ restarts
  for _ in {1..60}; do if docker logs "$(service app)" 2>&1 | grep -q "NO EVENTS ARE ACCEPTED: .*$1"; then break; fi; sleep 1; done
  docker logs "$(service app)" 2>&1 | grep "NO EVENTS ARE ACCEPTED: .*$1" | tail -1 | cut -c1-400 ||
    { docker logs --tail 20 "$(service app)"; fail "does not say: $1"; }
  restarts=$(docker inspect -f '{{.RestartCount}}' "$(service app)")
  [[ $(capture) == 503 && $(status "$URL/_ready") == 503 && $(status -H "Accept: text/html" "$URL/login") == 200 ]] || fail "answers $(capture) $(status "$URL/_ready") $(status -H "Accept: text/html" "$URL/login")"
  sleep 8
  [[ $(docker inspect -f '{{.RestartCount}}' "$(service app)") == "$restarts" ]] || fail 'it is started again and again'
}
accepted() { docker exec "$(service app)" /analytics log accept || fail 'log accept'; ready; }

part_volume() {
  # Another volume in its place, as after a new name of the project or a lost mount.
  cp "$DIR/compose.override.yml" "$WORK/override"
  sed -i "s/app-data: { /app-data: { name: $COMPOSE_PROJECT_NAME-wrong, /" "$DIR/compose.override.yml"
  grep -q -- '-wrong' "$DIR/compose.override.yml" || fail 'the volume was not exchanged'
  if analytics install > "$WORK/out" 2>&1; then cat "$WORK/out"; fail 'install says that it works without the data'; fi
  grep 'NO EVENTS ARE ACCEPTED' "$WORK/out" | cut -c1-300 || { cat "$WORK/out"; fail 'install does not say why'; }
  refused 'THE LOG IS MISSING'
  docker run --rm --label job=rewrite --label lane=pack --memory 100m -v "$COMPOSE_PROJECT_NAME-wrong:/data" --entrypoint test "$POSTGRES_IMAGE" \
    ! -e /data/log/id || fail 'it made a new log'
  compose down > /dev/null
  docker volume rm "$COMPOSE_PROJECT_NAME-wrong" > /dev/null
  cp "$WORK/override" "$DIR/compose.override.yml"
  quietly analytics install
  client load "$WORK/later" 2
  complete "$WORK/before" "$WORK/later"
  check 'a volume that is not mounted is refused, and with the right one it goes on'

  docker stop "$(service app)" > /dev/null
  in_data 'mv /data/log /data/gone'
  docker start "$(service app)" > /dev/null
  refused 'THE LOG IS MISSING'
  in_data 'mv /data/gone /data/log'
  ready
  complete "$WORK/before" "$WORK/later"
  check 'a log that comes back is found without a restart'

  docker stop "$(service app)" > /dev/null
  in_data 'rm -r /data/log'
  docker start "$(service app)" > /dev/null
  refused 'THE LOG IS MISSING'
  accepted
  client load "$WORK/new" 2
  complete "$WORK/before" "$WORK/later" "$WORK/new"
  quietly analytics backup
  quietly analytics restore "$(last_backup)" --yes
  complete "$WORK/before" "$WORK/later" "$WORK/new"
  check 'log accept makes a new log, and events, backup and restore work with it'
}

part_age() {
  # A copy of the data directory from before the last events.
  docker stop "$(service app)" > /dev/null
  in_data 'mkdir /data/older && cp -a /data/log /data/older/'
  docker start "$(service app)" > /dev/null
  ready
  client load "$WORK/later" 4
  complete "$WORK/before" "$WORK/later"
  docker stop "$(service app)" > /dev/null
  in_data 'mv /data/log /data/newest && mv /data/older/log /data/log'
  docker start "$(service app)" > /dev/null
  refused 'THE LOG IS TOO OLD'
  accepted
  client load "$WORK/new" 2
  complete "$WORK/before" "$WORK/later" "$WORK/new"
  check 'an older data directory is refused, and after log accept no new event is lost'
}

part_postgres() {
  local id
  quietly analytics backup
  id=$(last_backup)
  client load "$WORK/later" 3
  complete "$WORK/before" "$WORK/later"
  docker stop "$(service app)" > /dev/null
  docker exec "$(service postgres)" psql -U analytics -d postgres -qc 'DROP DATABASE analytics' -c 'CREATE DATABASE analytics'
  inside "cat /b/$id/postgres.dump" | docker exec -i "$(service postgres)" pg_restore -U analytics -d analytics --exit-on-error
  docker start "$(service app)" > /dev/null
  ready
  client load "$WORK/new" 2
  complete "$WORK/before" "$WORK/later" "$WORK/new"
  check 'only Postgres from an older backup: it goes on, and every event is there once'
}

part_version() {
  local id
  [[ $(pg "SELECT to_regclass('disk_log') IS NULL") == t ]] || fail 'the old image is too new for this test'
  quietly analytics backup
  id=$(last_backup)
  quietly analytics update "$new"
  client load "$WORK/later" 2
  complete "$WORK/before" "$WORK/later"
  quietly analytics restore "$id" --yes
  [[ $(docker inspect -f '{{.Config.Image}}' "$(service app)") == "$new" ]] || fail 'not the new version'
  complete "$WORK/before"
  quietly analytics restore --finish
  client load "$WORK/new" 2
  complete "$WORK/before" "$WORK/new"
  docker restart "$(service app)" > /dev/null
  ready
  complete "$WORK/before" "$WORK/new"
  check 'a backup of the version before works in the new one'

  destroy
  quietly analytics install
  quietly analytics restore "$id" --yes
  complete "$WORK/before"
  check 'also on a new server'
}

if [[ $part == version ]]; then image=$old; else image=$new; fi
quietly analytics install --image "$image" --bind "127.0.0.1:$PORT" --url "$URL"
client signup
client load "$WORK/before" 3
complete "$WORK/before"
"part_$part"
echo "$part took $SECONDS s"
