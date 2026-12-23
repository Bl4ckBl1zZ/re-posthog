# shellcheck shell=bash
# The scripts in single quotes run in a container.
# shellcheck disable=SC2016
# Backup, while the app runs. restore.sh has the way back.
#
# The order of the parts matters:
#   1. The log, with the positions of its consumers, the files of ingestion,
#      Postgres, and a clone of the tables in ClickHouse, all as they are at one
#      moment, while the app is paused. It is what a power cut would leave. A restore
#      processes what the log has after the positions. Merges of persons must not
#      run twice, so Postgres must not be newer than the log. ClickHouse must not be
#      newer than Postgres either: events that it has pass for repeats, and would
#      not reach their persons.
#   2. ClickHouse, from the clone. So it has everything that the log calls done, and
#      rows that wait in Postgres for ClickHouse (person_outbox, event_deletions)
#      are sent again, never lost.
#   3. Recordings, after the index of them in ClickHouse, so no row in the index
#      lacks its file.
#
# In the copy of the log, `id` is renamed to `copy-of`. A restored log uses offsets
# again that the lost server used for other events, so it gets a new id: with the
# old one, ClickHouse could take new batches for repeats and drop them. A batch that
# was already prepared keeps its token, in the file with the positions. `copy-of`
# tells whether offsets in a backup and in a log mean the same events.
#
# In the backup folder:
#   owner           the id of the installation, which is in /data/installation. Another
#                   one with the same folder would delete our backups as old ones.
#   recordings/     files of all backups, as <2 digits>/<SHA-256>, so each content is there
#                   once. The app erases deleted data by writing a file again under its
#                   old name; the old content goes with the last backup that has it.
#   <id>/           log.tar.zst (with ingest/) postgres.dump clickhouse.tar
#                   manifest SHA256SUMS, and recordings.tsv with the SHA-256, name,
#                   size and time of change of each recording
#   .partial-<id>/  not complete. A folder without SHA256SUMS is not either.

RCLONE=ghcr.io/rclone/rclone:1.76.1@sha256:62dae32d3bf7a5d665b6bdb184ae8a154f94a4ef3481de0172d9f25768166134
HELPER='' PREPARING='' WATCHER='' CLONED='' OWNER='' BACKUP_ID='' START_AGAIN=''
# More options for the helper containers. The tests set labels with it.
read -ra HELPER_OPTIONS <<< "${HELPER_OPTIONS:-}"

# A container with the app's data in /data and the backup folder in /backups. It
# has the Postgres image, which is on the server anyway and has the tools.
# With `lock`, it also keeps other installations out of the backup folder.
helper_start() { # [lock]
  local label=() wait='sleep 86400'
  if [[ -n ${1:-} ]]; then
    label=(--label "re-posthog.helper=$HERE")
    # Of a command that was killed.
    docker ps -aq --filter "label=re-posthog.helper=$HERE" | xargs -r docker rm -f > /dev/null
    wait='exec 9> /backups/.lock; flock -n 9 || exit 1; touch /tmp/locked; exec sleep infinity'
  fi
  APP=$(container app) POSTGRES=$(container postgres) CLICKHOUSE=$(container clickhouse)
  BACKUPS=$(inspect "$CLICKHOUSE" '{{range .Mounts}}{{if eq .Destination "/backups"}}{{.Source}}{{end}}{{end}}')
  [[ $BACKUPS == */.clickhouse ]] || die "ClickHouse has no backup folder mounted at /backups"
  BACKUPS=${BACKUPS%/.clickhouse}
  trap on_exit EXIT
  HELPER=$(docker run -d --rm --init --network none --memory 192m "${label[@]}" "${HELPER_OPTIONS[@]}" \
    --volumes-from "$APP" -v "$BACKUPS:/backups" --entrypoint bash \
    "$(inspect "$POSTGRES" '{{.Config.Image}}')" -c "umask 077; $wait")
  if [[ -n ${1:-} ]]; then
    until docker exec "$HELPER" test -e /tmp/locked 2> /dev/null; do
      if ! docker inspect "$HELPER" > /dev/null 2>&1; then HELPER=''; die "another installation is using $BACKUPS"; fi
      sleep 0.1
    done
  fi
}

helper_stop() {
  if [[ -n $HELPER ]]; then docker rm -f "$HELPER" > /dev/null 2>&1 || true; fi
  HELPER=''
}

