#!/usr/bin/env bash
# What goes wrong in a restore: twice in a row, stopped at each step, open sessions,
# a missing image, another log. In four parts that do not depend on each other;
# without a number it runs all of them, one after the other.
source "$(dirname "$0")/lib.sh"
if [[ -z ${1:-} ]]; then for part in 1 2 3 4; do bash "$0" "$part"; done; exit; fi
begin "switch$1" "$((22459 + $1))"
sed -i 's/app: { labels/app: { environment: { KEEP_SEGMENTS: "1000000" }, labels/' "$DIR/compose.override.yml"
quietly analytics install --image standin:1 --bind "127.0.0.1:$PORT"
load_for 2 "$WORK/acked"
quietly analytics backup
FIRST=$(last_backup)
databases() { docker exec "$(service postgres)" psql -U analytics -d postgres -qAtXc "SELECT datname FROM pg_database WHERE datname LIKE 'analytics%' ORDER BY 1"; }
started() { docker inspect -f '{{.Id}} {{.State.StartedAt}} {{.State.Running}}' "$(service app)"; }
intact() { exactly_once; stored "$WORK/acked"; recordings > "$WORK/count" || fail "recordings: $(cat "$WORK/count")"; own_views; }
# Also those of the data that was replaced.
own_views() {
  local session=s$RANDOM$RANDOM wrong
  wrong=$(ch -q "SELECT groupArray((database, name)) FROM system.tables WHERE database LIKE 'analytics%'
    AND (arrayExists(one -> one != database, extractAll(create_table_query, '\\\\b(analytics(?:_[a-z0-9_]+)?)\\\\.')) OR endsWith(name, '_right'))")
  [[ $wrong == '[]' ]] || fail "these name another database: $wrong"
  ch -q "INSERT INTO events (team_id, uuid, event, timestamp, session_id) VALUES (2, generateUUIDv4(), 'x', now(), '$session')"
  [[ $(ch -q "SELECT count() FROM sessions WHERE session_key = cityHash64('$session')") == 1 ]] || fail 'an event makes no session'
}

the_original_data_survives_a_second_restore() {
  pg 'CREATE TABLE original ()'
  ch -q 'CREATE TABLE original (a Int8) ENGINE = MergeTree ORDER BY a'
  quietly analytics restore "$FIRST" --yes
  quietly analytics restore "$FIRST" --yes
  local name found=0
  for name in $(databases); do
    if [[ $(docker exec "$(service postgres)" psql -U analytics -d "$name" -qAtXc "SELECT to_regclass('original')") == original ]]; then found=$((found + 1)); fi
  done
  [[ $found == 1 ]] || fail 'the original Postgres database is gone'
  [[ $(ch -q "SELECT count() FROM system.tables WHERE name = 'original'") == 1 ]] || fail 'the original ClickHouse database is gone'
  intact
  quietly analytics restore --finish
  [[ $(databases) == analytics ]] || fail 'databases are left after --finish'
  [[ $(ch -q "SELECT count() FROM system.databases WHERE name LIKE 'analytics%'") == 1 ]] || fail 'ClickHouse databases are left'
  [[ -z $(in_data 'ls -d /data/*.before-* 2>/dev/null || true') ]] || fail 'files are left'
  intact
}

not_ready_keeps_the_old_data() {
  # The version crashes after the restore, so nobody knows if the new data works.
  in_data 'echo 1 > /data/crash'
  READY_TIMEOUT=5 refuses 'not ready' "$DIR/analytics" restore "$FIRST" --yes
  [[ $(databases | wc -l) == 2 ]] || fail 'the old database is gone'
  refuses 'not ready' "$DIR/analytics" restore --finish
  [[ $(databases | wc -l) == 2 ]] || fail 'the old database is gone'
  in_data 'rm /data/crash'
  quietly analytics install
  quietly analytics restore --finish
  intact
}

# Fails at each step of the switch, and goes on from there.
stopped_halfway() {
  local step before
  for step in 'RENAME TO analytics_before' 'RENAME DATABASE' 'switch-files'; do
    # shellcheck disable=SC2016
    wrap_docker 'case "$*" in *"'"$step"'"*) echo "planted failure" >&2; exit 1;; esac'
    if with_wrapped restore "$FIRST" --yes > "$WORK/out" 2>&1; then fail "went on after a failure at $step"; fi
    grep -q 'planted failure' "$WORK/out" || { cat "$WORK/out"; fail "never reached $step"; }
    grep -q 'analytics restore --continue' "$WORK/out" || fail "does not say how to go on after $step"
    [[ $(started) == *false ]] || fail "the app runs with mixed data after $step"
    for before in install backup 'update standin:2' "restore $FIRST --yes" 'restore --finish'; do
      # shellcheck disable=SC2086
      READY_TIMEOUT=5 refuses 'restore --continue' "$DIR/analytics" $before
    done
    quietly analytics restore --continue
    intact
    quietly analytics restore --finish
  done
}

# A database that is down at the switch must not count as "nothing to rename".
a_database_that_is_down_stops_it() {
  local name
  for name in postgres clickhouse; do
    # shellcheck disable=SC2016
    wrap_docker 'case "$*" in "stop "*) "$(PATH=${PATH#*:} command -v docker)" stop '"$(service "$name")"' > /dev/null;; esac'
    if with_wrapped restore "$FIRST" --yes > "$WORK/out" 2>&1; then fail "went on without $name"; fi
    grep -q 'analytics restore --continue' "$WORK/out" || { cat "$WORK/out"; fail "does not say how to go on without $name"; }
    refuses 'restore --continue' "$DIR/analytics" install
    # The containers may be gone too.
    if [[ $name == clickhouse ]]; then compose down > /dev/null 2>&1; fi
    quietly analytics restore --continue
    intact
    quietly analytics restore --finish
  done
}

# ClickHouse then knows the tables of a view by their names only.
clickhouse_restarts_after_a_restore() {
  local _
  quietly analytics restore "$FIRST" --yes
  docker restart "$(service clickhouse)" > /dev/null
  for _ in {1..60}; do if ch -q 'SELECT 1' > /dev/null 2>&1; then break; fi; sleep 1; done
  intact
  # And a backup of such a server.
  quietly analytics backup
  quietly analytics restore --finish
  quietly analytics restore "$(last_backup)" --yes
  intact
  quietly analytics restore --finish
}

# As restores until v0.2.2 have left it. The next one must not write into two databases at once.
a_view_from_an_older_restore() {
  local made state
  for state in whole damaged; do
    made=$(ch -q "SELECT replaceAll(create_table_query, 'analytics.', 'analytics_new.') FROM system.tables WHERE database = 'analytics' AND name = 'sessions_from_events' FORMAT TSVRaw")
    ch -q 'CREATE DATABASE analytics_new'
    ch -q 'CREATE TABLE analytics_new.events AS analytics.events'
    ch -q 'CREATE TABLE analytics_new.sessions AS analytics.sessions'
    ch -q 'DROP VIEW sessions_from_events SYNC'
    ch -q "${made/analytics_new./analytics.}"
    ch -q 'DROP DATABASE analytics_new SYNC'
    if [[ $state == damaged ]]; then ch -q 'DROP TABLE events SYNC'; fi
    quietly analytics restore "$FIRST" --yes
    intact
    quietly analytics restore --finish
  done
}

# The app has gone on from the restored log, so nothing may be moved back again.
killed_after_the_switch() {
  quietly analytics backup
  local id _
  id=$(last_backup)
  load_for 1 "$WORK/after"
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in *"up -d"*) echo "planted failure" >&2; exit 1;; esac'
  if with_wrapped restore "$id" --keep-log --yes > "$WORK/out" 2>&1; then fail 'went on after a failure'; fi
  docker start "$(service app)" > /dev/null
  for _ in {1..60}; do if state committed > /dev/null 2>&1; then break; fi; sleep 1; done
  drained
  quietly analytics restore --continue
  intact
  stored "$WORK/after"
  quietly analytics restore --finish
}

