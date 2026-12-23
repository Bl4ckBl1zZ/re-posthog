# shellcheck shell=bash
# An installation of its own per test, with the stand-in for the app.
set -Eeuo pipefail
trap 'echo "line $LINENO: $BASH_COMMAND" >&2' ERR
export LC_ALL=C
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
export HELPER_OPTIONS='--label job=rewrite --label lane=pack'
POSTGRES_IMAGE=$(sed -n 's/^ *image: \(postgres:.*\)/\1/p' "$ROOT/deploy/compose.yml")

# shellcheck disable=SC2034  # used by the tests
begin() { # name port
  export COMPOSE_PROJECT_NAME=pack-$1
  PORT=$2 URL=http://127.0.0.1:$2 WORK=$(mktemp -d "/tmp/pack-$1.XXXXXX")
  DIR=$WORK/deploy
  mkdir "$DIR"
  cp "$ROOT"/deploy/{analytics,lib.sh,backup.sh,restore.sh,migrate.sh,compose.yml,compose.gate.yml,.env.example,.gitignore} "$DIR"
  cp "$ROOT/deploy/test/compose.labels.yml" "$DIR/compose.override.yml"
  trap end EXIT
}

end() {
  local code=$?
  trap - EXIT
  if ((code)); then
    echo "FAILED: $COMPOSE_PROJECT_NAME" >&2
    docker logs --tail 15 "$COMPOSE_PROJECT_NAME-app-1" >&2 2>&1 || true
  fi
  if [[ -n ${S3:-} ]]; then docker rm -f "$S3" > /dev/null; fi
  jobs -p | xargs -r kill 2>/dev/null || true
  # They use the volumes and a network of the test.
  docker ps -aq --filter "label=analytics.migrate=$COMPOSE_PROJECT_NAME" | xargs -r docker rm -f > /dev/null
  docker network rm "$COMPOSE_PROJECT_NAME-old" > /dev/null 2>&1 || true
  destroy || true
  # The backups belong to root, so a container empties the folder.
  docker run --rm --label job=rewrite --label lane=pack --memory 200m -v "${WORK:?}:/work" \
    --entrypoint find "$POSTGRES_IMAGE" /work -mindepth 1 -delete || true
  rmdir "$WORK"
  exit "$code"
}

compose() {
  ANALYTICS_IMAGE=none PUBLIC_URL=x SECRET_KEY=x POSTGRES_PASSWORD=x CLICKHOUSE_PASSWORD=x CLICKHOUSE_READ_PASSWORD=x \
    docker compose --progress quiet --project-directory "$DIR" -f "$DIR/compose${FORM:-}.yml" -f "$DIR/compose.override.yml" "$@"
}
# Only this test's own project.
destroy() { compose down -v --remove-orphans --timeout 5; }

check() { echo "ok: $COMPOSE_PROJECT_NAME: $1"; }
fail() { echo "not ok: $COMPOSE_PROJECT_NAME: $1" >&2; exit 1; }
# Runs a command that must fail with a message that matches.
refuses() { # pattern command...
  local pattern=$1 output
  shift
  if output=$("$@" 2>&1); then fail "should fail: $*"; fi
  grep -q -- "$pattern" <<< "$output" || fail "wrong message, wanted '$pattern': $output"
}
analytics() { "$DIR/analytics" "$@"; }
service() { echo "$COMPOSE_PROJECT_NAME-$1-1"; }
ch() {
  # shellcheck disable=SC2016
  docker exec -i "$(service clickhouse)" sh -c 'exec clickhouse-client -u "$CLICKHOUSE_USER" --password "$CLICKHOUSE_PASSWORD" -d analytics "$@"' _ "$@"
}
pg() { docker exec "$(service postgres)" psql -U analytics -d analytics -qAtX -c "$1"; }
state() { curl -fsS "$URL/state" | sed -n "s/.*\"$1\": \"\{0,1\}\([^,\"}]*\).*/\1/p"; }