on_exit() {
  local code=$?
  if [[ -n $WATCHER ]]; then thaw || true; fi
  if [[ -n $START_AGAIN ]]; then docker start "$APP" > /dev/null || true; fi
  # What is not complete goes at once: the disk may be full, and .backup-* has hard
  # links to files that the app writes to.
  if ((code)) && [[ -n $HELPER ]]; then
    if [[ -n $BACKUP_ID ]]; then
      helper clean "$BACKUP_ID" <<< 'rm -rf /data/.backup-* "/backups/.partial-$1" /backups/.recordings /backups/.clickhouse/*' 2> /dev/null || true
    fi
    if [[ -n $PREPARING ]]; then drop_prepared; fi
  fi
  if [[ -n $CLONED ]]; then ch "DROP DATABASE IF EXISTS analytics_copy SYNC" || true; fi
  helper_stop
  if ((code)) && restore_pending; then
    echo "The restore is not finished, and the app is stopped. Go on with:" >&2
    echo "  $HERE/analytics restore --continue" >&2
  fi
}

# Runs the script on stdin in the helper, with arguments. The first one is a name.
helper() { docker exec -i "$HELPER" bash -c 'umask 077; export LC_ALL=C; set -euo pipefail; source /dev/stdin' "$@"; }

ch() {
  # The client reads CLICKHOUSE_USER and CLICKHOUSE_PASSWORD, which the container has.
  docker exec "$CLICKHOUSE" clickhouse-client --receive_timeout 86400 -q "$1"
}

pg() { docker exec -i "$POSTGRES" "$1" -U analytics "${@:2}"; }
sql() { pg psql -d postgres -qAtX -v ON_ERROR_STOP=1 -c "$1"; }

key_fingerprint() { container_env "$APP" SECRET_KEY | sha256sum | cut -c 1-16; }

# The id of this installation. Not from .env, so that a new and empty server with the
# old .env does not count as the old one.
installation() {
  helper installation <<'END'
cd /data
if [[ ! -s installation ]]; then
  tr -d - < /proc/sys/kernel/random/uuid > .installation.new
  sync .installation.new
  mv .installation.new installation
  sync .
fi
cat installation
END
}

foreign() { # place setting
  die "$1 has the backups of another installation, and this one would delete them. If this server replaces it, restore one of them first. Otherwise set another $2. If the other installation is gone for good, you can delete the file 'owner' there."
}

valid_id() { [[ $1 =~ ^2[0-9]{7}T[0-9]{6}Z$ ]] || die "'$1' is not a backup. List them: ./analytics backups"; }

# --- backup ------------------------------------------------------------------

