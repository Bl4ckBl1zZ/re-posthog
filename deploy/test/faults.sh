#!/usr/bin/env bash
# What goes wrong around backups: kills, a wrong clock, a large segment, a crashing app.
source "$(dirname "$0")/lib.sh"
begin faults 22450
sed -i 's/app: { labels/app: { environment: { SEGMENT: "1000000", KEEP_SEGMENTS: "1000000" }, labels/' "$DIR/compose.override.yml"
quietly analytics install --image standin:1 --bind "127.0.0.1:$PORT"

# A backup that was killed after it copied recordings, and before it listed them.
killed_backup_loses_no_recordings() {
  # A busy computer sends few in 2 s.
  for _ in {1..20}; do
    load_for 2 "$WORK/acked"
    if (($(in_data 'find /data/blobs -type f | wc -l') > 50)); then break; fi
  done
  drained
  # The right names and sizes, but the content was not written yet.
  in_data 'cd /data/blobs && find . -type f | xargs sha256sum | cut -c 1-64' | docker run --rm -i --label job=rewrite \
    --label lane=pack --memory 300m -v "$DIR/backups:/b" --entrypoint bash "$POSTGRES_IMAGE" -c \
    'mkdir -p /b/recordings; cd /b/recordings; while read -r sum; do mkdir -p "${sum:0:2}"; echo "${sum:0:2}/$sum"; done | xargs truncate -s 1800'
  quietly analytics backup
  local id there listed
  id=$(last_backup)
  there=$(in_data 'find /data/blobs -type f | wc -l') listed=$(inside "wc -l < /b/$id/recordings.tsv")
  [[ $there -gt 50 && $listed == "$there" ]] || fail "$listed of $there recordings are in the backup"
  quietly analytics verify "$id"
  inside "cd /b/recordings && ! find . -type f | xargs grep -LE '[0-9a-f]' | grep ." || fail 'half a recording is in the backup'
}

# The app erases deleted data by writing a file again under its old name.
erased_data_leaves_the_backups() {
  local before file old new
  before=$(last_backup)
  IFS=$'\t' read -r old file _ < <(inside "head -1 /b/$before/recordings.tsv")
  in_data "cd /data/blobs && head -c 1800 /dev/zero > .tmp-x && mv .tmp-x '$file'"
  sleep 1
  BACKUP_KEEP=2 quietly analytics backup
  quietly analytics verify "$before"
  quietly analytics verify "$(last_backup)"
  new=$(inside "awk -F '\t' '\$2 == \"$file\" { print \$1 }' /b/$(last_backup)/recordings.tsv")
  [[ $new == "$(head -c 1800 /dev/zero | sha256sum | cut -c 1-64)" ]] || fail 'the backup has the old content'
  inside "test -e /b/recordings/${old:0:2}/$old" || fail 'the older backup lost its content'
  sleep 1
  BACKUP_KEEP=1 quietly analytics backup
  inside "test ! -e /b/recordings/${old:0:2}/$old" || fail 'erased data is still there'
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

# The app ends itself after an error of the disk, and must come back.
the_app_starts_again() {
  local pid now _
  # A backup pauses the app, which must not count as stopped by hand.
  quietly analytics backup
  load_for 1 "$WORK/acked"
  for _ in {1..6}; do
    pid=$(docker inspect -f '{{.State.Pid}}' "$(service app)")
    [[ $pid -gt 1 ]] || fail "the app does not run: $(docker inspect -f '{{json .State}}' "$(service app)")"
    docker run --rm --label job=rewrite --label lane=pack --memory 100m --pid host --cap-drop ALL --cap-add KILL --entrypoint bash \
      "$POSTGRES_IMAGE" -c "kill -9 $pid"
    for _ in {1..300}; do
      now=$(docker inspect -f '{{.State.Pid}}' "$(service app)")
      if [[ $now -gt 1 && $now != "$pid" && $(curl -s -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]]; then break; fi
      sleep 0.2
    done
  done
  [[ $(docker inspect -f '{{.RestartCount}}' "$(service app)") -ge 5 ]] || fail 'the app was not started again'
  # Restarts of the past are no reason to give up.
  quietly analytics backup
  quietly analytics restore "$(last_backup)" --keep-log --yes
  if grep -q 'keeps crashing' "$WORK/out"; then fail 'counts old restarts'; fi
  exactly_once
  stored "$WORK/acked"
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

# To look whether the app stands still can take seconds. That is not a pause that was too long.
a_slow_server_can_be_backed_up() {
  # shellcheck disable=SC2016
  wrap_docker 'args=(); for word in "$@"; do case $word in *"still()"*) word="sleep 3; $word" ;; esac; args+=("$word"); done; set -- "${args[@]}"'
  load_for 2 "$WORK/acked"
  quietly with_wrapped backup
  quietly analytics verify "$(last_backup)"
}

# After the limit the app goes on by itself, so the copy is not of one moment.
a_pause_over_the_limit_is_refused() {
  local before
  before=$(last_backup)
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in *copy-log*) sleep 6 ;; esac'
  PAUSE_LIMIT=3 refuses 'copying the log took too long' with_wrapped backup
  [[ $(last_backup) == "$before" ]] || fail 'the backup is in the list'
  exactly_once
}

run_cases killed_backup_loses_no_recordings erased_data_leaves_the_backups wrong_clock_deletes_nothing retention_keeps_the_newest_complete \
  a_much_smaller_backup_deletes_nothing growing_segment_is_copied another_installation_is_refused the_app_starts_again \
  a_slow_server_can_be_backed_up a_pause_over_the_limit_is_refused crash_loop_does_not_stop_an_update
