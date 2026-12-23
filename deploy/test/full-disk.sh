#!/usr/bin/env bash
# Each disk gets full in turn, under load, during backups and during restores. Nothing
# that was accepted may be lost. Each part of the data has a small disk of its own, a
# file that is mounted, so this needs sudo. Usage: full-disk.sh <image>
source "$(dirname "$0")/lib.sh"
begin full-disk 22498
FULL_DISKS=$(mktemp -d "${LANE_DIR:-/tmp}/full-disk.XXXXXX")
export FULL_DISKS
export FULL_NOTE=$WORK/full
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
finish() {
  local code=$? name
  set +e
  destroy > /dev/null 2>&1
  for name in app postgres clickhouse backup; do
    if mountpoint -q "$FULL_DISKS/$name"; then sudo umount "$FULL_DISKS/$name" || sudo umount -l "$FULL_DISKS/$name"; fi
  done
  # Never through a mounted disk.
  rm -f "$FULL_DISKS"/*.img
  rmdir "$FULL_DISKS"/* "$FULL_DISKS"
  (exit $code)
  end
}
trap finish EXIT
for disk in app:1500 postgres:1500 clickhouse:2500 backup:2500; do
  name=${disk%:*}
  truncate -s "${disk#*:}M" "$FULL_DISKS/$name.img"
  mkfs.ext4 -q -m 0 "$FULL_DISKS/$name.img"
  mkdir "$FULL_DISKS/$name"
  sudo mount -o loop "$FULL_DISKS/$name.img" "$FULL_DISKS/$name"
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
  sudo dd if=/dev/zero of="$FULL_DISKS/$1/filler" bs=1M status=none 2> /dev/null || true
  sudo dd if=/dev/zero of="$FULL_DISKS/$1/filler" bs=4K oflag=append conv=notrunc status=none 2> /dev/null || true
  echo "$1 has $(df -B1 --output=avail "$FULL_DISKS/$1" | tail -1) bytes left" > "$FULL_NOTE"
}
export -f fill
empty() { sudo rm -f "$FULL_DISKS"/*/filler "$FULL_NOTE"; }
# Fills a disk when docker is called with these words, then goes on.
fill_at() { # disk pattern
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in '"$2"') if [[ ! -e $FULL_NOTE ]]; then fill '"$1"'; fi;; esac'
}
ready() { [[ $(curl -s -m 10 -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]]; }
start_load() { client load "$WORK/sent-$1" 900 & loader=$!; sleep 2; }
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

for disk in app postgres clickhouse; do
  start_load "$disk"
  fill "$disk"
  sleep 15
  cat "$FULL_NOTE"
  recovered "the disk of $disk was full"
done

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

for step in 'postgres *pg_restore*' 'clickhouse *"RESTORE DATABASE"*' 'app *prepare-files*' 'app *" log reset "*' \
  'postgres *"RENAME TO analytics_before"*' 'clickhouse *"RENAME DATABASE"*' 'app *switch-files*'; do
  start_load restore
  fill_at "${step%% *}" "${step#* }"
  if with_wrapped restore "$good" --keep-log --yes > "$WORK/out" 2>&1; then
    echo "it got through: $step"
  else
    [[ -e $FULL_NOTE ]] || { cat "$WORK/out"; fail "it failed before the disk was full: $step"; }
    grep -E '^error|space' "$WORK/out" | tail -2 | cut -c1-200
    empty
    if [[ -e $DIR/.restore ]]; then
      for _ in {1..60}; do if pg 'SELECT 1' > /dev/null 2>&1; then break; fi; sleep 1; done
      quietly analytics restore --continue
    fi
  fi
  recovered "full during a restore, $step"
  if [[ -n $(sudo find "$FULL_DISKS/app/data" -maxdepth 1 -name '*.before-*') ]]; then quietly analytics restore --finish; fi
done
echo "full disk: all passed in $SECONDS s"
