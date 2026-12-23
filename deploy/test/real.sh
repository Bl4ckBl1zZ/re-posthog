#!/usr/bin/env bash
# Install, backup and restore with the real image. Usage: real.sh <image>
source "$(dirname "$0")/lib.sh"
begin real 22480
image=$1
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
# All events of the file are stored once, and the client finds its data through the app.
complete() { # file
  local _ counts
  for _ in {1..90}; do
    if (stored "$1") 2> /dev/null; then
      counts=$(ch -q 'SELECT count() = uniqExact(uuid) FROM events FINAL')
      [[ $counts == 1 ]] || fail 'events are stored twice'
      # Properties of persons reach ClickHouse a little later.
      for _ in {1..30}; do
        if client check 2> /dev/null; then return; fi
        sleep 1
      done
      client check || fail 'the app does not find the data'
      return
    fi
    sleep 1
  done
  docker logs --tail 20 "$(service app)"
  stored "$1"
}

# The app collects recordings for 30 seconds before it writes a file.
recorded() {
  local _
  for _ in {1..60}; do
    if [[ $(ch -q 'SELECT count() FROM replay_blocks') -gt 0 ]]; then return; fi
    sleep 1
  done
  fail 'no recording is stored'
}
# Every recording in the index has its file.
files() {
  ch -q 'SELECT DISTINCT location FROM replay_blocks FINAL' | sort > "$WORK/index"
  in_data "cd /data/blobs && find . -type f -printf '%P\\n'" | sort > "$WORK/files"
  [[ -s $WORK/index && -z $(comm -23 "$WORK/index" "$WORK/files") ]] || { head -3 "$WORK/index" "$WORK/files"; fail 'recordings without a file'; }
}

quietly analytics install --image "$image" --bind "127.0.0.1:$PORT" --url "$URL"
quietly analytics install
check 'install, twice'
client signup
client load "$WORK/before" 3
complete "$WORK/before"
recorded
files
check 'sign-up, events, a merge of persons, a recording'

client load "$WORK/during" 12 & loader=$!
sleep 1
quietly analytics backup
id=$(last_backup)
quietly analytics verify "$id"
wait "$loader"
complete "$WORK/during"
listed=$(inside "grep -vc replay-installation /b/$id/recordings.tsv") || fail 'no recording in the backup'
check "backup during load, $listed recordings in it"

quietly analytics restore "$id" --keep-log --yes
complete "$WORK/before"
complete "$WORK/during"
quietly analytics restore --finish
recorded
files
check 'restore that keeps the log: every event, none twice'

quietly analytics restore "$id" --yes
complete "$WORK/before"
client load "$WORK/later" 2
complete "$WORK/later"
quietly analytics backup
recorded
files
check 'restore of everything, and it goes on'

destroy
quietly analytics install
sleep 1
refuses 'another installation' "$DIR/analytics" backup
quietly analytics restore "$(last_backup)" --yes
complete "$WORK/before"
complete "$WORK/later"
client load "$WORK/later" 1
complete "$WORK/later"
quietly analytics backup
recorded
files
check 'a new server from the backup folder and .env'