leftovers_and_damaged_recordings() {
  local file
  in_data 'mkdir -p /data/.new/blobs /data/.backup-1/log'
  # The same size, so only the checksum tells.
  file=$(inside "head -1 /b/$FIRST/recordings.tsv | cut -f2")
  in_data "test -e '/data/blobs/$file' && printf damaged | dd of='/data/blobs/$file' conv=notrunc status=none"
  quietly analytics restore "$FIRST" --yes
  intact
  quietly analytics restore --finish
  [[ -z $(in_data 'ls -d /data/.new* /data/.backup* 2>/dev/null || true') ]] || fail 'files are left'
  file=$(inside "head -1 /b/$FIRST/recordings.tsv | cut -f1")
  inside "printf damaged | dd of='/b/recordings/${file:0:2}/$file' conv=notrunc status=none"
  refuses "$file" "$DIR/analytics" verify "$FIRST"
  # A month later.
  inside 'touch -d "24 days ago" /b/.checked/*'
  quietly analytics backup
  grep -q 'is repaired' "$WORK/out" || fail 'no message'
  quietly analytics verify "$FIRST"
  quietly analytics verify "$(last_backup)"
}

killed_halfway() {
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in *"RENAME DATABASE"*) kill -9 -- -$(ps -o pgid= -p $$ | tr -d " ");; esac'
  setsid -w env PATH="$WORK/fake:$PATH" "$DIR/analytics" restore "$FIRST" --yes > "$WORK/out" 2>&1 && fail 'was not killed'
  docker ps -q --filter "volume=${COMPOSE_PROJECT_NAME}_app-data" --filter "ancestor=$POSTGRES_IMAGE" | xargs -r docker rm -f > /dev/null
  refuses 'restore --continue' "$DIR/analytics" backup
  quietly analytics restore --continue
  intact
  quietly analytics restore --finish
}

