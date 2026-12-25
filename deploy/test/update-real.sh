#!/usr/bin/env bash
# Updates of the real image under load: with new migrations, with one that fails, and
# back. Nothing that was accepted may be lost. The images are two versions of which the
# second one has more migrations. Usage: update-real.sh <old image> <new image>
source "$(dirname "$0")/lib.sh"
begin update-real 22490
old=$1 new=$2
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
image() { docker inspect -f '{{.Config.Image}}' "$(service app)"; }
columns() { pg "SELECT table_name || '.' || column_name FROM information_schema.columns WHERE table_schema = 'public'" | LC_ALL=C sort; }
migrations() { pg 'SELECT count(*) FROM _sqlx_migrations WHERE success'; }
complete() {
  local _
  cat "$WORK"/sent-* > "$WORK/sent-all.tmp"
  for _ in {1..120}; do
    if (stored "$WORK/sent-all.tmp") 2> /dev/null; then break; fi
    sleep 1
  done
  stored "$WORK/sent-all.tmp"
  [[ $(ch -q 'SELECT count() = uniqExact(uuid) FROM events FINAL') == 1 ]] || fail 'events are stored twice'
  for _ in {1..60}; do if client check 2> /dev/null; then return; fi; sleep 1; done
  client check
}
# Each event is in its session, and got there by itself: not as something to be made later.
sessions() {
  local _ same
  if docker logs "$(service app)" 2>&1 | grep -m 3 'stored without their sessions'; then fail 'events are stored without their sessions'; fi
  same=$(ch -q "SELECT count() FROM system.tables WHERE database = 'analytics' AND arrayExists(one -> one != database, extractAll(create_table_query, '\\\\b(analytics(?:_[a-z0-9_]+)?)\\\\.'))")
  [[ $same == 0 ]] || fail "$same tables or views name another database"
  # The job for it runs every five minutes.
  pg "INSERT INTO jobs (kind) VALUES ('persons.keep_sessions')"
  for _ in {1..120}; do
    same=$(ch -q "SELECT (SELECT count() FROM sessions_ready) > 0 AND (SELECT count() FROM sessions_changed) = 0 AND
      (SELECT groupBitXor(cityHash64(session_key, first, last)) FROM (SELECT cityHash64(session_id) AS session_key, min(timestamp) AS first, max(timestamp) AS last FROM events FINAL WHERE session_id != '' GROUP BY team_id, session_id)) =
      (SELECT groupBitXor(cityHash64(session_key, first, last)) FROM (SELECT session_key, min(started_at) AS first, max(ended_at) AS last FROM sessions GROUP BY team_id, session_key))")
    if [[ $same == 1 ]]; then return; fi
    sleep 1
  done
  fail 'the sessions are not those of the events'
}
# With exec, so that `kill` stops Python itself.
start_load() { (exec python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" load "$WORK/sent-$1" 600) & loader=$!; sleep 3; }
stop_load() { sleep 3; kill "$loader"; wait "$loader" 2> /dev/null || true; }
back() { grep -- '--with-version --keep-log' "$WORK/out" | tail -1; }

quietly analytics install --image "$old" --bind "127.0.0.1:$PORT" --url "$URL"
client signup
columns > "$WORK/columns"
before=$(migrations)
start_load update
SECONDS=0
quietly analytics update "$new"
echo "update in $SECONDS s"
stop_load
[[ $(image) == "$new" && $(migrations) -gt $before ]] || fail 'the new version did not migrate'
echo "Postgres migrations: $before, then $(migrations)"
added=$(columns | LC_ALL=C comm -13 "$WORK/columns" - | sed -n 1p)
[[ -n $added ]] || fail 'the new version has no new column'
table=${added%.*}
# A version can have new columns only, and no new table.
if grep -q "^$table\." "$WORK/columns"; then
  obstacle="ALTER TABLE $table ADD COLUMN ${added#*.} int" clear="ALTER TABLE $table DROP COLUMN IF EXISTS ${added#*.}"
else
  obstacle="CREATE TABLE $table (in_the_way int)" clear="DROP TABLE IF EXISTS $table"
fi
complete
sessions
check "a newer version with migrations, under load, $(wc -l < "$WORK/sent-all.tmp") events"

way=$(back)
start_load back
SECONDS=0
quietly bash -c "$way --yes"
echo "back in $SECONDS s"
stop_load
[[ $(image) == "$old" && $(migrations) == "$before" ]] || fail 'not back at the old version'
complete
check "back to the old version, under load, $(wc -l < "$WORK/sent-all.tmp") events"
quietly analytics restore --finish

# In the way of a migration, so that the database refuses it.
pg "$obstacle"
start_load broken
SECONDS=0
if analytics update "$new" > "$WORK/out" 2>&1; then fail 'a failed migration counts as an update'; fi
((SECONDS < 240)) || fail "it took $SECONDS s to see that"
echo "refused in $SECONDS s"
grep 'refuses migration' "$WORK/out" || { cat "$WORK/out"; fail 'does not say which migration'; }
quietly bash -c "$(back)"
stop_load
[[ $(image) == "$old" && $(migrations) == "$before" ]] || fail 'not back at the old version'
complete
check "back after a migration that failed, under load, $(wc -l < "$WORK/sent-all.tmp") events"

# As somebody who gives up a day later: to a backup that the old version made, without the log that
# came after it. All that was accepted before the backup is there, and nothing of what came later.
quietly analytics restore --finish
pg "$clear"
start_load last
sleep 5
quietly analytics backup
id=$(last_backup)
stop_load
# Of what was accepted while the backup ran, a part is in it.
mv "$WORK/sent-last" "$WORK/around"
cp "$WORK/sent-all.tmp" "$WORK/known"
persons=$(pg 'SELECT count(*) FROM persons')
quietly analytics update "$new"
client load "$WORK/after" 10
# This database was restored before.
sessions
quietly analytics restore "$id" --with-version --yes
[[ $(image) == "$old" && $(migrations) == "$before" ]] || fail 'not back at the old version'
rm "$WORK"/sent-*
cp "$WORK/known" "$WORK/sent-known"
complete
kept() { sort <(cut -d' ' -f2 "$1") | comm -12 - "$WORK/stored" | wc -l; }
(($(kept "$WORK/around") > 0)) || fail "the backup has nothing of the seconds before it"
(($(kept "$WORK/after") == 0)) || fail 'events from after the backup are there'
echo "around the backup $(wc -l < "$WORK/around") events were accepted, $(kept "$WORK/around") of them are there; persons: $persons before the update, $(pg 'SELECT count(*) FROM persons') now"
client load "$WORK/sent-later" 3
complete
check "a restore of a backup of the old version: it runs, has all $(wc -l < "$WORK/known") events from before, none of $(wc -l < "$WORK/after") from after, and takes new ones"
