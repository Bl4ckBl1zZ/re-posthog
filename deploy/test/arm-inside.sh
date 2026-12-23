#!/usr/bin/env bash
# The part of arm.sh inside the machine. `first` ends under load, then the power is cut; `second` goes on.
part=$1
source "$(dirname "$0")/lib.sh"
trap 'echo "line $LINENO: $BASH_COMMAND" >&2; docker ps -a --format "{{.Names}} {{.Status}}" >&2; docker logs --tail 15 pack-arm-app-1 >&2 2>&1 || true' ERR
image=analytics:arm64 newer=analytics:newer
# Not `begin`: the installation must survive the end of this script. The machine is thrown away.
export COMPOSE_PROJECT_NAME=pack-arm
PORT=22490 URL=http://127.0.0.1:22490 WORK=/root/arm DIR=/root/arm/deploy
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
start_load() { (exec python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" load "$WORK/sent-$1" 3000) & loader=$!; }
stop_load() { kill "$loader"; wait "$loader" 2> /dev/null || true; loader=; }
say() { echo "  $*"; }
# Or ssh waits for the load, for ever.
trap '[[ -z ${loader:-} ]] || kill "$loader" 2> /dev/null || true' EXIT
memory() { docker stats --no-stream --format '{{.Name}} {{.MemUsage}} {{.CPUPerc}}' | sed 's/pack-arm-//' | tr '\n' ' '; }
complete() {
  cat "$WORK"/sent-* | awk 'NF == 2 && length($2) == 36' > "$WORK/all"
  for _ in {1..120}; do if (stored "$WORK/all") 2> /dev/null; then break; fi; sleep 3; done
  stored "$WORK/all"
  [[ $(ch -q 'SELECT count() = uniqExact(uuid) FROM events FINAL') == 1 ]] || fail 'events are stored twice'
  for _ in {1..40}; do if client check 2> /dev/null; then return; fi; sleep 3; done
  client check
}
took() { local begin=$SECONDS; "$@"; say "took $((SECONDS - begin)) s: ${*:2:3}"; }

if [[ $part == first ]]; then
  [[ $(uname -m) == aarch64 && $(docker image inspect -f '{{.Architecture}}' $image) == arm64 ]] || fail 'not arm64'
  mkdir -p "$DIR"
  cp "$ROOT"/deploy/{analytics,lib.sh,backup.sh,restore.sh,migrate.sh,compose.yml,compose.gate.yml,.env.example,.gitignore} "$DIR"
  docker run --rm --network none --read-only --cap-drop ALL $image selftest
  # Emulated, each command of Docker takes seconds.
  printf '%s\n' READY_TIMEOUT=900 PAUSE_LIMIT=300 > "$DIR/.env"
  took quietly analytics install --image $image --bind "127.0.0.1:$PORT" --url "$URL"
  for name in app postgres clickhouse; do [[ $(docker image inspect -f '{{.Architecture}}' "$(docker inspect -f '{{.Image}}' "$(service $name)")") == arm64 ]] || fail "$name is not arm64"; done
  check "installed; $(ch -q 'SELECT version()'), $(pg 'SHOW server_version')"
  sleep 60
  say "idle: $(memory)"
  client signup
  took client load "$WORK/sent-begin" 20
  complete
  check "events, persons, recordings and queries, $(wc -l < "$WORK/all") events; $(memory)"
  start_load crash
  for name in app clickhouse postgres app; do
    sleep 10
    kill -9 "$(docker inspect -f '{{.State.Pid}}' "$(service $name)")"
    say "$name was killed"
  done
  sleep 20
  stop_load
  complete
  check "each process killed under load: nothing lost, nothing twice, $(wc -l < "$WORK/all") events"
  # Goes on when this script has ended, until the power is cut. What was accepted must be on the disk, so
  # the list of it must be too, or the test would forget what to look for.
  nohup setsid python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" load "$WORK/sent-power" 3000 > /dev/null 2>&1 &
  sleep 15
  sync "$WORK"/sent-*
  sleep 1
  exit
fi

for _ in {1..300}; do if [[ $(curl -s -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]]; then break; fi; sleep 2; done
complete
check "the power was cut under load: nothing lost, nothing twice, $(wc -l < "$WORK/all") events"
docker logs "$(service postgres)" 2>&1 | grep -E 'redo (starts|done)' | tail -2

printf 'FROM %s\nLABEL newer=1\n' $image | docker buildx build -q --load -t $newer - > /dev/null
start_load update
took quietly analytics update $newer
sleep 5
stop_load
[[ $(docker inspect -f '{{.Config.Image}}' "$(service app)") == "$newer" ]] || fail 'not the new image'
complete
check "an update under load, $(wc -l < "$WORK/all") events"

took quietly analytics backup
backup=$(last_backup)
analytics backups | tail -2
cp "$DIR/.env" "$WORK/env"
compose_down() { docker ps -aq --filter label=com.docker.compose.project=pack-arm | xargs docker rm -fv > /dev/null; docker volume ls -q --filter label=com.docker.compose.project=pack-arm | xargs docker volume rm > /dev/null; }
compose_down
took quietly analytics install
took quietly analytics restore "$backup" --yes
complete
check "everything was lost and restored, $(wc -l < "$WORK/all") events"
client load "$WORK/sent-after" 5
complete
check 'it takes new events after that'
sleep 90
say "idle with data: $(memory)"
free -m | head -2
[[ -z $(docker ps -aq --filter label=com.docker.compose.project=pack-arm | xargs docker inspect -f '{{if .State.OOMKilled}}{{.Name}}{{end}}') ]] || fail 'the memory was not enough'
