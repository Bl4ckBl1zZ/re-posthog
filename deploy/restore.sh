# shellcheck shell=bash
# The scripts in single quotes run in a container.
# shellcheck disable=SC2016
# Restore. See the top of backup.sh for what a backup has.
#
#   prepare   Everything is loaded next to the current data while the app runs.
#             Stopping here changes nothing.
#   switch    The app is stopped and names are exchanged. Each step can be repeated,
#             so after a failure `restore --continue` does the rest. Until then
#             .restore exists, and other commands refuse to work. It is deleted only
#             after a check that all parts were switched.
#   finish    The replaced data stays, as analytics_before_<time> and
#             <name>.before-<time>, until `restore --finish`.

STATE=$HERE/.restore

restore_pending() { [[ -s $STATE ]]; }
pending() { sed -n "s/^$1=//p" "$STATE"; }
refuse_if_pending() {
  if restore_pending; then
    die "the restore of $(pending id) was interrupted, so the data here is mixed. Go on with: $HERE/analytics restore --continue"
  fi
}

restore() {
  local id=${1:-} keep_log='' with_version='' new_key='' yes='' image answer stamp
  case $id in
    --continue)
      restore_pending || die "no restore was interrupted. If the app is stopped: $HERE/analytics install"
      # They may be stopped, or gone after `docker compose down`.
      if [[ -f $HERE/.env ]]; then
        compose up -d --wait postgres clickhouse
        if [[ -z $(docker ps -aq --filter "label=com.docker.compose.project=$PROJECT" --filter label=com.docker.compose.service=app) ]]; then compose create app; fi
      else
        docker start "$(container postgres)" "$(container clickhouse)" > /dev/null
      fi
      helper_start lock
      switch_over
      return ;;
    --finish)
      finish_restore
      return ;;
  esac
  refuse_if_pending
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
  if [[ -n $with_version && ! -f $HERE/.env ]]; then die "--with-version needs .env. A panel changes the version itself."; fi

  helper_start lock
  say "checking the backup"
  # The installation whose backups these are. This server becomes it.
  OWNER=$(helper owner <<< 'cat /backups/owner 2>/dev/null || true')
  if [[ -z $(setting BACKUP_S3_BUCKET) ]]; then
    verify "$id"
  elif ! (verify_folder "$id"); then
    s3_download "$id"
  fi
  manifest() { docker exec "$HELPER" sed -n "s/^$1=//p" "/backups/$id/manifest"; }
  [[ $(manifest format) == 1 ]] || die "this backup was made by a newer version"
  if [[ $(manifest key) != "$(key_fingerprint)" && -z $new_key ]]; then
    die "SECRET_KEY is not the one of this backup, so credentials stored in it cannot be read. Put the old .env back, or accept that with --new-key."
  fi
  if [[ -n $keep_log ]]; then
    helper same-log "$(manifest copy_of)" <<< '[[ -s /data/log/id && $1 == "$(sha256sum < /data/log/id | cut -c 1-64)" ]]' ||
      die "the log on this server is another log than the one in this backup, so --keep-log would skip events. Try without it."
  fi
  image=$(inspect "$APP" '{{.Config.Image}}')
  if [[ -n $with_version ]]; then
    image=$(manifest image)
    pull "$image"
  elif [[ $image != "$(manifest image)" ]]; then
    warn "the backup was made with $(manifest image). The version running now will upgrade it. Use --with-version for that version."
  fi
  if [[ -z $yes ]]; then
    echo "This replaces all data on this server with the backup $id."
    if [[ -n $keep_log ]]; then echo "Events that the log still has are processed again."; fi
    read -rp "Type yes to go on: " answer
    [[ $answer == yes ]] || die "nothing was changed"
  fi

  prepare "$id"
  stamp=$(date -u +%Y%m%dt%H%M%Sz)
  printf '%s\n' "id=$id" "stamp=$stamp" "keep_log=$keep_log" "image=$image" "with_version=$with_version" "owner=$OWNER" > "$STATE.new"
  sync "$STATE.new"
  mv "$STATE.new" "$STATE"
  switch_over
}

# --- prepare -----------------------------------------------------------------

