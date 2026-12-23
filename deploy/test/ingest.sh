#!/usr/bin/env bash
# The files of ingestion in both kinds of restore. Events that were set aside are nowhere else.
source "$(dirname "$0")/lib.sh"
begin ingest 22470
sed -i 's/app: { labels/app: { environment: { KEEP_SEGMENTS: "1000000", INGEST_DELAY: "0.2" }, labels/' "$DIR/compose.override.yml"
quietly analytics install --image standin:1 --bind "127.0.0.1:$PORT"

# Sends events that ingestion parks, and adds their ids to the file.
park() { # file
  python3 - "$URL" "$1" <<'END'
import json, sys, urllib.request, uuid
events = [{"uuid": str(uuid.uuid4()), "distinct_id": "parked", "at": "2026-12-22 10:00:00", "park": True} for _ in range(20)]
urllib.request.urlopen(sys.argv[1] + "/e/", json.dumps(events).encode())
open(sys.argv[2], "a").writelines(f"0 {event['uuid']}\n" for event in events)
END
  drained
}
parked() { in_data 'ls /data/ingest/parked | wc -l'; }
release() {
  curl -fsS -X POST "$URL/release" > /dev/null
  for _ in {1..100}; do if [[ $(parked) == 0 ]]; then return; fi; sleep 0.2; done
  fail 'parked events are not released'
}
unreadable() { in_data "mkdir -p /data/ingest/unreadable && echo x > /data/ingest/unreadable/$1 && chown -R 65532:65532 /data/ingest"; }
# An exception that waits for its source map. The stand-in leaves these files alone.
wait_for_map() { in_data "mkdir -p /data/ingest/waiting && echo x > /data/ingest/waiting/$1 && chown -R 65532:65532 /data/ingest"; }
start_load() { # file
  load "$1" 8 > /dev/null & loader=$!
  sleep 2
}
stop_load() { kill "$loader"; wait "$loader"; }

restore_of_everything() {
  park "$WORK/parked"
  unreadable old
  wait_for_map old
  start_load "$WORK/lost"
  quietly analytics backup
  stop_load
  release
  in_data 'rm /data/ingest/waiting/old'
  wait_for_map new
  unreadable new
  # Left behind, it would be the plan of another batch.
  quietly analytics restore "$(last_backup)" --yes
  exactly_once
  [[ $(parked) == 20 ]] || fail "$(parked) of 20 parked events are back"
  [[ $(in_data 'ls /data/ingest/unreadable') == old ]] || fail 'not the unreadable files of the backup'
  [[ $(in_data 'ls /data/ingest/waiting') == old ]] || fail 'not the waiting exceptions of the backup'
  release
  stored "$WORK/parked"
  quietly analytics restore --finish
}

restore_that_keeps_the_log() {
  park "$WORK/kept"
  wait_for_map old
  start_load "$WORK/acked"
  quietly analytics backup
  sleep 1
  # These are now only in ClickHouse, which is about to be replaced.
  release
  in_data 'rm /data/ingest/waiting/old'
  stop_load
  wait_for_map new
  park "$WORK/kept"
  unreadable current
  # As if the app had crashed with a plan. It does not fit the position of the backup.
  in_data "echo '[1, 2]' > /data/ingest/batch"
  quietly analytics restore "$(last_backup)" --keep-log --yes
  exactly_once
  [[ $(parked) == 40 ]] || fail "$(parked) parked events, not 40"
  [[ $(in_data 'ls /data/ingest/waiting' | xargs) == 'new old' ]] || fail 'waiting exceptions are missing'
  in_data 'test -e /data/ingest/unreadable/current' || fail 'the unreadable files are gone'
  release
  stored "$WORK/kept"
  stored "$WORK/acked"
}

run_cases restore_of_everything restore_that_keeps_the_log