# Only in the background: `kill` must reach Python itself.
load() { exec python3 "$ROOT/deploy/test/load.py" "$URL" "$@"; }
# How long it takes depends on the computer, so only standing still is an error.
drained() {
  local now last='' since=$SECONDS begin=$SECONDS
  while ((SECONDS < since + 60 && SECONDS < begin + 900)); do
    now=$(state committed)
    if [[ $now == "$(state end)" ]]; then return; fi
    if [[ $now != "$last" ]]; then last=$now since=$SECONDS; fi
    sleep 0.2
  done
  fail "ingestion does not catch up: at $last of $(state end) after $((SECONDS - begin)) s"
}
# Each batch was applied to Postgres exactly once.
exactly_once() {
  drained
  local applied committed
  applied=$(pg 'SELECT records FROM standin_applied') committed=$(state committed)
  [[ $applied == "$committed" ]] || fail "Postgres applied $applied records, the log has $committed"
}
# The recordings in the index have the right files.
recordings() {
  ch -q "SELECT location, toString(block_id) FROM replay_blocks FINAL ORDER BY location" > "$WORK/index"
  # shellcheck disable=SC2016
  docker exec -i "$(service app)" sh -c 'n=0; while read -r file id; do
    [ "$(head -c 36 "/data/blobs/$file")" = "$id" ] && [ "$(wc -c < "/data/blobs/$file")" = 1800 ] || { echo "bad: $file"; exit 1; }
    n=$((n + 1)); done; echo $n' < "$WORK/index"
}
# In the backup folder, which belongs to root.
inside() { docker run --rm --label job=rewrite --label lane=pack --memory 300m -v "$DIR/backups:/b" --entrypoint bash "$POSTGRES_IMAGE" -c "export LC_ALL=C; $1"; }
# In the data of the app, also while it is stopped.
in_data() { docker run --rm --label job=rewrite --label lane=pack --memory 300m -v "${COMPOSE_PROJECT_NAME}_app-data:/data" --entrypoint bash "$POSTGRES_IMAGE" -c "$1"; }
# Puts a script in front of docker. It gets the arguments, and must not exit to go on.
wrap_docker() {
  mkdir -p "$WORK/fake"
  printf '#!/bin/bash\n%s\nexec %s "$@"\n' "$1" "$(PATH=${PATH#"$WORK/fake:"} command -v docker)" > "$WORK/fake/docker"
  chmod +x "$WORK/fake/docker"
}
with_wrapped() { PATH=$WORK/fake:$PATH "$DIR/analytics" "$@"; }
quietly() { "$@" > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail "failed: $*"; }; }
# Load for some seconds. The accepted events are added to the file.
load_for() { # seconds file
  local loader
  load "$2" 8 > /dev/null & loader=$!
  sleep "$1"
  kill "$loader"; wait "$loader"
}
last_backup() { analytics backups | tail -1 | cut -d' ' -f1; }
# Runs each test function in a shell of its own, so that one failure hides no other.
run_cases() {
  local name failed=0
  for name in "$@"; do
    if [[ -n ${CASES:-} && " $CASES " != *" $name "* ]]; then continue; fi
    # In the background, because `if` would switch off `set -e` in the function.
    (trap 'jobs -p | xargs -r kill 2>/dev/null' EXIT; "$name") &
    if wait $!; then check "$name"; else echo "FAILED CASE: $name"; failed=1; fi
  done
  return $failed
}
# Every id in the file is stored.
stored() {
  ch -q 'SELECT DISTINCT toString(uuid) AS id FROM events ORDER BY id' > "$WORK/stored"
  cut -d' ' -f2 "$1" | sort > "$WORK/sent"
  local missing
  missing=$(comm -23 "$WORK/sent" "$WORK/stored" | wc -l)
  [[ $missing == 0 ]] || fail "$missing of $(wc -l < "$WORK/sent") events are missing"
}
