#!/usr/bin/env bash
# Update to a good version, then to a broken one, and back with the printed command.
source "$(dirname "$0")/lib.sh"
begin update 22420
# Going back needs a log that keeps what it has processed since the backup.
sed -i 's/app: { labels/app: { environment: { KEEP_SEGMENTS: "1000000" }, labels/' "$DIR/compose.override.yml"
# On a busy server a health check comes too late now and then.
cat >> "$DIR/compose.override.yml" <<'END'
x-sick: &sick { test: "test ! -e /tmp/sick && pg_isready -q -h 127.0.0.1 -U analytics", interval: 1s, retries: 1 }
END
sed -i 's/^  postgres: { labels/  postgres: { healthcheck: *sick, labels/' "$DIR/compose.override.yml"
# An alias must come after what it names.
{ grep '^x-sick' "$DIR/compose.override.yml"; grep -v '^x-sick' "$DIR/compose.override.yml"; } > "$WORK/override"
cp "$WORK/override" "$DIR/compose.override.yml"
# A checkout with version tags, as on a real server.
git init -q --bare "$WORK/origin"
git -C "$DIR" init -qb master
git -C "$DIR" remote add origin "$WORK/origin"
commit() { git -C "$DIR" add -A && git -C "$DIR" -c user.name=t -c user.email=t@t commit -qm "$1" && git -C "$DIR" tag "$1"; }
commit v1
echo '# new in version 2' >> "$DIR/compose.yml"
commit v2
git -C "$DIR" push -q origin v1 v2
git -C "$DIR" checkout -q v1
git -C "$DIR" tag -d v2 > /dev/null
repository=$(sed -n 's/^REPOSITORY=//p' "$DIR/analytics")
docker tag standin:1 "$repository:v1"
docker tag standin:2 "$repository:v2"
docker tag standin:2 "$repository:v9"

analytics install --bind "127.0.0.1:$PORT" > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail install; }
grep -qx "ANALYTICS_IMAGE=$repository:v1" "$DIR/.env" || fail 'the image does not follow the tag'
load "$WORK/acked" > "$WORK/load" & loader=$!
sleep 3
analytics update v2 > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail update; }
[[ $(state version) == 2 ]] || fail 'not version 2'
tail -1 "$DIR/compose.yml" | grep -q 'version 2' || fail 'the files are still version 1'
[[ $(analytics backups | wc -l) == 1 ]] || fail 'no backup before the update'
grep -q 'To go back later' "$WORK/out" || fail 'does not say how to go back'
refuses 'there is no version v9' "$DIR/analytics" update v9
check 'update'

sleep 2
if READY_TIMEOUT=15 analytics update standin:broken > "$WORK/out" 2>&1; then fail 'a broken version was accepted'; fi
sleep 2
kill "$loader"; wait "$loader"
grep -q 'THE NEW VERSION DOES NOT RUN' "$WORK/out" || fail 'does not say that the new version does not run'
back=$(grep -- '--with-version --keep-log' "$WORK/out" | tail -1) || { cat "$WORK/out"; fail 'no way back'; }
# Everything accepted since the backup, also by the broken version, survives.
bash -c "$back" > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'going back'; }
[[ $(state version) == 2 ]] || fail 'not back at version 2'
drained
stored "$WORK/acked"
check "back from a broken version, all $(wc -l < "$WORK/acked") events are there"

docker exec "$(service postgres)" touch /tmp/sick
until [[ $(docker inspect -f '{{.State.Health.Status}}' "$(service postgres)") == unhealthy ]]; do sleep 0.2; done
analytics update "$repository:v1" > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'an update while Postgres misses its health check'; }
[[ $(state version) == 1 ]] || fail 'not version 1'
grep -q 'a service was not healthy' "$WORK/out" || fail 'the health check was not missed'
grep -q "updated: $repository:v1 runs" "$WORK/out" || fail 'does not say that the new version runs'
check 'an update while Postgres misses its health check'
docker rmi "$repository:v1" "$repository:v2" "$repository:v9" > /dev/null
