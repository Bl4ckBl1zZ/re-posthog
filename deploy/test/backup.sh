#!/usr/bin/env bash
# Backup under load, loss of everything, restore, comparison; then a restore that
# keeps the log, a killed backup, a damaged one, and retention.
source "$(dirname "$0")/lib.sh"
begin backup 22430
analytics install --image standin:1 --bind "127.0.0.1:$PORT" > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail install; }

# --- under load
load "$WORK/acked" 8 > "$WORK/load" & loader=$!
sleep 6
# In place of `./analytics migrate`: it writes the same number to one file after the other.
# With one of another installation, which must go on.
trap 'code=$?; docker rm -f "$COMPOSE_PROJECT_NAME-migrate-"{"$COMPOSE_PROJECT_NAME",another} > /dev/null 2>&1 || true; set +e; (exit $code); end' EXIT
# shellcheck disable=SC2016
for project in "$COMPOSE_PROJECT_NAME" another; do
  docker run -d --name "$COMPOSE_PROJECT_NAME-migrate-$project" --label job=rewrite --label lane=pack --memory 100m --label "analytics.migrate=$project" \
    -v "${COMPOSE_PROJECT_NAME}_app-data:/data" --entrypoint bash "$POSTGRES_IMAGE" -c 'mkdir -p /data/ingest
      for ((n = 1; ; n++)); do echo "$n" 1<> "/data/ingest/$1-a"; echo "$n" 1<> "/data/ingest/$1-b"; done' _ "$project" > /dev/null
done
# Slow, so that ingestion goes on between the steps: a copy that is taken in the
# wrong order, or not at the moment of the log, then differs.
# shellcheck disable=SC2016
wrap_docker 'case "$*" in *pg_dump*|*"--signal STOP"*) sleep 2;; esac'
started=$(date +%s.%N)
quietly with_wrapped backup
ended=$(date +%s.%N)
# Traefik does not send requests to a container that is not healthy.
[[ $(docker inspect -f '{{.State.Health.Status}} {{.State.Health.FailingStreak}}' "$(service app)") == 'healthy 0' ]] || fail 'the backup makes the app unhealthy'
# shellcheck disable=SC2016
moves() { docker exec "$COMPOSE_PROJECT_NAME-migrate-$COMPOSE_PROJECT_NAME" bash -c 'before=$(< "$1"); sleep 0.5; [[ $(< "$1") != "$before" ]]' _ "/data/ingest/$COMPOSE_PROJECT_NAME-a"; }
moves || fail 'the migration does not go on after the backup'
docker rm -f "$COMPOSE_PROJECT_NAME-migrate-"{"$COMPOSE_PROJECT_NAME",another} > /dev/null
sleep 2
kill "$loader"; wait "$loader"
id=$(analytics backups | cut -d' ' -f1)
# One by one: tar prints them in the order of the archive.
number() { inside "zstd -dc /b/$id/log.tar.zst | tar -xOf - ingest/$COMPOSE_PROJECT_NAME-$1"; }
first=$(number a) second=$(number b)
((first > 100 && (first == second || first == second + 1))) || fail "the migration was not paused: $first and $second"
check 'a migration is paused with the app, and goes on'
[[ $id == 2*Z ]] || fail 'no backup'
analytics verify "$id" > /dev/null
check "backup ${id}: $(sed -n 's/.* done in //p' "$WORK/out"), $(cat "$WORK/load")"
awk -v end="$started" '$1 < end' "$WORK/acked" > "$WORK/before"
during=$(awk -v a="$started" -v b="$ended" '$1 >= a && $1 <= b' "$WORK/acked" | wc -l)
((during > 100)) || fail "only $during events during the backup"
inside "zstd -dc /b/$id/log.tar.zst | tar -tf -" > "$WORK/log"
if grep -qE '(^|/)id$' "$WORK/log"; then fail 'the backup has the id of the log'; fi
grep -qx 'log/copy-of' "$WORK/log" || fail 'the backup does not say which log it is a copy of'
position=$(inside "zstd -dc /b/$id/log.tar.zst | tar -xOf - log/events/positions")
segment=$(grep -oE 'events/[0-9]+' "$WORK/log" | sort | tail -1)
last=$(inside "zstd -dc /b/$id/log.tar.zst | tar -xOf - log/$segment-1.seg | wc -l")
end=$((10#${segment#events/} + last)) committed=$(grep -oE '[0-9]+' <<< "$position" | head -1)
# Otherwise the restore proves little about the log.
((end > committed)) || fail 'no event was waiting in the log'
echo "the log in the backup ends at $end and is processed up to $committed; $during events arrived during the backup"
old_id=$(state id) old_end=$(state end)

# --- total loss
destroy
[[ -z $(docker volume ls -q --filter "label=com.docker.compose.project=$COMPOSE_PROJECT_NAME") ]] || fail 'volumes are left'
analytics install > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'install after the loss'; }
refuses 'is not a backup' "$DIR/analytics" restore nonsense
refuses 'nothing was changed' "$DIR/analytics" restore "$id" <<< no
analytics restore "$id" --yes > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail restore; }
drained
stored "$WORK/before"
cut -d' ' -f2 "$WORK/acked" | sort > "$WORK/all"
[[ $(comm -13 "$WORK/all" "$WORK/stored" | wc -l) == 0 ]] || fail 'events that were never sent'
[[ $(state id) != "$old_id" ]] || fail 'the restored log has the old id'
[[ $(ch -q 'SELECT count() - uniqExact(uuid) FROM events FINAL') == 0 ]] || fail 'visible duplicates'
exactly_once
[[ $(ch -q "SELECT uniqExact(person_id) FROM events") == "$(pg 'SELECT count(*) FROM persons')" ]] || fail 'persons differ'
check "restore after a total loss: all $(wc -l < "$WORK/before") events from before the backup, $(wc -l < "$WORK/stored") in total"
count=$(recordings) || fail "recordings: $count"
((count > 10)) || fail "only $count recordings"
check "all $count recordings in the index have their file"