# Killed at each step, and continued.
killed_before_each_step() { killed_at_each_step before; }
killed_after_each_step() { killed_at_each_step after; }
killed_at_each_step() { # before|after
  local step when=$1 id number=0
  quietly analytics backup
  id=$(last_backup)
  for step in 'stop ' ' log reset ' 'RENAME TO analytics_before' 'RENAME DATABASE analytics TO' 'RENAME DATABASE analytics_new' \
    'CREATE MATERIALIZED VIEW analytics.' 'DROP VIEW analytics.' 'RENAME TABLE analytics.' 'RENAME TABLE analytics_before' switch-files ' up -d'; do
    number=$((number + 1))
    load_for 1 "$WORK/steps"
    # shellcheck disable=SC2016
    wrap_docker 'case "$*" in *"'"$step"'"*)
        if [[ '"$when"' == after ]]; then PATH=${PATH#*:} docker "$@"; fi
        kill -9 -- -$(ps -o pgid= -p $$ | tr -d " ");; esac'
    if setsid -w env PATH="$WORK/fake:$PATH" "$DIR/analytics" restore "$id" --keep-log --yes > "$WORK/out" 2>&1; then
      fail "was not killed $when '$step'"
    fi 2> /dev/null
    [[ -s $DIR/.restore ]] || { cat "$WORK/out"; fail "killed $when '$step': it is not known that a restore is not finished"; }
    refuses 'restore --continue' "$DIR/analytics" install
    quietly analytics restore --continue
    intact
    stored "$WORK/steps"
    quietly analytics restore --finish
  done
  echo "killed $when a step and continued: $number times"
}

open_sessions_do_not_stop_it() {
  docker exec -d "$(service postgres)" psql -U analytics -d analytics -c 'SELECT pg_sleep(600)'
  sleep 1
  quietly analytics restore "$FIRST" --yes
  intact
  quietly analytics restore --finish
}

problems_are_found_before_the_app_stops() {
  local before
  before=$(started)
  inside "cd /b && cp -a $FIRST 20200101T000000Z && cd 20200101T000000Z && sed -i 's/^image=.*/image=localhost:1\/none:1/' manifest && sha256sum log.tar.zst postgres.dump clickhouse.tar recordings.tsv manifest > SHA256SUMS"
  refuses 'cannot get the image' "$DIR/analytics" restore 20200101T000000Z --with-version --yes
  inside 'rm -r /b/20200101T000000Z'
  mv "$DIR/.env" "$WORK/env"
  refuses 'needs .env' "$DIR/analytics" restore "$FIRST" --with-version --yes
  mv "$WORK/env" "$DIR/.env"
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in *" df "*) echo Filesystem; echo "/dev/x 1 1 5000 1% /"; exit;; esac'
  if with_wrapped restore "$FIRST" --yes > "$WORK/out" 2>&1; then fail 'restores without space'; fi
  grep -q 'free' "$WORK/out" || fail 'does not name the space'
  [[ $(started) == "$before" ]] || fail 'the app was stopped'
  [[ $(databases) == analytics ]] || fail 'databases are left'
}

# After a restore the log uses offsets again, so positions of older backups mean
# other events.
another_log_is_refused() {
  local before second
  quietly analytics restore "$FIRST" --yes
  load_for 2 "$WORK/later"
  before=$(started)
  refuses 'another log' "$DIR/analytics" restore "$FIRST" --keep-log --yes
  [[ $(started) == "$before" ]] || fail 'the app was stopped'
  quietly analytics backup
  second=$(last_backup)
  load_for 2 "$WORK/later"
  quietly analytics restore "$second" --keep-log --yes
  # And again: the log is still the same one.
  load_for 1 "$WORK/later"
  quietly analytics restore "$second" --keep-log --yes
  intact
  stored "$WORK/later"
}

case $1 in
  1) run_cases the_original_data_survives_a_second_restore not_ready_keeps_the_old_data stopped_halfway killed_halfway open_sessions_do_not_stop_it ;;
  2) run_cases killed_before_each_step ;;
  3) run_cases killed_after_each_step ;;
  4) run_cases a_database_that_is_down_stops_it clickhouse_restarts_after_a_restore a_view_from_an_older_restore killed_after_the_switch leftovers_and_damaged_recordings \
    problems_are_found_before_the_app_stops another_log_is_refused ;;
esac
