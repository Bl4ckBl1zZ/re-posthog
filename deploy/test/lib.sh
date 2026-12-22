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
  cp "$ROOT"/deploy/{analytics,lib.sh,backup.sh,compose.yml,.env.example,.gitignore} "$DIR"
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
  destroy || true
  # The backups belong to root, so a container empties the folder.
  docker run --rm --label job=rewrite --label lane=pack --memory 200m -v "${WORK:?}:/work" \
    --entrypoint find "$POSTGRES_IMAGE" /work -mindepth 1 -delete || true
  rmdir "$WORK"
  exit "$code"
}

compose() {
  ANALYTICS_IMAGE=none PUBLIC_URL=x SECRET_KEY=x POSTGRES_PASSWORD=x CLICKHOUSE_PASSWORD=x CLICKHOUSE_READ_PASSWORD=x \
    docker compose --progress quiet --project-directory "$DIR" -f "$DIR/compose.yml" -f "$DIR/compose.override.yml" "$@"
}
# Only this test's own project.
destroy() { compose down -v --timeout 5; }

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
drained() {
  local _
  for _ in {1..300}; do
    if [[ $(state committed) == "$(state end)" ]]; then return; fi
    sleep 0.2
  done
  fail "ingestion does not catch up"
}
# Every id in the file is stored.
stored() {
  ch -q 'SELECT DISTINCT toString(uuid) AS id FROM events ORDER BY id' > "$WORK/stored"
  cut -d' ' -f2 "$1" | sort > "$WORK/sent"
  local missing
  missing=$(comm -23 "$WORK/sent" "$WORK/stored" | wc -l)
  [[ $missing == 0 ]] || fail "$missing of $(wc -l < "$WORK/sent") events are missing"
}
