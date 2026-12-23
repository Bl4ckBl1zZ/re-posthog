#!/usr/bin/env bash
# What goes wrong around backups: kills, a wrong clock, a large segment, a crashing app.
source "$(dirname "$0")/lib.sh"
begin faults 22450
sed -i 's/app: { labels/app: { environment: { SEGMENT: "1000000", KEEP_SEGMENTS: "1000000" }, labels/' "$DIR/compose.override.yml"
quietly analytics install --image standin:1 --bind "127.0.0.1:$PORT"

# A backup that was killed after it copied recordings, and before it listed them.
killed_backup_loses_no_recordings() {
  load_for 2 "$WORK/acked"
  drained
  # The same names and sizes, but half of them were not written yet.
  in_data "tar -C /data/blobs -cf - ." > "$WORK/blobs.tar"
  docker run --rm -i --label job=rewrite --label lane=pack --memory 300m -v "$DIR/backups:/b" --entrypoint bash "$POSTGRES_IMAGE" -c \
    'mkdir -p /b/recordings; tar -C /b/recordings -xf -; find /b/recordings -type f | sed -n "1~2p" | xargs -n 50 truncate -s 0
     find /b/recordings -type f | sed -n "1~2p" | xargs -n 50 truncate -s 1800' < "$WORK/blobs.tar"
  quietly analytics backup
  local id there listed
  id=$(last_backup)
  there=$(in_data 'find /data/blobs -type f | wc -l') listed=$(inside "wc -l < /b/$id/recordings.sha256")
  [[ $there -gt 50 && $listed == "$there" ]] || fail "$listed of $there recordings are in the backup"
  quietly analytics verify "$id"
  inside "cd /b/recordings && ! find . -type f | xargs grep -LE '[0-9a-f]' | grep ." || fail 'half a recording is in the backup'
}

wrong_clock_deletes_nothing() {
  quietly analytics backup
  local id
  id=$(last_backup)
  inside "cp -a /b/$id /b/29990101T000000Z"
  BACKUP_KEEP=1 refuses 'clock' "$DIR/analytics" backup
  inside "test -s /b/$id/SHA256SUMS && test -s /b/29990101T000000Z/SHA256SUMS" || fail 'a backup is gone'
  inside "rm -r /b/29990101T000000Z"
}

retention_keeps_the_newest_complete() {
  local good incomplete new
  good=$(last_backup)
  sleep 2
  incomplete=$(date -u -d '1 second ago' +%Y%m%dT%H%M%SZ)
  inside "mkdir /b/$incomplete"
  BACKUP_KEEP=2 quietly analytics backup
  new=$(last_backup)
  [[ $new > $incomplete ]] || fail 'the new backup is gone'
  [[ $(analytics backups | cut -d' ' -f1 | tr '\n' ' ') == "$good $new " ]] || fail "wrong backups are left: $(analytics backups)"
  inside "rm -rf /b/$incomplete"
}

# After data was lost, the old backups are the ones that matter.
a_much_smaller_backup_deletes_nothing() {
  local old
  old=$(last_backup)
  inside "truncate -s 50M /b/$old/clickhouse.tar"
  sleep 1
  BACKUP_KEEP=1 quietly analytics backup
  grep -q 'much smaller' "$WORK/out" || fail 'no warning'
  inside "test -d /b/$old" || fail 'the large backup is gone'
  inside "rm -r /b/$old"
}

# The newest file of a stream is `end`, not the segment that grows.
growing_segment_is_copied() {
  python3 - "$URL" <<'END'
import json, sys, urllib.request, uuid, secrets
for _ in range(8):
    events = [{"uuid": str(uuid.uuid4()), "distinct_id": "big", "at": "2026-12-22 10:00:00", "pad": secrets.token_hex(4 << 20)}]
    urllib.request.urlopen(sys.argv[1] + "/e/", json.dumps(events).encode())
END
  local loader id
  load "$WORK/acked" 16 > /dev/null & loader=$!
  sleep 1
  # Watches the copy until it is packed: nothing that still grows may be in it.
  # shellcheck disable=SC2016
  in_data 'find /data/log -name "*.seg" -size +40M | grep -q . || { echo "no large segment"; exit 1; }
      seen=0; for ((i = 0; i < 2000; i++)); do
      file=$(ls /data/.backup-*/log/events/*.seg 2>/dev/null | tail -1)
      if [[ -n $file ]]; then
        seen=1
        # Nothing if one of them is deleted at this moment.
        mapfile -t inodes < <(stat -c %i "$file" "/data/log/events/${file##*/}" 2>/dev/null)
        if ((${#inodes[@]} == 2)); then if [[ ${inodes[0]} == "${inodes[1]}" ]]; then echo linked; else echo copied; fi; fi
      elif ((seen)); then break; fi
      sleep 0.01; done' > "$WORK/linked" & local watcher=$!
  quietly analytics backup
  kill "$loader"; wait "$loader"
  wait "$watcher"
  grep -q copied "$WORK/linked" || fail 'the newest segment was not copied, or never seen'
  # The other files of the log already have two names when it is not copied yet.
  [[ $(tail -1 "$WORK/linked") == copied ]] || fail 'the segment that still grows was not copied'
  id=$(last_backup)
  quietly analytics verify "$id"
}

another_installation_is_refused() {
  local ids
  ids=$(analytics backups)
  inside 'cp /b/owner /b/mine; echo another > /b/owner'
  refuses 'another installation' "$DIR/analytics" backup
  inside 'mv /b/mine /b/owner'
  # As another installation with the same folder, while it makes a backup.
  docker run -d --rm --name "$COMPOSE_PROJECT_NAME-lock" --label job=rewrite --label lane=pack --memory 100m -v "$DIR/backups:/b" \
    --entrypoint flock "$POSTGRES_IMAGE" /b/.lock sleep 100 > /dev/null
  sleep 1
  refuses 'another installation is using' "$DIR/analytics" backup
  docker rm -f "$COMPOSE_PROJECT_NAME-lock" > /dev/null
  [[ $(analytics backups) == "$ids" ]] || fail 'backups were changed'
}

crash_loop_does_not_stop_an_update() {
  in_data 'echo 1 > /data/crash'
  docker restart "$(service app)" > /dev/null
  sleep 5
  [[ $(docker inspect -f '{{.RestartCount}}' "$(service app)") -gt 0 ]] || fail 'the app does not crash'
  quietly analytics backup
  quietly analytics update standin:2
  [[ $(state version) == 2 ]] || fail 'not version 2'
  exactly_once
  stored "$WORK/acked"
}

run_cases killed_backup_loses_no_recordings wrong_clock_deletes_nothing retention_keeps_the_newest_complete \
  a_much_smaller_backup_deletes_nothing growing_segment_is_copied another_installation_is_refused crash_loop_does_not_stop_an_update
