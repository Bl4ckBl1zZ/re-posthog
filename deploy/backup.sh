# shellcheck shell=bash
# Backup and restore, while the app runs.
#
# The order of the parts matters:
#   1. The log, with the positions of its consumers, and Postgres, both as they
#      are at one moment, while the app is paused. A restore processes what the log
#      has after the positions. Merges of persons must not run twice, so Postgres
#      must not be newer than the log.
#   2. ClickHouse, later than both. So it has everything that the log calls done,
#      and rows that wait in Postgres for ClickHouse (person_outbox,
#      event_deletions) are sent again, never lost. Events that are processed again
#      have the same key and stay invisible.
#   3. Recordings, after the index of them in ClickHouse, so no row in the index
#      lacks its file.
#
# The id of the log is left out. A restored log uses offsets again that the lost
# server used for other events, so with the same id ClickHouse could take new
# batches for repeats and drop them.
#
# In the backup folder:
#   recordings/     files of all backups; they never change, so each is there once
#   <id>/           log.tar.zst postgres.dump clickhouse.tar recordings.sha256
#                   manifest SHA256SUMS

RCLONE=ghcr.io/rclone/rclone:1.76.1@sha256:62dae32d3bf7a5d665b6bdb184ae8a154f94a4ef3481de0172d9f25768166134
HELPER='' SNAPSHOT_GUARD='' BACKUP_ID=''
# More options for the helper containers. The tests set labels with it.
read -ra HELPER_OPTIONS <<< "${HELPER_OPTIONS:-}"

# A container with the app's data in /data and the backup folder in /backups. It
# has the Postgres image, which is on the server anyway and has the tools.
helper_start() {
  APP=$(container app) POSTGRES=$(container postgres) CLICKHOUSE=$(container clickhouse)
  BACKUPS=$(inspect "$CLICKHOUSE" '{{range .Mounts}}{{if eq .Destination "/backups"}}{{.Source}}{{end}}{{end}}')
  [[ $BACKUPS == */.clickhouse ]] || die "ClickHouse has no backup folder mounted at /backups"
  BACKUPS=${BACKUPS%/.clickhouse}
  trap cleanup EXIT
  HELPER=$(docker run -d --rm --init --network none --memory 512m "${HELPER_OPTIONS[@]}" \
    --volumes-from "$APP" -v "$BACKUPS:/backups" --entrypoint sleep \
    "$(inspect "$POSTGRES" '{{.Config.Image}}')" infinity)
}

cleanup() {
  if [[ -n $SNAPSHOT_GUARD ]]; then thaw; fi
  if [[ -n $HELPER ]]; then docker rm -f "$HELPER" > /dev/null 2>&1 || true; fi
  HELPER=''
}

# Runs the script on stdin in the helper, with arguments.
helper() { docker exec -i "$HELPER" bash -c 'umask 077; export LC_ALL=C; set -euo pipefail; source /dev/stdin' helper "$@"; }

ch() {
  # shellcheck disable=SC2016  # expanded in the container
  docker exec "$CLICKHOUSE" sh -c 'exec clickhouse-client --receive_timeout 86400 \
    --user "$CLICKHOUSE_USER" --password "$CLICKHOUSE_PASSWORD" -q "$1"' _ "$1"
}

pg() { docker exec -i "$POSTGRES" "$1" -U analytics "${@:2}"; }
sql() { pg psql -d postgres -qAtX -v ON_ERROR_STOP=1 -c "$1"; }

key_fingerprint() { container_env "$APP" SECRET_KEY | sha256sum | cut -c 1-16; }

# --- backup ------------------------------------------------------------------

