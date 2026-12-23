#!/usr/bin/env bash
# Updates of the real image under load: with new migrations, with one that fails, and
# back. Nothing that was accepted may be lost. Needs the images of variants.sh.
source "$(dirname "$0")/lib.sh"
begin update-real 22490
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
image() { docker inspect -f '{{.Config.Image}}' "$(service app)"; }
newer() { pg "SELECT count(*) FROM information_schema.tables WHERE table_name = 'newer'"; }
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
start_load() { client load "$WORK/sent-$1" 600 & loader=$!; sleep 3; }
stop_load() { sleep 3; kill "$loader"; wait "$loader" 2> /dev/null || true; }
back() { grep -- '--with-version --keep-log' "$WORK/out" | tail -1; }

quietly analytics install --image analytics:old --bind "127.0.0.1:$PORT" --url "$URL"
client signup
start_load update
SECONDS=0
quietly analytics update analytics:new
echo "update in $SECONDS s"
stop_load
[[ $(image) == analytics:new && $(newer) == 1 ]] || fail 'the new version did not migrate'
complete
check "a newer version with migrations, under load, $(wc -l < "$WORK/sent-all.tmp") events"

way=$(back)
start_load back
SECONDS=0
quietly bash -c "$way --yes"
echo "back in $SECONDS s"
stop_load
[[ $(image) == analytics:old && $(newer) == 0 ]] || fail 'not back at the old version'
complete
check "back to the old version, under load, $(wc -l < "$WORK/sent-all.tmp") events"
quietly analytics restore --finish

start_load broken
SECONDS=0
if analytics update analytics:broken > "$WORK/out" 2>&1; then fail 'a failed migration counts as an update'; fi
((SECONDS < 240)) || fail "it took $SECONDS s to see that"
echo "refused in $SECONDS s"
grep -q 'migration 901' "$WORK/out" || { cat "$WORK/out"; fail 'does not say which migration'; }
quietly bash -c "$(back)"
stop_load
[[ $(image) == analytics:old && $(newer) == 0 ]] || fail 'not back at the old version'
complete
check "back after a migration that failed, under load, $(wc -l < "$WORK/sent-all.tmp") events"
