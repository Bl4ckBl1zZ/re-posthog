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

STATE=$KEEP/.restore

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
      if [[ -f $HERE/.env && ( -z $DOKPLOY || -z $(container postgres 2> /dev/null) || -z $(container clickhouse 2> /dev/null) || -z $(container app 2> /dev/null) ) ]]; then
        # Again, because it ends at once if one of them misses its health check for a moment.
        compose up -d --wait postgres clickhouse || { sleep 20; compose up -d --wait --wait-timeout 300 postgres clickhouse; }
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
  PREPARING=''
  mv "$STATE.new" "$STATE"
  # Its name too, or a power loss later would leave a restore that nobody finishes.
  sync "$(dirname "$STATE")"
  switch_over
}

# --- prepare -----------------------------------------------------------------

prepare() {
  # Of a restore or backup that was killed.
  drop_prepared
  # A view of the current data that names analytics_new would write into the one made below.
  right_views analytics keep
  check_space "$1"
  # shellcheck disable=SC2034  # used by on_exit
  PREPARING=1
  say "loading the databases next to the current ones"
  sql "DROP DATABASE IF EXISTS analytics_new WITH (FORCE)"
  sql "CREATE DATABASE analytics_new"
  docker exec "$HELPER" cat "/backups/$1/postgres.dump" | pg pg_restore -d analytics_new --no-owner --exit-on-error
  pg psql -d analytics_new -qX -c ANALYZE
  helper hand-over "$1" "$(docker exec "$CLICKHOUSE" id -u clickhouse)" <<'END'
rm -rf /backups/.clickhouse/*
chown "$2" /backups/.clickhouse
chmod 700 /backups/.clickhouse
# Unpacked: ClickHouse looks for each file from the start of a tar. With thousands of parts,
# which half a year of events has, that took hours for 4 GB.
mkdir /backups/.clickhouse/restore
tar -xf "/backups/$1/clickhouse.tar" -C /backups/.clickhouse/restore
chown -R "$2" /backups/.clickhouse/restore
END
  ch "DROP DATABASE IF EXISTS analytics_new SYNC"
  ch "RESTORE DATABASE analytics AS analytics_new FROM File('/backups/restore/')" > /dev/null
  say "log and recordings"
  helper prepare-files "$1" <<'END'
rm -r /backups/.clickhouse/restore
mkdir /data/.new /data/.new/blobs
cd /data/.new
zstd -dcq "/backups/$1/log.tar.zst" | tar -xf -
# The app must give the restored log a new id. `copy-of` stays.
rm -f log/id
# Recordings that the app has with the same content are linked, the others copied.
list=/backups/$1/recordings.tsv
(cd /data/blobs 2>/dev/null && find . -ignore_readdir_race -type f -printf '%P\t%s\n' || true) > /tmp/here
awk -F '\t' 'NR == FNR { here[$1 FS $2]; next } ($2 FS $3) in here { print $1 "  " $2 }' /tmp/here "$list" > /tmp/sums
: > /tmp/same
if [[ -s /tmp/sums ]]; then (cd /data/blobs && sha256sum -c /tmp/sums 2>/dev/null | sed -n 's/: OK$//p') > /tmp/same || true; fi
perl -MFile::Copy=cp -F'\t' -lane '
  BEGIN { open my $same, "<", "/tmp/same"; while (<$same>) { chomp; $same{$_} = 1 } }
  my ($sum, $name) = @F;
  my $dir = "blobs";
  for (split m{/}, $name =~ s{/?[^/]*$}{}r) { $dir .= "/$_"; mkdir $dir }
  next if $same{$name} && link "/data/blobs/$name", "blobs/$name";
  cp("/backups/recordings/" . substr($sum, 0, 2) . "/$sum", "blobs/$name") or die "$name: $!\n"' "$list"
find blobs -type d -exec chmod 700 {} +
chown -R "$(stat -c %u:%g /data)" /data/.new
mv /data/.new/log /data/.new-log
mv /data/.new/ingest /data/.new-ingest
mv /data/.new/blobs /data/.new-blobs
rmdir /data/.new
sync -f /data
END
}

drop_prepared() {
  helper clean <<< 'rm -rf /data/.new /data/.new-* /data/.backup-* /backups/.clickhouse/*' || true
  sql "DROP DATABASE IF EXISTS analytics_new WITH (FORCE)" > /dev/null || true
  ch "DROP DATABASE IF EXISTS analytics_new SYNC" || true
}

# Room for the new data next to the old, for each disk that holds some of it.
check_space() {
  local files
  files=$(helper needed "$1" <<'END'
while IFS=$'\t' read -r _ name size _; do
  if [[ ! -e /data/blobs/$name ]]; then echo "$size"; fi
done < "/backups/$1/recordings.tsv" | awk '{ bytes += $1 + 4096 } END { printf "%d", bytes }'
END
  )
  {
    docker exec "$POSTGRES" df -PB1 /var/lib/postgresql | sed "1d; s/^/$(manifest postgres_bytes) /"
    docker exec "$CLICKHOUSE" df -PB1 /var/lib/clickhouse | sed "1d; s/^/$(manifest clickhouse_bytes) /"
    docker exec "$HELPER" df -PB1 /data | sed "1d; s/^/$((${files:-0} + $(manifest log_bytes))) /"
    # The archive of ClickHouse is unpacked next to the backups.
    docker exec "$HELPER" df -PB1 /backups | sed "1d; s/^/$(docker exec "$HELPER" stat -c %s "/backups/$1/clickhouse.tar") /"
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

# A view has the name of the database of each table that it reads and writes, and keeps it when
# the database gets another one. ClickHouse goes on by the ids of the tables for a while, until it
# restarts or somebody changes the view, and then no session is made any more. So each view that
# names another of our databases is made anew with its own. The new one is there before the old
# one goes, so that no insert is without a view: the same event can be added twice. It can be
# repeated from each step.
#
# Nobody knows since when such a view missed events, also before the backup was made. So the app
# makes all sessions again when it finds `sessions_ready` empty, and queries read the events
# until then.
#
# Data that is replaced can be damaged, which is what a restore is for, and then its view cannot be
# made: `keep` leaves the old one, `drop` removes it.
right_views() { # database [keep|drop]
  local of name names made problem other="arrayExists(name -> name != '$1', extractAll(create_table_query, '\\\\b(analytics(?:_[a-z0-9_]+)?)\\\\.'))"
  names=$(ch "SELECT name FROM system.tables WHERE database = '$1' AND engine = 'MaterializedView' AND endsWith(name, '_right')")
  for name in $names; do
    of=$(ch "EXISTS TABLE $1.${name%_right}")
    if [[ $of == 1 ]]; then ch "DROP VIEW $1.$name SYNC"; else ch "RENAME TABLE $1.$name TO $1.${name%_right}"; fi
  done
  names=$(ch "SELECT name FROM system.tables WHERE database = '$1' AND engine = 'MaterializedView' AND $other")
  for name in $names; do
    made=$(ch "SELECT replaceOne(replaceRegexpAll(create_table_query, '\\\\banalytics(_[a-z0-9_]+)?\\\\.', '$1.'), 'VIEW $1.$name ', 'VIEW $1.${name}_right ')
      FROM system.tables WHERE database = '$1' AND name = '$name' FORMAT TSVRaw")
    [[ $made == "CREATE MATERIALIZED VIEW $1.${name}_right "* ]] || die "cannot make the view $1.$name anew: $made"
    ch "TRUNCATE TABLE IF EXISTS $1.sessions_ready"
    if ! problem=$(ch "$made" 2>&1); then
      if [[ -z ${2:-} ]]; then die "cannot make the view $1.$name anew: ${problem:0:2000}"; fi
      warn "the data to replace is damaged, its view $1.$name cannot be made anew: ${problem:0:300}"
      if [[ $2 == drop ]]; then ch "DROP VIEW $1.$name SYNC"; fi
      continue
    fi
    ch "DROP VIEW $1.$name SYNC"
    ch "RENAME TABLE $1.${name}_right TO $1.$name"
    # The app may run, and have filled the table before the new view was there.
    ch "TRUNCATE TABLE IF EXISTS $1.sessions_ready"
  done
  # Whatever else a later version has: a dictionary, or a default that asks another table.
  names=$(ch "SELECT arrayStringConcat(groupArray(name), ', ') FROM system.tables WHERE database = '$1' AND $other")
  if [[ -n $names ]]; then warn "these tables of $1 name another database, and can fail after a restart of ClickHouse: $names"; fi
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
      drop_prepared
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
  # The app is stopped, so no event comes in while a view is made anew. Also in the replaced
  # data, whose view names `analytics`: after a restart of ClickHouse it would add the events of
  # the restored data to its own tables, or stop their inserts.
  right_views analytics
  if clickhouse_exists "$old"; then right_views "$old" drop; fi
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
  # The plan of a batch that ingestion has gone back from. The one of the backup may
  # belong to a batch that is stored only in part.
  rm -f ingest/batch
  if [[ -e .new-ingest/batch ]]; then cp -l .new-ingest/batch ingest/batch; fi
  # Events that were set aside are nowhere else, and some of the backup were stored since, in
  # the database that is replaced. Linked, so a file is there completely or not at all.
  for folder in parked waiting; do
    if [[ -d .new-ingest/$folder ]]; then
      install -d -o "$(stat -c %u /data)" -g "$(stat -c %g /data)" ingest "ingest/$folder"
      find ".new-ingest/$folder" -type f -exec cp -ln -t "ingest/$folder" -- {} +
    fi
  done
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
  if [[ -n $with_version ]]; then
    set_setting ANALYTICS_IMAGE "$image"
    if [[ -n $DOKPLOY ]]; then warn "set ANALYTICS_IMAGE=$image and the tag of the files in Dokploy too, before the next deployment."; fi
  fi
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
  # Dokploy has a Compose of its own, and each version takes the containers of another
  # one for changed. So there only the app, or the next deployment replaces all of them.
  if [[ -n $DOKPLOY ]]; then compose up -d --no-deps app
  elif [[ -f $HERE/.env ]]; then compose up -d
  else docker start "$APP" > /dev/null; fi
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