backup() {
  local start=$SECONDS databases owner
  BACKUP_ID=$(date -u +%Y%m%dT%H%M%SZ)
  helper_start
  say "backup $BACKUP_ID in $BACKUPS"
  owner=$(docker exec "$CLICKHOUSE" id -u clickhouse)
  databases=$(($(ch "SELECT sum(bytes_on_disk) FROM system.parts WHERE active AND database = 'analytics'") +
    $(sql "SELECT pg_database_size('analytics')")))
  helper "$BACKUP_ID" "$owner" "$databases" <<'END'
rm -rf /data/.backup-* /backups/.partial-* /backups/.recordings /backups/.clickhouse/*
mkdir -p /backups/recordings "/backups/.partial-$1"
chown "$2" /backups/.clickhouse
chmod 700 /backups/.clickhouse
data=$(du -scB1 /data/log /data/blobs 2>/dev/null | tail -1 | cut -f1)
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
  # shellcheck disable=SC2016
  pg pg_dump -Fc --compress=zstd:3 --snapshot="$PG_SNAPSHOT" analytics |
    docker exec -i "$HELPER" sh -c 'umask 077; cat > "$1"' _ "/backups/.partial-$BACKUP_ID/postgres.dump"
  echo '\q' >&"${PG_SESSION[1]}"
  say "ClickHouse"
  ch "BACKUP DATABASE analytics TO File('/backups/$BACKUP_ID.tar')" > /dev/null
  say "recordings"
  backup_recordings
  helper "$BACKUP_ID" "$(inspect "$APP" '{{.Config.Image}}')" "$(key_fingerprint)" "$(setting BACKUP_KEEP 7)" <<'END'
cd "/backups/.partial-$1"
mv "/backups/.clickhouse/$1.tar" clickhouse.tar
chown 0:0 clickhouse.tar
printf 'format=1\nimage=%s\nkey=%s\n' "$2" "$3" > manifest
sha256sum -- * > SHA256SUMS
# On disk before the name says that it is complete.
sync -f /backups
mv "/backups/.partial-$1" "/backups/$1"
sync -f /backups

[[ $4 =~ ^[1-9][0-9]*$ ]] || { echo "error: BACKUP_KEEP must be 1 or more" >&2; exit 1; }
cd /backups
mapfile -t all < <(find . -maxdepth 1 -type d -name '2*Z' -printf '%P\n' | sort -r)
for old in "${all[@]:$4}"; do rm -rf "./$old"; echo "removed the old backup $old"; done
# Recordings that no backup needs any more.
comm -13 <(cat ./2*Z/recordings.sha256 | cut -c 67- | sort -u) \
  <(cd recordings && find . -type f -printf '%P\n' | sort) > .unused
(cd recordings && xargs -rd '\n' rm -f -- < ../.unused && find . -mindepth 1 -type d -empty -delete)
rm .unused
END
  if [[ -n $(setting BACKUP_S3_BUCKET) ]]; then s3_upload; fi
  say "backup $BACKUP_ID done in $((SECONDS - start)) s, $(docker exec "$HELPER" du -sh "/backups/$BACKUP_ID" | cut -f1) and recordings"
  cleanup
}

# Copies the log and opens a Postgres snapshot, both of one moment. The app is
# paused for that, usually for less than half a second; requests wait. Files that
# can still change (small ones, and the newest in each folder) are copied, the
# others get a second name.
backup_log() {
  local paused='' _
  say "log"
  # Holds the snapshot open until the dump is done.
  coproc PG_SESSION { pg psql -d analytics -qAtX 2>&1; }
  echo "BEGIN ISOLATION LEVEL REPEATABLE READ;" >&"${PG_SESSION[1]}"
  helper <<'END'
if [[ -d /data/log && ! -s /data/log/id ]]; then
  echo "error: /data/log has no file 'id', so it cannot be left out" >&2
  exit 1
fi
END
  if [[ $(inspect "$APP" '{{.State.Running}}') == true ]]; then
    # If this script is killed, the app still continues.
    # shellcheck disable=SC2016
    setsid bash -c 'sleep "$1"; docker kill --signal CONT "$2"' _ "$(setting PAUSE_LIMIT 30)" "$APP" > /dev/null 2>&1 9>&- &
    SNAPSHOT_GUARD=$!
    # Not `docker pause`: that marks the app as unhealthy, and Traefik then stops
    # sending requests to it.
    docker kill --signal STOP "$APP" > /dev/null
    paused=1
    for _ in {1..100}; do if stopped; then break; fi; sleep 0.05; done
    stopped || die "the app could not be paused"
  fi
  helper "$BACKUP_ID" <<'END'
to=/data/.backup-$1
mkdir "$to"
if [[ -d /data/log ]]; then
  cp -al /data/log "$to/log"
  cd /data/log
  { find . -type f -size -2048k
    find . -type d | while read -r folder; do
      find "$folder" -maxdepth 1 -type f -printf '%T@ %p\n' | sort -n | tail -1 | cut -d' ' -f2-
    done; } | sort -u | xargs -rd '\n' cp --parents --remove-destination -pt "$to/log" --
fi
END
  echo "SELECT pg_export_snapshot();" >&"${PG_SESSION[1]}"
  read -r -t 20 PG_SNAPSHOT <&"${PG_SESSION[0]}" || die "Postgres did not give a snapshot"
  [[ $PG_SNAPSHOT =~ ^[0-9A-F-]+$ ]] || die "Postgres: $PG_SNAPSHOT"
  if [[ -n $paused ]]; then
    stopped || die "copying the log took too long. Raise PAUSE_LIMIT (seconds)."
    thaw
  fi
  helper "$BACKUP_ID" <<'END'
cd "/data/.backup-$1"
if [[ -d log ]]; then rm log/id; else mkdir log; fi
tar -cf - log | zstd -q -3 -o "/backups/.partial-$1/log.tar.zst"
rm -rf "/data/.backup-$1"
END
}

# Every thread of the app stands still, also one that was writing.
stopped() {
  local pid states
  pid=$(inspect "$APP" '{{.State.Pid}}')
  states=$(sed -n 's/^State:[[:space:]]*//p' "/proc/$pid/task/"*/status) || return 1
  [[ -n $states ]] && ! grep -qv '^T' <<< "$states"
}