prepare() {
  # Of a restore or backup that was killed.
  helper clean <<< 'rm -rf /data/.new /data/.new-* /data/.backup-*'
  check_space "$1"
  say "loading the databases next to the current ones"
  sql "DROP DATABASE IF EXISTS analytics_new WITH (FORCE)"
  sql "CREATE DATABASE analytics_new"
  docker exec "$HELPER" cat "/backups/$1/postgres.dump" | pg pg_restore -d analytics_new --no-owner --exit-on-error
  pg psql -d analytics_new -qX -c ANALYZE
  helper hand-over "$1" "$(docker exec "$CLICKHOUSE" id -u clickhouse)" <<'END'
rm -rf /backups/.clickhouse/*
chown "$2" /backups/.clickhouse
chmod 700 /backups/.clickhouse
ln "/backups/$1/clickhouse.tar" /backups/.clickhouse/restore.tar
chmod o+r /backups/.clickhouse/restore.tar
END
  ch "DROP DATABASE IF EXISTS analytics_new SYNC"
  ch "RESTORE DATABASE analytics AS analytics_new FROM File('/backups/restore.tar')" > /dev/null
  say "log and recordings"
  helper prepare-files "$1" <<'END'
rm /backups/.clickhouse/restore.tar
chmod o-r "/backups/$1/clickhouse.tar"
mkdir /data/.new /data/.new/blobs
cd /data/.new
zstd -dcq "/backups/$1/log.tar.zst" | tar -xf -
# The app must give the restored log a new id. `copy-of` stays.
rm -f log/id
# Recordings that are already here are linked, not copied.
cut -c 67- "/backups/$1/recordings.sha256" | sort > /tmp/wanted
sizes() { (cd "$1" 2>/dev/null && find . -ignore_readdir_race -type f -printf '%P\t%s\n' | sort) || true; }
comm -12 <(sizes /data/blobs) <(sizes /backups/recordings) | cut -f1 | comm -12 - /tmp/wanted > /tmp/same
# But only if they are undamaged.
awk 'NR == FNR { same[$0]; next } substr($0, 67) in same' /tmp/same "/backups/$1/recordings.sha256" > /tmp/sums
(cd /data/blobs 2>/dev/null && sha256sum -c /tmp/sums 2>/dev/null | sed -n 's/: OK$//p') > /tmp/here || true
(cd /data/blobs 2>/dev/null && xargs -rd '\n' cp -l --parents -t /data/.new/blobs -- < /tmp/here) || true
(cd blobs && find . -type f -printf '%P\n') | sort > /tmp/here
comm -13 /tmp/here /tmp/wanted | (cd /backups/recordings && xargs -rd '\n' cp --parents -t /data/.new/blobs --)
find blobs -type d -exec chmod 700 {} +
chown -R "$(stat -c %u:%g /data)" /data/.new
mv /data/.new/log /data/.new-log
mv /data/.new/ingest /data/.new-ingest
mv /data/.new/blobs /data/.new-blobs
rmdir /data/.new
sync -f /data
END
}

# Room for the new data next to the old, for each disk that holds some of it.
check_space() {
  local files
  files=$(helper needed "$1" <<'END'
cd /backups/recordings
cut -c 67- "/backups/$1/recordings.sha256" | while read -r name; do
  if [[ ! -e /data/blobs/$name ]]; then echo "$name"; fi
done | tr '\n' '\0' | { du -scB1 --files0-from=- 2>/dev/null || true; } | tail -1 | cut -f1
END
  )
  {
    docker exec "$POSTGRES" df -PB1 /var/lib/postgresql | sed "1d; s/^/$(manifest postgres_bytes) /"
    docker exec "$CLICKHOUSE" df -PB1 /var/lib/clickhouse | sed "1d; s/^/$(manifest clickhouse_bytes) /"
    docker exec "$HELPER" df -PB1 /data | sed "1d; s/^/$((${files:-0} + $(manifest log_bytes))) /"
  } | awk '{ need[$2] += $1; free[$2] = $5 }
      END { for (disk in need) if (free[disk] < need[disk] + 1073741824) {
        printf "error: %d MB free on %s, %d MB needed\n", free[disk] / 1048576, disk, need[disk] / 1048576 + 1024 > "/dev/stderr"; bad = 1 } exit bad }' ||
    die "there is no room for the restored data next to the current data. If an earlier restore left its old data: ./analytics restore --finish"
}

# --- switch ------------------------------------------------------------------

# `if` and `[[` take a failed query for "no", so these end the script themselves.
database_exists() {
  local found
  found=$(sql "SELECT count(*) FROM pg_database WHERE datname = '$1'") || die "Postgres does not answer"
  [[ $found == 1 ]]
}
clickhouse_exists() {
  local found
  found=$(ch "EXISTS DATABASE $1") || die "ClickHouse does not answer"
  [[ $found == 1 ]]
}

switch_over() {
  local id stamp keep_log image with_version old
  id=$(pending id) stamp=$(pending stamp) keep_log=$(pending keep_log) image=$(pending image) with_version=$(pending with_version)
  old=analytics_before_$stamp
  if [[ $(pending switched) == 1 ]]; then start_restored; return; fi
  say "stopping the app"
  docker stop "$APP" > /dev/null

  if [[ -n $keep_log ]]; then
    say "moving ingestion back in the log"
    # With the version that will use it, which must be able to read this log.
    if ! docker run --rm --read-only --network none --memory 512m "${HELPER_OPTIONS[@]}" --volumes-from "$APP" \
      "$image" log reset --to-copy /data/.new-log; then
      # It changes nothing when it fails. The first exchange of names comes later.
      if ! database_exists analytics_new; then die "cannot move ingestion back in the log"; fi
      rm "$STATE"
      docker start "$APP" > /dev/null
      die "the log on this server cannot be used. The data was not changed; try without --keep-log."
    fi
  fi

  say "switching"
  if database_exists analytics_new; then
    if database_exists analytics; then
      sql "ALTER DATABASE analytics ALLOW_CONNECTIONS false"
      sql "SELECT count(pg_terminate_backend(pid)) FROM pg_stat_activity WHERE datname IN ('analytics', 'analytics_new')" > /dev/null
      sql "BEGIN; ALTER DATABASE analytics RENAME TO $old; ALTER DATABASE analytics_new RENAME TO analytics; COMMIT"
    else
      sql "ALTER DATABASE analytics_new RENAME TO analytics"
    fi
  fi
  if database_exists "$old"; then sql "ALTER DATABASE $old ALLOW_CONNECTIONS true"; fi
  if clickhouse_exists analytics_new; then
    if clickhouse_exists analytics; then ch "RENAME DATABASE analytics TO $old"; fi
    ch "RENAME DATABASE analytics_new TO analytics"
  fi
  helper switch-files "$stamp" "$keep_log" "$(pending owner)" <<'END'
cd /data
exchange() {
  if [[ ! -e .new-$1 ]]; then return; fi
  if [[ -e $1 ]]; then
    if [[ -e $1.before-$2 ]]; then echo "error: both $1 and $1.before-$2 exist" >&2; exit 1; fi
    mv "$1" "$1.before-$2"
  fi
  mv ".new-$1" "$1"
}
exchange blobs "$1"
# The app gives the restored log a new id. With --keep-log, the log stays as it is,
# and .new-log is still needed if this has to be repeated.
if [[ -z $2 ]]; then
  exchange log "$1"
  exchange ingest "$1"
else
  # The plan of a batch that ingestion has gone back from.
  rm -f ingest/batch
  # Parked events are nowhere else, and some of the backup were stored since, in the
  # database that is replaced. Linked, so a file is there completely or not at all.
  if [[ -d .new-ingest/parked ]]; then
    install -d -o "$(stat -c %u /data)" -g "$(stat -c %g /data)" ingest ingest/parked
    find .new-ingest/parked -type f -exec cp -ln -t ingest/parked -- {} +
  fi
fi
# This server goes on as the installation that made the backup, and may add to its
# backups and delete old ones.
if [[ -n $3 ]]; then
  if [[ ! -e /backups/owner || $(cat /backups/owner) == "$(cat installation 2>/dev/null)" ]]; then echo "$3" > /backups/owner; fi
  echo "$3" > .installation.new
  mv .installation.new installation
fi
sync -f /data
[[ -d blobs && ! -e .new-blobs ]]
if [[ -z $2 ]]; then [[ -d log && ! -e .new-log && ! -e .new-ingest ]]; fi
END
  if database_exists analytics_new || ! database_exists analytics; then die "Postgres was not switched"; fi
  if clickhouse_exists analytics_new || ! clickhouse_exists analytics; then die "ClickHouse was not switched"; fi
  if [[ -n $with_version ]]; then set_setting ANALYTICS_IMAGE "$image"; fi
  # From here on all parts fit together, and the app may change them: a repeated
  # restore must not move the log back again.
  echo "switched=1" >> "$STATE"
  sync "$STATE"
  start_restored
}

start_restored() {
  local id
  id=$(pending id)
  helper clean <<< 'rm -rf /data/.new-*'
  say "starting the app"
  # All services, since another version can have other settings for the databases.
  if [[ -f $HERE/.env ]]; then compose up -d; else docker start "$APP" > /dev/null; fi
  rm "$STATE"
  if ! wait_ready; then
    die "the data is restored, but the app is not ready. Nothing of the old data is deleted. Find the cause, then: $HERE/analytics install"
  fi
  say "restored $id"
  echo "The data from before is still there. When you are sure that you do not need it: $HERE/analytics restore --finish"
  helper_stop
}

# --- finish ------------------------------------------------------------------

finish_restore() {
  local name names
  refuse_if_pending
  helper_start lock
  [[ $(http_status /_ready) == 200 ]] || die "the app is not ready, so the old data stays"
  names=$(sql "SELECT datname FROM pg_database WHERE datname LIKE 'analytics\_before\_%'")
  for name in $names; do
    sql "DROP DATABASE $name WITH (FORCE)"
  done
  names=$(ch "SELECT name FROM system.databases WHERE name LIKE 'analytics\\\\_before\\\\_%'")
  for name in $names; do
    ch "DROP DATABASE $name SYNC"
  done
  helper finish <<< 'rm -rf /data/*.before-*'
  say "deleted the data from before the last restore"
  helper_stop
}
