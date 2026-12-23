#!/usr/bin/env bash
# Each disk gets full in turn, under load, during backups and during restores. Then the
# disk of the app breaks. Nothing that was accepted may be lost. Each part of the data
# has a small disk of its own (not at the same time as dokploy-here.sh, which keeps them
# busy), a file that is mounted, so this needs sudo and 20 GB.
# Usage: [PARTS="load broken"] full-disk.sh <image> [load|backup|restore|broken]. Without
# a part, all of them or those in PARTS, at the same time.
if [[ -z ${2:-} ]]; then
  set -euo pipefail
  pids=() failed=0
  read -ra parts <<< "${PARTS:-load backup restore broken}"
  for part in "${parts[@]}"; do bash "$0" "$1" "$part" 2>&1 | sed -u "s/^/$part: /" & pids+=($!); done
  for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
  exit $failed
fi
source "$(dirname "$0")/lib.sh"
image=$1 part=$2
case $part in load) port=22496 ;; backup) port=22497 ;; restore) port=22498 ;; broken) port=22499 ;; *) echo "no part $part" >&2; exit 2 ;; esac
if sudo dmsetup status "pack-full-$part-app" > /dev/null 2>&1; then echo "a test that was killed left its disks: dmsetup remove pack-full-$part-app" >&2; exit 2; fi
begin "full-$part" "$port"
FULL_DISKS=$(mktemp -d "${LANE_DIR:-/tmp}/full-disk.XXXXXX")
export FULL_DISKS
export FULL_NOTE=$WORK/full
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
finish() {
  local code=$? name
  set +e
  # First, or nothing that waits for the disk ends.
  if sudo dmsetup status "$BREAKS" > /dev/null 2>&1; then disk_is good; fi
  destroy > /dev/null 2>&1
  for name in app postgres clickhouse backup; do
    if mountpoint -q "$FULL_DISKS/$name"; then sudo umount "$FULL_DISKS/$name" || sudo umount -l "$FULL_DISKS/$name"; fi
  done
  if sudo dmsetup status "$BREAKS" > /dev/null 2>&1; then sudo dmsetup remove --retry "$BREAKS"; fi
  if [[ -n ${LOOP:-} ]]; then sudo losetup -d "$LOOP"; fi
  # Never through a mounted disk.
  rm -f "$FULL_DISKS"/*.img
  rmdir "$FULL_DISKS"/* "$FULL_DISKS"
  (exit $code)
  end
}
trap finish EXIT
# The disk of the app is behind a device that can answer everything with an error.
BREAKS=$COMPOSE_PROJECT_NAME-app
disk_is() { # good | broken
  local size table
  size=$(sudo blockdev --getsz "$LOOP")
  if [[ $1 == good ]]; then table="0 $size linear $LOOP 0"; else table="0 $size error"; fi
  if ! sudo dmsetup status "$BREAKS" > /dev/null 2>&1; then sudo dmsetup create "$BREAKS" --table "$table"; return; fi
  sudo dmsetup suspend --noflush --nolockfs "$BREAKS"
  sudo dmsetup load "$BREAKS" --table "$table"
  sudo dmsetup resume "$BREAKS"
}
# The log leaves 5 GB of its disk free.
for disk in app:9000 postgres:1500 clickhouse:2500 backup:2500; do
  name=${disk%:*}
  truncate -s "${disk#*:}M" "$FULL_DISKS/$name.img"
  mkfs.ext4 -q -m 0 "$FULL_DISKS/$name.img"
  mkdir "$FULL_DISKS/$name"
  if [[ $name == app ]]; then
    LOOP=$(sudo losetup --show -f "$FULL_DISKS/$name.img")
    disk_is good
    sudo mount "/dev/mapper/$BREAKS" "$FULL_DISKS/$name"
  else
    sudo mount -o loop "$FULL_DISKS/$name.img" "$FULL_DISKS/$name"
  fi
  sudo mkdir "$FULL_DISKS/$name/data"
done
sudo chown 65532:65532 "$FULL_DISKS/app/data"
echo "BACKUP_DIR=$FULL_DISKS/backup/data" >> "$DIR/.env"
python3 - "$DIR/compose.override.yml" "$FULL_DISKS" <<'END'
import re, sys
text = open(sys.argv[1]).read()
for name in ("app", "postgres", "clickhouse"):
    options = f"driver_opts: {{ type: none, o: bind, device: {sys.argv[2]}/{name}/data }}"
    text, count = re.subn(rf"({name}-data: {{ )", rf"\1{options}, ", text)
    assert count == 1, text
open(sys.argv[1], "w").write(text)
END
fill() { # disk
  # Takes the space without writing it. The last bit with real data.
  sudo fallocate -l "$(df -B1 --output=avail "$FULL_DISKS/$1" | tail -1)" "$FULL_DISKS/$1/filler" 2> /dev/null || true
  sudo dd if=/dev/zero of="$FULL_DISKS/$1/filler.more" bs=4K status=none 2> /dev/null || true
  echo "$1 has $(df -B1 --output=avail "$FULL_DISKS/$1" | tail -1) bytes left" > "$FULL_NOTE"
}
export -f fill
empty() { sudo rm -f "$FULL_DISKS"/*/filler "$FULL_DISKS"/*/filler.more "$FULL_NOTE"; }
# Fills a disk when docker is called with these words, then goes on.
fill_at() { # disk pattern
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in '"$2"') if [[ ! -e $FULL_NOTE ]]; then fill '"$1"'; fi;; esac'
}
ready() { [[ $(curl -s -m 10 -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]]; }
# With exec, so that `kill` stops Python itself.
start_load() { (exec python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" load "$WORK/sent-$1" 900) & loader=$!; sleep 2; }
recovered() { # what
  local _
  empty
  for _ in {1..180}; do if ready; then break; fi; sleep 1; done
  ready || { compose ps -a; docker logs --tail 30 "$(service app)"; docker logs --tail 8 "$(service postgres)"; fail "$1: the app does not come back"; }
  sleep 2
  kill "$loader"; wait "$loader" 2> /dev/null || true
  cat "$WORK"/sent-* > "$WORK/all"
  for _ in {1..120}; do if (stored "$WORK/all") 2> /dev/null; then break; fi; sleep 1; done
  stored "$WORK/all"
  [[ $(ch -q 'SELECT count() = uniqExact(uuid) FROM events FINAL') == 1 ]] || fail "$1: events are stored twice"
  for _ in {1..60}; do if client check 2> /dev/null; then break; fi; sleep 1; done
  client check
  check "$1: all $(wc -l < "$WORK/all") accepted events are there"
}
backups() { sudo bash -c "cd '$FULL_DISKS/backup/data'; $1"; }

quietly analytics install --image "$1" --bind "127.0.0.1:$PORT" --url "$URL"
client signup
client load "$WORK/sent-0" 5
quietly analytics backup
good=$(last_backup)

restarts() { docker inspect -f '{{.RestartCount}}' "$(service app)"; }
part_load() {
  for disk in app postgres clickhouse; do
    before=$(restarts)
    start_load "$disk"
    fill "$disk"
    sleep 15
    cat "$FULL_NOTE"
    # A full disk is no broken one.
    if curl -s "$URL/_ready" | grep -q 'no events are accepted'; then fail "a full disk of $disk counts as broken"; fi
    [[ $(restarts) == "$before" ]] || fail "the app was started again because the disk of $disk is full"
    recovered "the disk of $disk was full"
  done
}

part_backup() {
  for step in 'backup *copy-log*' 'app *copy-log*' 'backup *pg_dump*' 'backup *"BACKUP DATABASE"*' 'backup *" recordings "*' 'backup *" complete "*'; do
    start_load backup
    fill_at "${step%% *}" "${step#* }"
    if with_wrapped backup > "$WORK/out" 2>&1; then
      echo "it got through: $step"
    else
      [[ -e $FULL_NOTE ]] || { cat "$WORK/out"; fail "it failed before the disk was full: $step"; }
      grep -E '^error|No space|space' "$WORK/out" | head -2 | cut -c1-200
      [[ -z $(backups 'ls -d .partial-* .recordings 2>/dev/null; ls .clickhouse') ]] || fail "leaves files: $step"
      [[ -z $(sudo ls -A "$FULL_DISKS/app/data" | grep '^\.backup' || true) ]] || fail "leaves a copy of the log: $step"
    fi
    recovered "full during a backup, $step"
    quietly analytics verify "$good"
  done
  sleep 1
  quietly analytics backup
  quietly analytics verify "$(last_backup)"
  check 'the next backup works'
}

part_restore() {
  for step in 'postgres *pg_restore*' 'clickhouse *"RESTORE DATABASE"*' 'app *prepare-files*' 'app *" log reset "*' \
    'postgres *"RENAME TO analytics_before"*' 'clickhouse *"RENAME DATABASE"*' 'app *switch-files*'; do
    # A full disk makes the log drop what was processed long ago, so the backup must be new.
    quietly analytics backup
    good=$(last_backup)
    start_load restore
    fill_at "${step%% *}" "${step#* }"
    if READY_TIMEOUT=70 with_wrapped restore "$good" --keep-log --yes > "$WORK/out" 2>&1; then
      echo "it got through: $step"
    else
      [[ -e $FULL_NOTE ]] || { cat "$WORK/out"; fail "it failed before the disk was full: $step"; }
      grep -E '^error|^warning|space' "$WORK/out" | tail -2 | cut -c1-200
      empty
      if [[ -e $DIR/.restore ]]; then
        for _ in {1..60}; do if pg 'SELECT 1' > /dev/null 2>&1; then break; fi; sleep 1; done
        quietly analytics restore --continue
      fi
    fi
    recovered "full during a restore, $step"
    if [[ -n $(sudo find "$FULL_DISKS/app/data" -maxdepth 1 -name '*.before-*') ]]; then quietly analytics restore --finish; fi
  done
}

status() { curl -s -m 10 -o /dev/null -w '%{http_code}' "$@"; }
# It must not restart for ever, count as ready, or accept anything.
stays_up_broken() {
  local _ before
  for _ in {1..90}; do if curl -s "$URL/_ready" | grep -q 'no events are accepted'; then break; fi; sleep 1; done
  curl -s "$URL/_ready" | grep -q 'no events are accepted' || { docker logs --tail 30 "$(service app)"; fail 'no reason in /_ready'; }
  sleep 5
  before=$(restarts)
  sleep 40
  [[ $(restarts) == "$before" ]] || fail 'the app is started again and again'
  [[ $(docker inspect -f '{{.State.Health.Status}}' "$(service app)") == healthy ]] || fail 'the container is not healthy, so a proxy hides the pages'
  [[ $(status "$URL/_ready") == 503 && $(status -H "Accept: text/html" "$URL/login") == 200 ]] || fail 'the wrong answers'
  [[ $(status -X POST -H 'content-type: application/json' -d '{"api_key":"phc_x","batch":[{"event":"a","distinct_id":"b"}]}' "$URL/batch/") == 503 ]] ||
    fail 'it accepts events'
}
new_disk() {
  docker stop "$(service app)" > /dev/null
  disk_is good
  sudo umount "$FULL_DISKS/app"
  sudo e2fsck -fy "/dev/mapper/$BREAKS" > /dev/null 2>&1 || (($? < 4))
  sudo mount "/dev/mapper/$BREAKS" "$FULL_DISKS/app"
  docker start "$(service app)" > /dev/null
}
part_broken() {
  printf 'FROM %s\nLABEL newer=1\n' "$image" | docker build -q --label job=rewrite --label lane=pack -t analytics:pack-newer - > /dev/null
  start_load broken
  disk_is broken
  stays_up_broken
  echo "up with 503 after $(restarts) restarts"
  if analytics update analytics:pack-newer > "$WORK/out" 2>&1; then cat "$WORK/out"; fail 'an update on a broken disk counts as done'; fi
  [[ $(docker inspect -f '{{.Config.Image}}' "$(service app)") == "$image" ]] || fail 'it changed the version without a backup'
  analytics status | grep 'no events are accepted' || fail 'status does not name the disk'
  new_disk
  recovered 'the disk of the app was broken'

  start_load update
  # It breaks after the backup, when the new version starts.
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in *" up -d"*) if [[ ! -e $FULL_NOTE ]]; then touch "$FULL_NOTE"; breaks; fi;; esac'
  export -f disk_is
  # shellcheck disable=SC2317  # called by the wrapped docker
  breaks() { disk_is broken; }
  export -f breaks
  export LOOP BREAKS
  began=$SECONDS
  if with_wrapped update analytics:pack-newer > "$WORK/out" 2>&1; then cat "$WORK/out"; fail 'it says updated on a broken disk'; fi
  if grep -q '==> updated' "$WORK/out"; then fail 'it says updated on a broken disk'; fi
  grep 'THE APP ACCEPTS NO EVENTS' "$WORK/out" || { cat "$WORK/out"; fail 'does not name the disk'; }
  ((SECONDS < began + 200)) || fail "it took $((SECONDS - began)) s"
  stays_up_broken
  new_disk
  recovered 'the disk broke in an update'
  [[ $(docker inspect -f '{{.Config.Image}}' "$(service app)") == analytics:pack-newer ]] || fail 'not the new version'
  docker rmi analytics:pack-newer > /dev/null || true
}

"part_$part"
echo "full-disk $part: passed in $SECONDS s"