thaw() {
  docker kill --signal CONT "$APP" > /dev/null 2>&1 || true
  # The guard is the leader of its own process group.
  kill -- "-$SNAPSHOT_GUARD" 2>/dev/null || kill "$SNAPSHOT_GUARD" 2>/dev/null || true
  SNAPSHOT_GUARD=''
}

backup_recordings() {
  helper "$BACKUP_ID" <<'END'
out=/backups/.partial-$1/recordings.sha256
work=/backups/.recordings
mkdir "$work"
: > "$out"
[[ -d /data/blobs ]] || { rmdir "$work"; exit 0; }
list() { (cd "$1" && find . -type f ! -name '.tmp-*' -printf '%P\t%s\n' | LC_ALL=C sort); }
list /data/blobs > /tmp/now
list /backups/recordings > /tmp/stored
changed=$(join -t $'\t' /tmp/now /tmp/stored | awk -F'\t' '$2 != $3 { print $1; exit }')
if [[ -n $changed ]]; then echo "error: the recording $changed was changed after an earlier backup" >&2; exit 1; fi
comm -23 /tmp/now /tmp/stored | cut -f1 > /tmp/new
# Files that expire during the copy are skipped.
tar -C /data/blobs --ignore-failed-read --verbatim-files-from -T /tmp/new -cf - 2> /tmp/skipped | tar -C "$work" -xf -
(cd "$work" && find . -type f -printf '%P\n' | sort) > /tmp/copied
while read -r missing; do
  if [[ -e /data/blobs/$missing ]]; then cat /tmp/skipped >&2; echo "error: cannot copy the recording $missing" >&2; exit 1; fi
done < <(comm -23 /tmp/new /tmp/copied)
(cd "$work" && xargs -rd '\n' sha256sum -- < /tmp/copied) > /tmp/sums
# Older files keep the checksum of the backup that copied them.
{ cat /tmp/sums; cat /backups/2*Z/recordings.sha256 2>/dev/null || true; } |
  awk 'NR == FNR { sub(/\t[0-9]+$/, ""); wanted[$0]; next }
       { name = substr($0, 67) } name in wanted { print; delete wanted[name] }' /tmp/now - > "$out"
cp -al "$work/." /backups/recordings/
rm -rf "$work"
END
}

