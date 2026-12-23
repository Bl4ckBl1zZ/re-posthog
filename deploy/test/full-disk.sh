#!/usr/bin/env bash
# The disk of everything gets full during a backup and during each part of a restore.
# Fills the disk of this machine, so only on a VM. Usage: full-disk.sh <image>
source "$(dirname "$0")/lib.sh"
[[ -n ${BOAT_VM:-}${THROW_AWAY:-} ]] || { echo "only on a VM that is thrown away: THROW_AWAY=1" >&2; exit 2; }
begin full-disk 22498
# What the test itself notes is not on that disk.
MEMORY=$(mktemp -d /dev/shm/full.XXXXXX)
export MEMORY FILLER=/var/filler
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
sudo rm -f "$FILLER"
trap 'code=$?; set +e; sudo rm -rf "$FILLER" "$MEMORY"; (exit $code); end' EXIT
empty() { sudo rm -f "$FILLER" "$MEMORY/full"; }
# Fills the disk when docker is called with these words, then goes on. As root, since
# the last blocks are reserved for it.
fill_at() { # pattern
  # shellcheck disable=SC2016
  wrap_docker 'case "$*" in '"$1"') if [[ ! -e $FILLER ]]; then
      sudo fallocate -l "$(($(stat -f -c "%f * %S" /) - 4194304))" "$FILLER"
      sudo dd if=/dev/zero of="$FILLER" oflag=append conv=notrunc bs=16K status=none 2> /dev/null
      echo "full: $(df -B1 --output=avail / | tail -1) bytes free" > "$MEMORY/full"
    fi;; esac'
}
recovered() { # what
  local _
  empty
  for _ in {1..180}; do if [[ $(curl -s -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]]; then break; fi; sleep 1; done
  [[ $(curl -s -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]] || { docker logs --tail 30 "$(service app)"; docker logs --tail 5 "$(service postgres)"; fail "$1: the app does not come back"; }
  sleep 3
  kill "$loader"; wait "$loader" 2> /dev/null || true
  cat "$MEMORY"/sent-* > "$MEMORY/all"
  for _ in {1..120}; do if (stored "$MEMORY/all") 2> /dev/null; then break; fi; sleep 1; done
  stored "$MEMORY/all"
  [[ $(ch -q 'SELECT count() = uniqExact(uuid) FROM events FINAL') == 1 ]] || fail "$1: events are stored twice"
  for _ in {1..60}; do if client check 2> /dev/null; then break; fi; sleep 1; done
  client check
  check "$1: nothing lost, $(wc -l < "$MEMORY/all") events"
}
start_load() { client load "$MEMORY/sent-$1" 900 & loader=$!; sleep 2; }

quietly analytics install --image "$1" --bind "127.0.0.1:$PORT" --url "$URL"
client signup
client load "$MEMORY/sent-0" 5
quietly analytics backup
good=$(last_backup)

number=0
for step in '*copy-log*' '*pg_dump*' '*"BACKUP DATABASE"*' '*" recordings "*' '*" complete "*'; do
  number=$((number + 1))
  start_load "backup-$number"
  fill_at "$step"
  if with_wrapped backup > "$MEMORY/out" 2>&1; then echo "note: the backup got through a full disk at $step"; else
    tail -2 "$MEMORY/out" | cut -c1-200
    [[ -e $MEMORY/full ]] || { cat "$MEMORY/out"; fail 'it failed before the disk was full'; }
    cat "$MEMORY/full"
    empty
    [[ -z $(inside 'ls -d /b/.partial-* /b/.recordings 2>/dev/null; ls /b/.clickhouse') ]] || fail "leaves files after $step"
    [[ -z $(in_data 'ls -d /data/.backup-* 2>/dev/null || true') ]] || fail "leaves a copy of the log after $step"
  fi
  recovered "full at $step of a backup"
  quietly analytics verify "$good"
done
sleep 1
quietly analytics backup
quietly analytics verify "$(last_backup)"
check 'the next backup works'

number=0
for step in '*pg_restore*' '*"RESTORE DATABASE"*' '*prepare-files*' '*" log reset "*' '*"RENAME TO analytics_before"*' '*"RENAME DATABASE"*' '*switch-files*'; do
  number=$((number + 1))
  start_load "restore-$number"
  fill_at "$step"
  if with_wrapped restore "$good" --keep-log --yes > "$MEMORY/out" 2>&1; then echo "note: the restore got through a full disk at $step"; else
    tail -4 "$MEMORY/out" | cut -c1-200
    [[ -e $MEMORY/full ]] || { cat "$MEMORY/out"; fail 'it failed before the disk was full'; }
    empty
    if [[ -e $DIR/.restore ]]; then quietly analytics restore --continue; fi
  fi
  recovered "full at $step of a restore"
  if [[ -n $(in_data 'ls -d /data/*.before-* 2>/dev/null || true') ]]; then quietly analytics restore --finish; fi
done
echo "full disk: all passed in $SECONDS s"