# The restored log uses offsets again. Its batches must not count as repeats.
(($(state end) < old_end)) || fail 'the offsets do not overlap, so this tests nothing'
quietly analytics backup
short=$(last_backup)
load_for 5 "$WORK/new"
drained
stored "$WORK/new"
check 'events after the restore are stored, although offsets are used again'

# --- the log survives, the databases do not
sed -i 's/app: { labels/app: { environment: { KEEP_SEGMENTS: "1000000" }, labels/' "$DIR/compose.override.yml"
analytics install > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'changed settings'; }
load "$WORK/kept" 8 > /dev/null & loader=$!
sleep 3
analytics backup > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'second backup'; }
sleep 3
kill "$loader"; wait "$loader"
second=$(analytics backups | tail -1 | cut -d' ' -f1)
docker stop "$(service app)" > /dev/null
ch -q 'DROP TABLE events SYNC'
pg 'TRUNCATE persons CASCADE'
analytics restore "$second" --keep-log --yes > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'restore with the log'; }
drained
for file in kept new before; do stored "$WORK/$file"; done
exactly_once
count=$(recordings) || fail "recordings: $count"
[[ $(ch -q 'SELECT count() - uniqExact(uuid) FROM events FINAL') == 0 ]] || fail 'visible duplicates'
check 'restore that keeps the log: also every event after the backup'
# This one is of the same log, but its position is in a segment that was deleted since.
refuses 'the log on this server cannot be used' "$DIR/analytics" restore "$short" --keep-log --yes
exactly_once
stored "$WORK/kept"
check 'a log that does not reach back is refused, and nothing changes'

# --- a backup that is killed while the app is paused
app_pid=$(docker inspect -f '{{.State.Pid}}' "$(service app)")
is_paused() { grep -q '^State:.T' "/proc/$app_pid/status"; }
caught=''
for _ in {1..20}; do
  PAUSE_LIMIT=4 setsid "$DIR/analytics" backup > /dev/null 2>&1 & victim=$!
  while kill -0 $victim 2>/dev/null; do
    if is_paused; then kill -9 -- -$victim; break; fi
  done
  wait $victim 2>/dev/null || true
  if is_paused; then caught=1; break; fi
done
[[ -n $caught ]] || fail 'never caught the app paused'
sleep 6
if is_paused; then fail 'the app stays paused'; fi
docker ps -q --filter "volume=${COMPOSE_PROJECT_NAME}_app-data" --filter "ancestor=$POSTGRES_IMAGE" | xargs -r docker rm -f > /dev/null
check 'the app goes on when a backup is killed'

# --- retention, damage, another key
# Without .env, as when a panel started the stack.
mv "$DIR/.env" "$WORK/env"
BACKUP_KEEP=2 analytics backup > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'third backup'; }
mv "$WORK/env" "$DIR/.env"
[[ $(analytics backups | wc -l) == 2 ]] || fail 'retention'
if inside "ls -A /b | grep -v -e '^2.*Z$' -e '^recordings$' -e '^.clickhouse$' -e '^owner$' -e '^.checked$' -e '^.lock$'"; then fail 'left-over files'; fi
inside "cd /b/recordings && find . -type f -printf '%P\n' | sort > /tmp/a; cat /b/2*Z/recordings.tsv | awk '{ print substr(\$1, 1, 2) \"/\" \$1 }' | sort -u | cmp - /tmp/a" ||
  fail 'recordings that no backup needs'
third=$(analytics backups | tail -1 | cut -d' ' -f1)
key=$(sed -n 's/^SECRET_KEY=//p' "$DIR/.env")
sed -i "s|^SECRET_KEY=.*|SECRET_KEY=${key/[a-z]/0}|" "$DIR/.env"
analytics install > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'another key'; }
refuses 'SECRET_KEY is not the one' "$DIR/analytics" restore "$third" --yes
inside "f=\$(head -1 /b/$third/recordings.tsv | cut -f1); printf x | dd of=/b/recordings/\${f:0:2}/\$f conv=notrunc status=none"
refuses FAILED "$DIR/analytics" verify "$third"
inside "echo x >> /b/$third/postgres.dump"
refuses 'postgres.dump: FAILED' "$DIR/analytics" restore "$third" --yes --new-key
drained
stored "$WORK/kept"
check 'retention, another key, damaged files'