list_backups() {
  helper_start
  # A backup without its checksums is not complete, for example a broken download.
  helper <<'END'
cd /backups
find . -mindepth 2 -maxdepth 2 -path './2*Z/SHA256SUMS' -printf '%h\n' | sort | while read -r id; do
  printf '%s  %s  %s\n' "${id#./}" "$(du -sh "$id" | cut -f1)" "$(sed -n 's/^image=//p' "$id/manifest")"
done
END
  cleanup
}

# --- restore -----------------------------------------------------------------

verify() {
  valid_id "$1"
  if [[ -z $HELPER ]]; then helper_start; fi
  helper "$1" <<'END'
cd "/backups/$1" 2>/dev/null && [[ -s SHA256SUMS ]] || { echo "error: there is no complete backup $1" >&2; exit 1; }
sha256sum -c --quiet SHA256SUMS >&2
if [[ -s recordings.sha256 ]]; then cd ../recordings && sha256sum -c --quiet "../$1/recordings.sha256" >&2; fi
END
  say "the files of $1 are complete and unchanged"
}

valid_id() { [[ $1 =~ ^2[0-9]{7}T[0-9]{6}Z$ ]] || die "'$1' is not a backup. List them: ./analytics backups"; }

restore() {
  local id=${1:-} keep_log='' with_version='' new_key='' yes='' image answer
  valid_id "$id"
  shift
  while (($#)); do
    case $1 in
      --keep-log) keep_log=1 ;;
      --with-version) with_version=1 ;;
      --new-key) new_key=1 ;;
      --yes) yes=1 ;;
      *) die "unknown option $1" ;;
    esac
    shift
  done
  helper_start
  if ! docker exec "$HELPER" test -d "/backups/$id" && [[ -n $(setting BACKUP_S3_BUCKET) ]]; then s3_download "$id"; fi
  say "checking the backup"
  verify "$id"
  manifest() { docker exec "$HELPER" sed -n "s/^$1=//p" "/backups/$id/manifest"; }
  [[ $(manifest format) == 1 ]] || die "this backup was made by a newer version"
  if [[ $(manifest key) != "$(key_fingerprint)" && -z $new_key ]]; then
    die "SECRET_KEY is not the one of this backup, so credentials stored in it cannot be read. Put the old .env back, or accept that with --new-key."
  fi
  image=$(manifest image)
  if [[ $image != "$(inspect "$APP" '{{.Config.Image}}')" && -z $with_version ]]; then
    warn "the backup was made with $image. The version running now will upgrade it. Use --with-version for that version."
  fi
  if [[ -z $yes ]]; then
    echo "This replaces all data on this server with the backup $id."
    if [[ -n $keep_log ]]; then echo "Events that the log still has are processed again."; fi
    read -rp "Type yes to go on: " answer
    [[ $answer == yes ]] || die "nothing was changed"
  fi

  say "loading the databases next to the current ones"
  sql "DROP DATABASE IF EXISTS analytics_new WITH (FORCE)"
  sql "CREATE DATABASE analytics_new"
  # shellcheck disable=SC2016
  docker exec "$HELPER" cat "/backups/$id/postgres.dump" | pg pg_restore -d analytics_new --no-owner --exit-on-error
  pg psql -d analytics_new -qX -c ANALYZE
  helper "$id" "$(docker exec "$CLICKHOUSE" id -u clickhouse)" <<'END'