backup() {
  local start=$SECONDS postgres clickhouse keep newest old
  keep=$(setting BACKUP_KEEP 7)
  [[ $keep =~ ^[1-9][0-9]*$ ]] || die "BACKUP_KEEP must be 1 or more"
  BACKUP_ID=$(date -u +%Y%m%dT%H%M%SZ)
  helper_start lock
  if [[ -n $DOKPLOY && $BACKUPS/ == "${HERE%/code/*}"/code/* ]]; then
    die "Dokploy deletes $BACKUPS on the next deployment. Set BACKUP_DIR to another absolute path there, and deploy."
  fi
  OWNER=$(installation)
  helper own "$OWNER" <<< '[[ -s /backups/owner ]] || echo "$1" > /backups/owner; [[ $(cat /backups/owner) == "$1" ]]' ||
    foreign "$BACKUPS" BACKUP_DIR
  # Ids are times. Everything that picks the newest backup depends on their order.
  newest=$(helper newest <<< "find /backups -maxdepth 1 -type d -name '2*Z' -printf '%P\n' | sort | tail -1")
  [[ $BACKUP_ID > $newest ]] || die "the backup $newest is not older than now, $BACKUP_ID. Check the clock of this server. If the clock is right, move that backup away."
  say "backup $BACKUP_ID in $BACKUPS"
  postgres=$(sql "SELECT pg_database_size('analytics')")
  clickhouse=$(ch "SELECT sum(bytes_on_disk) FROM system.parts WHERE active AND database = 'analytics'")
  prune_recordings
  helper prepare "$BACKUP_ID" "$(docker exec "$CLICKHOUSE" id -u clickhouse)" $((postgres + clickhouse)) <<'END'
rm -rf /data/.backup-* /data/.new /data/.new-* /backups/.partial-* /backups/.recordings /backups/.clickhouse/*
mkdir -p /backups/recordings "/backups/.partial-$1"
chown "$2" /backups/.clickhouse
chmod 700 /backups/.clickhouse
# du complains about files that disappear meanwhile.
data=$({ du -scB1 /data/log /data/ingest /data/blobs 2>/dev/null || true; } | tail -1 | cut -f1)
stored=$(du -sB1 /backups/recordings | cut -f1)
free=$(df -PB1 /backups | awk 'NR == 2 { print $4 }')
recordings=$((data > stored ? data - stored : 0))
# A full disk would stop the app too, if it shares it.
if ((free < $3 + recordings + 1073741824)); then
  echo "error: $((free >> 20)) MB free, up to $((($3 + recordings + 1073741824) >> 20)) MB needed" >&2
  exit 1
fi
END
  backup_log
  say "Postgres"
  pg pg_dump -Fc --compress=zstd:3 --snapshot="$PG_SNAPSHOT" analytics |
    docker exec -i "$HELPER" sh -c 'umask 077; cat > "$1"' _ "/backups/.partial-$BACKUP_ID/postgres.dump"
  echo '\q' >&"${PG_SESSION[1]}"
  say "ClickHouse"
  backup_clickhouse
  say "recordings"
  backup_recordings
  helper complete "$BACKUP_ID" "$(inspect "$APP" '{{.Config.Image}}')" "$(key_fingerprint)" "$postgres" "$clickhouse" <<'END'
cd "/backups/.partial-$1"
mv "/backups/.clickhouse/$1.tar" clickhouse.tar
chown 0:0 clickhouse.tar
chmod 600 clickhouse.tar
printf 'format=1\nimage=%s\nkey=%s\npostgres_bytes=%s\nclickhouse_bytes=%s\n' "$2" "$3" "$4" "$5" > manifest
cat log.txt >> manifest
rm log.txt
sha256sum -- * > SHA256SUMS
# On disk before the name says that it is complete.
sync -f /backups
mv "/backups/.partial-$1" "/backups/$1"
sync -f /backups
END
  for old in $(sizes_here | expired "$keep"); do
    # Renamed first, so that half of it never counts as a backup.
    helper remove "$old" <<< 'mv "/backups/$1" "/backups/.partial-$1"; rm -rf "/backups/.partial-$1"'
    echo "removed the old backup $old"
  done
  prune_recordings
  if [[ -n $(setting BACKUP_S3_BUCKET) ]]; then s3_upload; fi
  helper check "$BACKUP_ID" <<< '[[ -s /backups/$1/SHA256SUMS ]]' || die "the backup $BACKUP_ID is gone"
  say "backup $BACKUP_ID done in $((SECONDS - start)) s, $(docker exec "$HELPER" du -sh "/backups/$BACKUP_ID" | cut -f1) and recordings"
  helper_stop
}

# Deletes recordings that no complete backup lists: those of deleted backups, and
# those that a killed backup left behind, which may be half written.
prune_recordings() {
  helper prune <<'END'
mkdir -p /backups/recordings
cd /backups
for id in 2*Z; do
  if [[ -s $id/SHA256SUMS ]]; then awk '{ print substr($1, 1, 2) "/" $1 }' "$id/recordings.tsv"; fi
done | sort -u > /tmp/listed
cd recordings
find . -type f -printf '%P\n' | sort | comm -13 /tmp/listed - | xargs -rd '\n' rm -f --
find . -mindepth 1 -type d -empty -delete
END
}

# The complete backups, as "<id> <bytes of the databases>".
sizes_here() {
  helper sizes <<'END'
cd /backups
for id in 2*Z; do
  if [[ -s $id/SHA256SUMS ]]; then echo "$id $(cat "$id/postgres.dump" "$id/clickhouse.tar" | wc -c)"; fi
done
END
}

# Reads such lines and prints the ids to delete, never the backup just made. Keeps
# those that are much larger than it: after data was lost, they are the good ones.
expired() {
  sort -r | awk -v keep="$1" -v new="$BACKUP_ID" '
    NR == 1 && $1 != new { print "error: the newest backup is " $1 ", not " new > "/dev/stderr"; exit 1 }
    NR == 1 { size = $2 }
    NR <= keep { next }
    $2 > 2 * size {
      print "warning: the new backup is much smaller than " $1 ", so that one is not deleted. If this is right, delete it yourself." > "/dev/stderr"
      next
    }
    { print $1 }'
}

# Copies the log and ingest/, opens a Postgres snapshot and clones ClickHouse, all of one moment. The app is
# paused for that, usually for less than half a second; requests wait. Files that
# can still change (small ones, and the newest segment of each stream) are copied,
# the others get a second name. In ingest/ all files are written once.
backup_log() {
  local state clone table
  say "log"
  # Holds the snapshot open until the dump is done.
  coproc PG_SESSION { pg psql -d analytics -qAtX 2>&1; }
  echo "BEGIN ISOLATION LEVEL REPEATABLE READ;" >&"${PG_SESSION[1]}"
  # The tables that change all the time. Names of our own, so nothing needs quotes.
  ch "DROP DATABASE IF EXISTS analytics_copy SYNC"
  CLONED=$(ch "SELECT name FROM system.tables WHERE database = 'analytics' AND engine LIKE '%MergeTree' ORDER BY name")
  clone='CREATE DATABASE analytics_copy;'
  for table in $CLONED; do clone+=" CREATE TABLE analytics_copy.$table CLONE AS analytics.$table;"; done
  state=$(inspect "$APP" '{{.State.Status}}')
  helper before "$state" <<'END'
# A log that is in use has an id. After a restore it has none until the first start.
if [[ $1 == running && -d /data/log && ! -s /data/log/id ]]; then
  echo "error: /data/log has no file 'id', so it cannot be renamed" >&2
  exit 1
fi
# Less to write while the app is paused.
sync -f /data
END
  if [[ $state == running || $state == restarting ]] && ! freeze app; then
    # An app that keeps crashing cannot be paused, and must not prevent an update.
    warn "the app does not keep running. It stays stopped while the log is copied."
    docker stop "$APP" > /dev/null
    START_AGAIN=1
  fi
  if [[ -z $WATCHER ]]; then freeze; fi
  helper copy-log "$BACKUP_ID" <<'END'
to=/data/.backup-$1
mkdir "$to"
cd /data
for part in log ingest; do
  if [[ ! -d $part ]]; then continue; fi
  cp -al "$part" "$to/$part"
  { find "$part" -type f -size -2048k
    find "$part" -type d | while read -r folder; do
      find "$folder" -maxdepth 1 -type f -name '*.seg' -printf '%T@ %p\n' | sort -n | tail -1 | cut -d' ' -f2-
    done; } | sort -u | xargs -rd '\n' cp --reflink=never --parents --remove-destination -pt "$to" --
done
END
  echo "SELECT pg_export_snapshot();" >&"${PG_SESSION[1]}"
  read -r -t 20 PG_SNAPSHOT <&"${PG_SESSION[0]}" || die "Postgres did not give a snapshot"
  [[ $PG_SNAPSHOT =~ ^[0-9A-F-]+$ ]] || die "Postgres: $PG_SNAPSHOT"
  # ClickHouse must not have later events than Postgres: after a restore they come again
  # from the log, pass for repeats, and their persons would never be stored. The clone
  # shares its files with the tables, so it takes no time and no space.
  if ! ch "$clone"; then
    # Its disk is full, for example. Then it takes no events either.
    warn "cannot clone ClickHouse. If events are stored during this backup, a restore can miss changes of persons from these minutes."
    ch "DROP DATABASE IF EXISTS analytics_copy SYNC" || true
    CLONED=''
  fi
  if [[ -n $WATCHER ]]; then
    stopped || die "copying the log took too long. Raise PAUSE_LIMIT (seconds)."
    thaw || die "the app or the migration does not go on"
  fi
  if [[ -n $START_AGAIN ]]; then
    docker start "$APP" > /dev/null
    START_AGAIN=''
  fi
  clone='SELECT 1;'
  for table in $CLONED; do clone+=" SYSTEM STOP MERGES analytics_copy.$table;"; done
  ch "$clone" > /dev/null
  helper pack-log "$BACKUP_ID" <<'END'
cd "/data/.backup-$1"
mkdir -p log ingest
if [[ -s log/id ]]; then mv log/id log/copy-of; fi
printf 'copy_of=%s\nlog_bytes=%s\n' "$(sha256sum < log/copy-of 2>/dev/null | cut -c 1-64 || true)" "$(du -scB1 log ingest | tail -1 | cut -f1)" > "/backups/.partial-$1/log.txt"
tar -cf - log ingest | zstd -q -3 -o "/backups/.partial-$1/log.tar.zst"
rm -rf "/data/.backup-$1"
END
}

# Stops all threads of the app, and of `./analytics migrate`, which writes to the same
# places. Not `docker pause`: that marks the app as unhealthy, and Traefik then stops
# sending requests to it. Not `docker kill --signal` either: after that, Docker takes the
# app for stopped by hand, and does not start it again when it ends. So a container sends
# the signals. It also lets them go on if this script is killed.
freeze() { # [app], without it only a migration
  local pid='' others
  if [[ -n ${1:-} ]]; then
    pid=$(inspect "$APP" '{{.State.Pid}}')
    ((pid)) || return 1
  fi
  others=$(docker ps -q --filter "label=analytics.migrate=$PROJECT" | xargs -r docker inspect -f '{{.State.Pid}}' 2> /dev/null | grep -vx 0 | tr '\n' ' ') || true
  if [[ -z $pid$others ]]; then return 0; fi
  WATCHER=$(docker run -d --rm --network none --memory 64m "${HELPER_OPTIONS[@]}" --pid host --cap-drop ALL --cap-add KILL \
    --entrypoint bash "$(inspect "$POSTGRES" '{{.Config.Image}}')" -c '
      trap "kill -CONT $1 $2 2> /dev/null; exit" EXIT TERM INT
      echo "$2" > /tmp/others
      echo "$1" > /tmp/pid
      sleep "$3" & wait' _ "$pid" "$others" "$(setting PAUSE_LIMIT 30)") || return 1
  # shellcheck disable=SC2016
  if [[ -z $pid || $(inspect "$APP" '{{.State.Pid}}') == "$pid" ]] &&
    docker exec "$WATCHER" bash -c 'until [[ -e /tmp/pid && -n $(< /tmp/others)$(< /tmp/pid) ]]; do sleep 0.02; done
      kill -STOP $(< /tmp/others) || true
      if [[ -n $(< /tmp/pid) ]]; then kill -STOP "$(< /tmp/pid)"; fi' 2> /dev/null && stopped wait; then return 0; fi
  thaw || true
  if [[ -z $pid || $(inspect "$APP" '{{.State.Pid}} {{.State.Status}}') == "$pid running" ]]; then die "the app or the migration could not be paused, and goes on. On a very slow server, set PAUSE_LIMIT=300 (seconds) in .env"; fi
  return 1
}

# Every thread stands still, also one that was writing. A migration may have ended.
stopped() { # [wait], without it one look
  local limit
  limit=$(setting PAUSE_LIMIT 30)
  # The look itself takes seconds on a very slow server. That is no reason to give up: if the
  # app went on meanwhile, the look sees that.
  if [[ -n ${1:-} ]]; then limit=$((limit > 36 ? limit / 6 : 6)); fi
  # shellcheck disable=SC2016
  docker exec "$WATCHER" timeout "$limit" bash -c '
    still() { states=$(sed -n "s/^State:[[:space:]]*//p" "/proc/$1"/task/*/status) && [[ -n $states ]] && ! grep -qv "^T" <<< "$states"; }
    all() {
      for pid in $(< /tmp/others); do still "$pid" || [[ ! -e /proc/$pid ]] || return 1; done
      [[ -z $(< /tmp/pid) ]] || still "$(< /tmp/pid)"
    }
    until all; do if [[ -n $1 ]]; then sleep 0.02; else exit 1; fi; done' _ "${1:-}" 2> /dev/null
}

# Lets them go on. The container does it too when it ends.
thaw() {
  local watcher=$WATCHER
  WATCHER=''
  # shellcheck disable=SC2016
  docker exec "$watcher" bash -c 'kill -CONT $(< /tmp/others) || true
    if [[ -n $(< /tmp/pid) ]]; then kill -CONT "$(< /tmp/pid)"; fi' > /dev/null 2>&1 || {
    docker stop "$watcher" > /dev/null 2>&1 || true
    return 1
  }
  docker rm -f "$watcher" > /dev/null 2>&1 || true
}

# From the clone, under the names of the tables. The rest of the database never changes
# while the app runs: a list and exchange rates.
backup_clickhouse() {
  local table from='' except=''
  for table in $CLONED; do
    from+="TABLE analytics_copy.$table AS analytics.$table, "
    except+="${except:+, }analytics.$table"
  done
  if [[ -n $except ]]; then except=" EXCEPT TABLES $except"; fi
  ch "BACKUP ${from}DATABASE analytics$except TO File('/backups/$BACKUP_ID.tar')" > /dev/null
  ch "DROP DATABASE IF EXISTS analytics_copy SYNC"
  CLONED=''
}

backup_recordings() {
  helper recordings "$BACKUP_ID" <<'END'
out=/backups/.partial-$1/recordings.tsv
work=/backups/.recordings
: > "$out"
if [[ ! -d /data/blobs ]]; then exit 0; fi
# While the app starts it can rename directories, and files would be missing here. It
# does not if somebody else has this lock.
exec 9< /data/blobs
flock -s 9
mkdir "$work"
cd /backups/recordings
find . -type f -printf '%f\n' | sort > /tmp/stored
# Stored files that no longer have the content they are named after. Reading all of
# them each time takes too long, so each of the 256 folders is read again after 23
# days: within a month, also with one backup a week. /backups/.checked has the times.
mkdir -p /backups/.checked
due=()
for number in {0..255}; do
  printf -v folder '%02x' "$number"
  if [[ ! -d $folder ]]; then continue; fi
  if [[ ! -e /backups/.checked/$folder ]]; then
    # What is new was read just now. The first times are spread over the days.
    touch -d "$((number % 23)) days ago" "/backups/.checked/$folder"
  elif [[ -n $(find "/backups/.checked/$folder" -mmin +$((23 * 24 * 60 - 120))) ]]; then
    due+=("$folder")
  fi
done
: > /tmp/damaged
if ((${#due[@]})); then
  find "${due[@]}" -type f -print0 | nice xargs -r0 sha256sum -- |
    awk 'substr($0, 70) != $1 { print substr($0, 70) }' | sort > /tmp/damaged
  comm -23 /tmp/stored /tmp/damaged > /tmp/good
  mv /tmp/good /tmp/stored
  echo "read the recordings in ${#due[@]} of 256 folders again"
fi
newest=$(cd /backups && for id in 2*Z; do if [[ -s $id/SHA256SUMS ]]; then echo "$id"; fi; done | tail -1)
if [[ -n $newest ]]; then cp "/backups/$newest/recordings.tsv" /tmp/known; else : > /tmp/known; fi
(cd /data/blobs && find . -ignore_readdir_race -type f ! -name '.tmp-*' -printf '%P\t%s\t%T@\n') | sort > /tmp/now
# Only files that changed since the last backup are read again.
: > /tmp/new
awk -F '\t' -v OFS='\t' '
  FILENAME == "/tmp/stored" { stored[$1]; next }
  FILENAME == "/tmp/known" { if ($1 in stored) known[$2 FS $3 FS $4] = $1; next }
  $0 in known { print known[$0], $0; next }
  { print $1 > "/tmp/new" }' /tmp/stored /tmp/known /tmp/now > "$out"
# Files that expire during the copy are skipped. The check at the end finds others.
tar -C /data/blobs --ignore-failed-read --verbatim-files-from -T /tmp/new -cf - 2> /tmp/skipped | tar -C "$work" -xf -
(cd "$work" && find . -type f -printf '%P\0' | xargs -r0 sha256sum --) |
  awk -F '\t' -v OFS='\t' '
    NR == FNR { rest[$1] = $0; next }
    { print substr($0, 1, 64), rest[substr($0, 67)] }' /tmp/now - > /tmp/sums
cat /tmp/sums >> "$out"
cut -f2 "$out" | sort > /tmp/listed
cut -f1 /tmp/now | sort | comm -23 - /tmp/listed | while read -r missing; do
  if [[ -e /data/blobs/$missing ]]; then cat /tmp/skipped >&2; echo "error: the recording $missing is not in the backup" >&2; exit 1; fi
done
# Also over damaged ones, which repairs older backups too.
cd "$work"
perl -F'\t' -lane '
  my $dir = "/backups/recordings/" . substr($F[0], 0, 2);
  mkdir $dir; rename $F[1], "$dir/$F[0]" or die "$F[1]: $!\n"' /tmp/sums
rm -rf "$work"
cut -f1 /tmp/sums | sort -u > /tmp/repaired
sort /tmp/damaged | comm -23 - /tmp/repaired | while read -r name; do
  echo "warning: the stored recording $name is damaged, and the app does not have it any more" >&2
done
sort /tmp/damaged | comm -12 - /tmp/repaired | while read -r name; do
  echo "the stored recording $name was damaged and is repaired" >&2
done
for folder in "${due[@]}"; do touch "/backups/.checked/$folder"; done
END
}

list_backups() {
  helper_start
  { list_here; if [[ -n $(setting BACKUP_S3_BUCKET) ]]; then list_s3; fi; } | sort -k1,1 -u -s
  helper_stop
}

list_s3() {
  local files
  files=$(s3_list --include '/2*Z/SHA256SUMS' "$(s3_path)") || { warn "cannot list the backups on S3"; return 0; }
  sed -n 's|^[0-9]* \(.*\)/SHA256SUMS$|\1  only on S3|p' <<< "$files"
}

list_here() {
  helper list <<'END'
cd /backups
for id in 2*Z; do
  if [[ -s $id/SHA256SUMS ]]; then echo "$id  $(du -sh "$id" | cut -f1)  $(sed -n 's/^image=//p' "$id/manifest")"; fi
done
END
}

verify() {
  valid_id "$1"
  if [[ -z $HELPER ]]; then helper_start; fi
  verify_folder "$1"
  say "the files of $1 are complete and unchanged"
}

verify_folder() {
  helper verify "$1" <<'END'
cd "/backups/$1" 2>/dev/null && [[ -s SHA256SUMS ]] || { echo "there is no complete backup $1 here" >&2; exit 1; }
sha256sum -c --quiet SHA256SUMS >&2
awk '{ print $1 "  " substr($1, 1, 2) "/" $1 }' recordings.tsv | sort -u > /tmp/sums
if [[ -s /tmp/sums ]]; then cd ../recordings && sha256sum -c --quiet /tmp/sums >&2; fi
END
}

# --- S3 ----------------------------------------------------------------------

rclone() {
  RCLONE_CONFIG_R_TYPE=s3 RCLONE_CONFIG_R_PROVIDER=Other \
    RCLONE_CONFIG_R_ENDPOINT=$(setting BACKUP_S3_ENDPOINT) \
    RCLONE_CONFIG_R_REGION=$(setting BACKUP_S3_REGION us-east-1) \
    RCLONE_CONFIG_R_ACCESS_KEY_ID=$(setting BACKUP_S3_ACCESS_KEY) \
    RCLONE_CONFIG_R_SECRET_ACCESS_KEY=$(setting BACKUP_S3_SECRET_KEY) \
    docker run --rm -i --memory 256m -e GOMEMLIMIT=200MiB "${HELPER_OPTIONS[@]}" -v "$BACKUPS:/backups" \
    -e RCLONE_CONFIG_R_TYPE -e RCLONE_CONFIG_R_PROVIDER -e RCLONE_CONFIG_R_ENDPOINT -e RCLONE_CONFIG_R_REGION \
    -e RCLONE_CONFIG_R_ACCESS_KEY_ID -e RCLONE_CONFIG_R_SECRET_ACCESS_KEY \
    --entrypoint sh "$RCLONE" -c 'umask 077; exec rclone "$@"' _ --config /dev/null --s3-no-check-bucket \
    --transfers 2 --s3-upload-concurrency 2 --contimeout 10s --retries 3 --low-level-retries 3 "$@"
}

s3_path() { echo "R:$(setting BACKUP_S3_BUCKET)/$(setting BACKUP_S3_PREFIX analytics)"; }

# Files under a path as "<bytes> <path>". Nothing if there is no such path.
s3_list() {
  local code=0 errors
  errors=$(mktemp)
  rclone lsf -R --files-only --format sp --separator ' ' "$@" 2> "$errors" || code=$?
  if ((code != 0 && code != 3)); then cat "$errors" >&2; fi
  rm -f "$errors"
  ((code == 0 || code == 3)) || die "cannot list $(setting BACKUP_S3_BUCKET)"
}

s3_upload() {
  local to keep owner files newest old complete
  to=$(s3_path) keep=$(setting BACKUP_S3_KEEP "$(setting BACKUP_KEEP 7)")
  [[ $keep =~ ^[1-9][0-9]*$ ]] || die "BACKUP_S3_KEEP must be 1 or more"
  say "copying to $(setting BACKUP_S3_BUCKET)"
  # Another installation would delete our backups, and we theirs.
  # In variables of their own, because a failed command inside [[ ]] looks like "none".
  owner=$(s3_list --include /owner "$to")
  if [[ -z $owner ]]; then rclone rcat "$to/owner" <<< "$OWNER"; fi
  owner=$(rclone cat "$to/owner")
  [[ $owner == "$OWNER" ]] || foreign "$to" BACKUP_S3_PREFIX
  files=$(s3_list --include '/2*Z/**' "$to")
  newest=$(cut -d' ' -f2 <<< "$files" | cut -d/ -f1 | sort | tail -1)
  [[ $BACKUP_ID > $newest ]] || die "the backup $newest on S3 is not older than now, $BACKUP_ID. Check the clock of this server."
  rclone copy --size-only /backups/recordings "$to/recordings"
  rclone copy --exclude SHA256SUMS "/backups/$BACKUP_ID" "$to/$BACKUP_ID"
  # Last: a backup without it is not complete.
  rclone copy "/backups/$BACKUP_ID/SHA256SUMS" "$to/$BACKUP_ID"

  files=$(s3_list --include '/2*Z/{postgres.dump,clickhouse.tar,SHA256SUMS}' "$to")
  complete=$(sed -n 's|^[0-9]* \(.*\)/SHA256SUMS$|\1|p' <<< "$files")
  old=$(awk 'NR == FNR { complete[$1]; next }
             { split($2, path, "/") } path[1] in complete && path[2] != "SHA256SUMS" { bytes[path[1]] += $1 }
             END { for (id in bytes) print id, bytes[id] }' <(echo "$complete") <(echo "$files") | expired "$keep")
  # Older ones that are not complete, from uploads that were interrupted.
  old+=" $(cut -d' ' -f2 <<< "$files" | cut -d/ -f1 | sort -u | comm -23 - <(sort <<< "$complete") | tr '\n' ' ')"
  # shellcheck disable=SC2086
  set -- $old
  if (($# == 0)); then return; fi
  for old in "$@"; do
    [[ $old != "$BACKUP_ID" ]] || die "the upload of $BACKUP_ID is not complete"
    # First the file that makes it complete, so that half of it never counts.
    rclone delete --include /SHA256SUMS "$to/$old"
    rclone purge "$to/$old"
    echo "removed the old backup $old from S3"
  done
  rclone cat --include '/2*Z/recordings.tsv' "$to" | awk '{ print substr($1, 1, 2) "/" $1 }' | sort -u > "$HERE/.s3"
  rclone lsf -R --files-only "$to/recordings" | sort | comm -13 "$HERE/.s3" - |
    rclone delete --files-from-raw - "$to/recordings"
  rm -f "$HERE/.s3"
}

# Under its real name only when all of it is here.
s3_download() {
  local from
  from=$(s3_path)
  OWNER=$(rclone cat "$from/owner")
  say "downloading $1"
  helper clean <<< 'rm -rf /backups/.partial-*'
  rclone copy "$from/$1" "/backups/.partial-$1"
  helper downloaded "$1" <<< '[[ -s /backups/.partial-$1/SHA256SUMS ]]' ||
    die "there is no complete backup $1 on S3"
  # Those that are missing here or damaged. A damaged one can have the right size.
  helper wanted "$1" <<'END' | rclone copy --ignore-times --files-from-raw - "$from/recordings" /backups/recordings
mkdir -p /backups/recordings
cd /backups/recordings
awk '{ print $1 "  " substr($1, 1, 2) "/" $1 }' "/backups/.partial-$1/recordings.tsv" | sort -u > /tmp/sums
if [[ -s /tmp/sums ]]; then { sha256sum -c --quiet /tmp/sums 2> /dev/null || true; } | sed -n 's/: FAILED.*$//p'; fi
END
  verify_folder ".partial-$1"
  helper rename "$1" <<< 'sync -f /backups; rm -rf "/backups/$1"; mv "/backups/.partial-$1" "/backups/$1"'
}