rm -rf /backups/.clickhouse/*
chown "$2" /backups/.clickhouse
chmod 700 /backups/.clickhouse
ln "/backups/$1/clickhouse.tar" /backups/.clickhouse/restore.tar
chmod o+r /backups/.clickhouse/restore.tar
END
  ch "DROP DATABASE IF EXISTS analytics_new SYNC"
  ch "RESTORE DATABASE analytics AS analytics_new FROM File('/backups/restore.tar')" > /dev/null
  helper "$id" <<'END'
rm /backups/.clickhouse/restore.tar
chmod o-r "/backups/$1/clickhouse.tar"
END

  say "stopping the app"
  docker stop "$APP" > /dev/null
  if [[ -n $with_version ]]; then
    pull "$image"
    set_setting ANALYTICS_IMAGE "$image"
    docker rm -f "$HELPER" > /dev/null
    compose up --no-start --no-deps app
    helper_start
  fi
  restore_log "$id" "$keep_log"
  restore_recordings "$id"
  say "switching the databases"
  if [[ -n $(sql "SELECT 1 FROM pg_database WHERE datname = 'analytics'") ]]; then
    sql "DROP DATABASE IF EXISTS analytics_old WITH (FORCE)"
    sql "ALTER DATABASE analytics RENAME TO analytics_old"
  fi
  sql "ALTER DATABASE analytics_new RENAME TO analytics"
  if [[ $(ch "EXISTS DATABASE analytics") == 1 ]]; then
    ch "DROP DATABASE IF EXISTS analytics_old SYNC"
    ch "RENAME DATABASE analytics TO analytics_old"
  fi
  ch "RENAME DATABASE analytics_new TO analytics"

  say "starting the app"
  docker start "$APP" > /dev/null
  wait_ready || die "the data is restored, but the app does not start. The old databases are still there as analytics_old."
  sql "DROP DATABASE IF EXISTS analytics_old WITH (FORCE)"
  ch "DROP DATABASE IF EXISTS analytics_old SYNC"
  say "restored $id"
  docker exec "$HELPER" find /data -maxdepth 1 -name '*.before-*' -printf 'The replaced files are kept in the data volume: %f\n'
  cleanup
}

# Without --keep-log, the log of the backup replaces the one on this server, which
# is kept under another name. With it, the log stays, and ingestion goes back to
# the position in the backup.
restore_log() {
  helper "$1" "$2" <<'END'
owner=$(stat -c %u:%g /data)
rm -rf /data/.restore
mkdir /data/.restore
zstd -dcq "/backups/$1/log.tar.zst" | tar -C /data/.restore -xf -
chown -R "$owner" /data/.restore
END
  if [[ -n $2 ]]; then
    say "moving ingestion back in the log"
    docker run --rm --read-only --network none "${HELPER_OPTIONS[@]}" --volumes-from "$APP" \
      "$(inspect "$APP" '{{.Config.Image}}')" log reset --to-copy /data/.restore/log || {
      docker start "$APP" > /dev/null
      die "the log on this server cannot be used. The data was not changed; try without --keep-log."
    }
  fi
  helper "$2" <<'END'
if [[ -z $1 ]]; then
  if [[ -d /data/log ]]; then mv /data/log "/data/log.before-$(date -u +%Y%m%dT%H%M%SZ)"; fi
  if [[ -n $(ls -A /data/.restore/log) ]]; then mv /data/.restore/log /data/log; fi
fi
# The app makes a new id; see the top of this file.
rm -rf /data/.restore /data/log/id
sync -f /data
END
}

# Recordings that are already here are linked, not copied.
restore_recordings() {
  say "recordings"
  helper "$1" <<'END'
new=/data/.blobs
rm -rf "$new"
mkdir "$new"
cut -c 67- "/backups/$1/recordings.sha256" | sort > /tmp/wanted
sizes() { (cd "$1" 2>/dev/null && find . -type f -printf '%P\t%s\n' | sort) || true; }
comm -12 <(sizes /data/blobs) <(sizes /backups/recordings) | cut -f1 | comm -12 - /tmp/wanted > /tmp/here
if [[ -s /tmp/here ]]; then (cd /data/blobs && xargs -rd '\n' cp -l --parents -t "$new" -- < /tmp/here); fi
comm -13 /tmp/here /tmp/wanted | (cd /backups/recordings && xargs -rd '\n' cp --parents -t "$new" --)
find "$new" -type d -exec chmod 700 {} +
chown -R "$(stat -c %u:%g /data)" "$new"
if [[ -d /data/blobs ]]; then mv /data/blobs "/data/blobs.before-$(date -u +%Y%m%dT%H%M%SZ)"; fi
mv "$new" /data/blobs
sync -f /data
END
}

# --- S3 ----------------------------------------------------------------------

rclone() {
  RCLONE_CONFIG_R_TYPE=s3 RCLONE_CONFIG_R_PROVIDER=Other \
    RCLONE_CONFIG_R_ENDPOINT=$(setting BACKUP_S3_ENDPOINT) \
    RCLONE_CONFIG_R_REGION=$(setting BACKUP_S3_REGION us-east-1) \
    RCLONE_CONFIG_R_ACCESS_KEY_ID=$(setting BACKUP_S3_ACCESS_KEY) \
    RCLONE_CONFIG_R_SECRET_ACCESS_KEY=$(setting BACKUP_S3_SECRET_KEY) \
    docker run --rm -i --memory 512m "${HELPER_OPTIONS[@]}" -v "$BACKUPS:/backups" \
    -e RCLONE_CONFIG_R_TYPE -e RCLONE_CONFIG_R_PROVIDER -e RCLONE_CONFIG_R_ENDPOINT -e RCLONE_CONFIG_R_REGION \
    -e RCLONE_CONFIG_R_ACCESS_KEY_ID -e RCLONE_CONFIG_R_SECRET_ACCESS_KEY \
    "$RCLONE" --config /dev/null --s3-no-check-bucket --transfers 2 --s3-upload-concurrency 2 --retries 5 "$@"
}

s3_path() { echo "R:$(setting BACKUP_S3_BUCKET)/$(setting BACKUP_S3_PREFIX analytics)"; }

s3_upload() {
  local to old keep ids
  to=$(s3_path) keep=$(setting BACKUP_S3_KEEP "$(setting BACKUP_KEEP 7)")
  [[ $keep =~ ^[1-9][0-9]*$ ]] || die "BACKUP_S3_KEEP must be 1 or more"
  say "copying to $(setting BACKUP_S3_BUCKET)"
  rclone copy --size-only /backups/recordings "$to/recordings"
  rclone copy --exclude SHA256SUMS "/backups/$BACKUP_ID" "$to/$BACKUP_ID"
  # Last: a backup without it is not complete.
  rclone copy "/backups/$BACKUP_ID/SHA256SUMS" "$to/$BACKUP_ID"
  rclone lsf --dirs-only "$to" | tr -d / | grep -E '^2[0-9]{7}T[0-9]{6}Z$' | sort -r > "$HERE/.s3"
  mapfile -t ids < "$HERE/.s3"
  for old in "${ids[@]:$keep}"; do
    rclone purge "$to/$old"
    echo "removed the old backup $old from S3"
  done
  if ((${#ids[@]} > keep)); then
    rclone cat --include '/2*Z/recordings.sha256' "$to" | cut -c 67- | sort -u > "$HERE/.s3"
    rclone lsf -R --files-only "$to/recordings" | sort | comm -13 "$HERE/.s3" - |
      rclone delete --files-from-raw - "$to/recordings"
  fi
  rm -f "$HERE/.s3"
}

s3_download() {
  local from
  from=$(s3_path)
  say "downloading $1"
  rclone copy "$from/$1" "/backups/$1"
  docker exec "$HELPER" sh -c 'cut -c 67- "$1"' _ "/backups/$1/recordings.sha256" |
    rclone copy --size-only --files-from-raw - "$from/recordings" /backups/recordings
}
