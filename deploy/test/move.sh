#!/usr/bin/env bash
# Follows docs/move-runbook.md: runs its commands as they are on the page, in one shell,
# against the fixtures of a PostHog and a small server that answers for it. Only what a
# person does in Dokploy is done here in another way, and the names are replaced.
# Before that it follows docs/move-early-check.md, and compares all data there before and after.
# Usage: [ONLY_EARLY=1|SKIP_EARLY=1] move.sh <program> <the test program whole_move>, both built on this machine or by
# tools/round. In place of the program it takes a release image too: analytics-amd64.tar.gz. Only on a VM that is
# thrown away: it writes to /etc/dokploy.
# SMALL=1 follows the two optional parts of step 3 too: small mode, and events left out by name. It brings an AI event
# that is too large for that, and leaves out the early check and the way back, which the usual run has.
# With a PostHog that already runs, and made-up data in it:
#   OLD_PROJECT=<its Compose project> OLD_URL=http://127.0.0.1:<port> OLD_TOKEN=phc_... OLD_KEY=phx_... \
#   BASE=<an empty folder> [PORT=8001] [HOOK=<command>] [VERIFY_DAYS='--from ... --to ...'] \
#   [SETTINGS=<file with more MIGRATE_ settings>] move.sh <program>
#   [ADMIN=<address of a user> PERSON=<another one>]
# HOOK gets the name of each step before it: prepare, settings, check, first-copy, mirror,
# switch, copy, verify, cutover, back, copy-again, verify-again, cutover-again, close.
set -uo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
is_real=${OLD_PROJECT:-}
usage() { sed -n 2,19p "$0" >&2; exit 2; }
[[ -x ${1:-} || ( ${1:-} == *.tar.gz && -f $1 ) ]] || usage
program=$(realpath "$1") test_program='' small=${SMALL:-}
[[ -z $small || -z $is_real ]] || { echo 'SMALL=1 is only for the fixtures' >&2; exit 2; }
if [[ -n $small ]]; then SKIP_EARLY=1; fi
if [[ -n $is_real ]]; then
  : "${OLD_URL:?}" "${OLD_TOKEN:?}" "${OLD_KEY:?}" "${BASE:?}"
  [[ ! -e $BASE/compose ]] || { echo "$BASE is not empty" >&2; exit 2; }
  mkdir -p "$BASE"
  BASE=$(realpath "$BASE")
else
  [[ -n ${BOAT_VM:-}${THROW_AWAY:-} ]] || { echo "only on a VM that is thrown away: THROW_AWAY=1" >&2; exit 2; }
  [[ -x ${2:-} ]] || usage
  test_program=$(realpath "$2")
  [[ $(id -u) == 0 ]] || exec sudo -E env "PATH=$PATH" THROW_AWAY=1 bash "$0" "$program" "$test_program"
  BASE=/etc/dokploy
fi
work=$(mktemp -d)
# The stand-in sorts before `bridge`, where its containers are too.
old=${OLD_PROJECT:-a-posthog} new=b-analytics database=t_runbook port=${PORT:-8001}
if [[ -n $is_real ]]; then database=posthog; fi
stack=$BASE/compose/$new
label=(--label job=rewrite --label "lane=${LANE:-g}")
fail() {
  echo "NOT OK: $1" >&2
  # Only made-up data is in them.
  docker logs "$new-app-1" 2>&1 | tail -40 | cut -c1-500 >&2
  if [[ -s $work/stand-in ]]; then echo '--- the stand-in'; tail -20 "$work/stand-in" | cut -c1-500; fi >&2
  exit 1
}
step() { if [[ -n ${HOOK:-} ]]; then $HOOK "$1" || fail "the hook for $1"; fi; }
ch() { docker exec "$old-clickhouse-1" clickhouse-client -q "$1"; }

# --- the old instance ----------------------------------------------------------

# Both this shell and the containers reach the old instance there.
address=$(docker network inspect bridge --format '{{(index .IPAM.Config 0).Gateway}}')
end() {
  jobs -p | xargs -r kill 2> /dev/null
  if [[ -s $work/memory ]]; then
    echo; echo 'The most memory, in MB:'
    awk '{ if ($2 > most[$1]) most[$1] = $2 } END { for (name in most) print "  " name, most[name] }' "$work/memory" | sort
  fi
  # Only our own stack.
  docker ps -aq --filter "label=analytics.migrate=$new" | xargs -r docker rm -f > /dev/null
  docker ps -aq --filter "label=com.docker.compose.project=$new" | xargs -r docker rm -fv > /dev/null
  docker volume ls -q --filter "label=com.docker.compose.project=$new" | xargs -r docker volume rm > /dev/null
  docker network ls -q --filter "label=com.docker.compose.project=$new" | xargs -r docker network rm > /dev/null
}
trap end EXIT
old_image=$(sed -n 's/^ *image: \(postgres:.*\)/\1/p' "$ROOT/deploy/compose.yml")
stand_in() {
  docker network create "${label[@]}" "${old}_default" > /dev/null
  s3=$(sed -n '/const S3_IMAGE/,/;/s/.*"\(.*\)".*/\1/p' "$ROOT/crates/migrate/tests/common/mod.rs")
  docker run -d "${label[@]}" --memory 512m --name "$old-objectstorage-1" --network "${old}_default" -p 127.0.0.1:18888:8888 \
    "$s3" server -s3 -s3.port=19000 -dir=/data -ip.bind=0.0.0.0 > /dev/null
  for _ in {1..60}; do if curl -fsS http://127.0.0.1:18888/ > /dev/null 2>&1; then break; fi; sleep 1; done
  filer=http://127.0.0.1:18888
  curl -fsS -X POST "$filer/buckets/posthog/" > /dev/null
  curl -fsS -X POST "$filer/buckets/posthog-files/" > /dev/null
  for store in minio seaweedfs; do
    (cd "$ROOT/fixtures/migration/recordings/stores/$store" && find . -type f -printf '%P\n') | while read -r file; do
      curl -fsS -X PUT --data-binary "@$ROOT/fixtures/migration/recordings/stores/$store/$file" "$filer/buckets/$file" > /dev/null || echo "no $file"
    done
  done
  # Other tests may have made its lock files in /tmp as another user.
  TMPDIR=$work STAND_IN_LISTEN=$address:18080 STAND_IN_STORE=$filer "$test_program" --ignored --nocapture --exact stand_in > "$work/stand-in" 2>&1 &
  for _ in {1..180}; do if grep -q READY "$work/stand-in"; then break; fi; sleep 1; done
  grep -q READY "$work/stand-in" || { tail -30 "$work/stand-in"; fail 'the stand-in did not start'; }
  docker rename "rewrite-${LANE:-g}-source-pg" "$old-db-1"
  docker rename "rewrite-${LANE:-g}-source-ch" "$old-clickhouse-1"
  for one in db clickhouse; do docker network connect --alias "$one" "${old}_default" "$old-$one-1"; done
  # As in PostHog, whose user `default` has no password.
  docker exec -i "$old-clickhouse-1" sh -c 'mkdir -p /etc/clickhouse-client/config.d && cat > /etc/clickhouse-client/config.d/me.xml' <<'END'
<config><user>posthog</user><password>fixtures-password</password></config>
END
  docker run -d "${label[@]}" --memory 32m --name "$old-web-1" --network "${old}_default" \
    -e SECRET_KEY=synthetic-secret-key-for-fixtures-only -e SITE_URL=https://old.example.test \
    -e ENCRYPTION_SALT_KEYS=fixture-salt-key-new-00000000001,fixture-salt-key-old-00000000002 \
    -e OBJECT_STORAGE_ACCESS_KEY_ID=synthetic -e OBJECT_STORAGE_SECRET_ACCESS_KEY=synthetic-secret \
    "$old_image" sleep infinity > /dev/null
  docker run -d "${label[@]}" --memory 32m --name "$old-feature-flags-1" --entrypoint sh "$old_image" \
    -c 'mkdir /share && echo "no real file" > /share/GeoLite2-City.mmdb && exec sleep infinity' > /dev/null
}
if [[ -z $is_real ]]; then stand_in
else
  python3 - "$address" "$OLD_URL" <<'END' &
import socket, sys, threading, urllib.parse
old = urllib.parse.urlsplit(sys.argv[2])
def move(a, b):
    try:
        while data := a.recv(65536): b.sendall(data)
    except OSError: pass
    for one in (a, b):
        try: one.shutdown(socket.SHUT_RDWR)
        except OSError: pass
server = socket.create_server((sys.argv[1], 18080))
while True:
    there, _ = server.accept()
    try: here = socket.create_connection((old.hostname, old.port or 80))
    except OSError: there.close(); continue
    for pair in ((there, here), (here, there)): threading.Thread(target=move, args=pair, daemon=True).start()
END
fi
# What people see in `docker stats`: without the cache of files.
while sleep 1; do
  docker stats --no-stream --format '{{.Name}} {{.MemUsage}}' | awk -v new="$new" '
    index($1, new "-") == 1 || $1 !~ /-/ { size = $2 + 0; if ($2 ~ /GiB/) size *= 1024; if ($2 ~ /KiB/) size /= 1024
      name = $1 ~ /-/ ? $1 : "migrate"; print name, size; all += size } END { print "together", all }'
done >> "$work/memory" 2> /dev/null &

# --- what Dokploy does -----------------------------------------------------------

if [[ $program == *.tar.gz ]]; then
  image=$(docker load -i "$program" | sed -n 's/^Loaded image: //p')
  docker tag "$image" analytics:move || fail 'no image'
  docker image inspect -f 'the image is {{.Id}} of commit {{index .Config.Labels "org.opencontainers.image.revision"}}' analytics:move
else
  release=$(sed -n 's/^VERSION_ID="\(.*\)"/\1/p' /etc/os-release)
  cp "$program" "$work/analytics"
  # As in the real image: no client for HTTP starts without it.
  cp /etc/ssl/certs/ca-certificates.crt "$work/"
  printf 'FROM ubuntu:%s\nRUN mkdir /data && chown 65532:65532 /data\nCOPY analytics /analytics\nCOPY ca-certificates.crt /etc/ssl/certs/\nUSER 65532:65532\nENTRYPOINT ["/analytics"]\nCMD ["serve"]\n' "$release" |
    docker build -q "${label[@]}" -t analytics:move -f - "$work" > /dev/null || fail 'no image'
fi
key=$(head -c 32 /dev/urandom | base64 -w 0) password=$(openssl rand -hex 32)
limits=()
deploy() { # more settings
  rm -rf "$stack/code"
  mkdir -p "$stack/code"
  cp -r "$ROOT/deploy" "$stack/code/deploy"
  printf '%s\n' ANALYTICS_IMAGE=analytics:move COMPOSE_PROJECT_NAME="$new" "SECRET_KEY=$key" "POSTGRES_PASSWORD=$password" \
    "CLICKHOUSE_PASSWORD=$password" "CLICKHOUSE_READ_PASSWORD=$password" "BACKUP_DIR=$BASE/backups" "HTTP_BIND=0.0.0.0:$port" "${limits[@]}" "$@" > "$stack/code/deploy/.env"
  (cd "$stack/code/deploy" && docker compose -p "$new" up -d --quiet-pull --wait > "$work/deploy" 2>&1) || { cat "$work/deploy"; fail 'deployment'; }
}

# --- the page --------------------------------------------------------------------

# The commands of a page as files, with the names of the test.
page() { # page, folder
  mkdir -p "$2"
  python3 - "$ROOT/docs/$1" "$2" <<'END'
import re, sys
page, out = open(sys.argv[1]).read(), sys.argv[2]
title, blocks = "", []
for match in re.finditer(r"^(#+ [^\n]*)$|^```bash\n(.*?)^```$", page, re.M | re.S):
    if match[1]: title = match[1].lstrip("# ")
    else: blocks.append((title, match[2]))
for number, (title, text) in enumerate(blocks):
    open(f"{out}/{number:02}.sh", "w").write(text)
    print(f"{number:02} {title}: {text.splitlines()[0][:70]}", file=open(f"{out}/list", "a"))
END
  sed -i "s/posthog-abc123/$old/; s/analytics-def456/$new/; s/phc_your_project_token/${OLD_TOKEN:-phc_FixtureProjectTokenOne}/; s#/etc/dokploy#$BASE#g
  s#https://\(new\|analytics\).example.com#http://127.0.0.1:$port#; s#https://old.example.com#http://$address:18080#
  s/-d posthog /-d $database /; s/ON posthog\./ON $database./; s/database = 'posthog'/database = '$database'/; s#5432/posthog\$#5432/$database#" "$2"/[0-9]*.sh
}
page move-runbook.md "$work"
cat "$work/list"
pages=$work
block() { grep -lF -- "$1" "$pages"/[0-9]*.sh | head -1; }
# Runs the block that has this text, in this shell.
follow() { # text, exit codes that are fine
  local file
  file=$(block "$1")
  [[ -n $file ]] || fail "the page has no block with: $1"
  follow_file "$file" "${2:-0}"
}
follow_file() {
  local file=$1 code
  echo; echo "### $(grep "^$(basename "$file" .sh) " "$pages/list")"
  # shellcheck disable=SC1090
  source "$file" > "$work/out" 2>&1; code=$?
  cut -c1-220 "$work/out" | head -"${LINES_SHOWN:-25}"
  echo "(exit $code, $(wc -l < "$work/out") lines)"
  [[ " $2 " == *" $code "* ]] || { tail -40 "$work/out"; fail "exit $code: $file"; }
}
expect() { grep -qF -- "$1" "$work/out" || { cat "$work/out"; fail "it does not say: $1"; }; }
# The fixtures hold what stops a migration on purpose.
accept() {
  local ids
  ids=$(./analytics migrate findings 2> /dev/null | sed -n 's/^#\([0-9]*\) [a-z-]* (\(blocker\|warning\)).*/\1/p')
  [[ -n $ids ]] || return 0
  ./analytics migrate findings 2> /dev/null | grep -E '^#[0-9]+ [a-z-]+ \(blocker\)' | cut -c1-200 | tee "$work/blockers"
  # With a real one only what every PostHog has: products that are not copied as a whole.
  if [[ -n $is_real ]] && grep -v ' (blocker) products ' "$work/blockers"; then fail 'nobody expects these blockers'; fi
  sed "s/accept 12/accept ${ids//$'\n'/ }/" "$(block 'migrate accept 12')" > "$work/accept.sh"
  # shellcheck disable=SC1091
  source "$work/accept.sh" > "$work/out" 2>&1 || { cat "$work/out"; fail accept; }
}
# A block that ends with findings, which are accepted.
again() { # block, title
  echo; echo "### $2"
  # shellcheck disable=SC1090
  source "$1" > "$work/out" 2>&1; local code=$?
  grep -vE '^  |^$' "$work/out" | cut -c1-200 | tail -40
  # `accept` writes to the other one.
  cp "$work/out" "$work/said"
  [[ $code =~ ^[034]$ ]] || { tail -40 "$work/out"; fail "$2: $code"; }
  accept
}

# --- small mode --------------------------------------------------------------------

large=00000000-0000-7000-8000-0000000005a1 little=00000000-0000-7000-8000-0000000005a2
ours() { docker exec "$new-clickhouse-1" clickhouse-client -d analytics -q "$1"; }
is() { # what, wanted, found
  echo "$1: $3"
  [[ $3 == "$2" ]] || fail "$1: $3 instead of $2"
}
# Two AI events, of which one has 27 MB, and events with the two names that the page leaves out.
small_data() {
  local id text name ids row="'2026-03-02 19:30:00', 1, 'alice'" person="'00000000-0000-4000-8000-000000000401', 'full', now(), now()"
  for id in "$large" "$little"; do
    text="'\"a few words\"'"
    if [[ $id == "$large" ]]; then text="concat('\"', repeat(repeat('many words ', 1000), 2500), '\"')"; fi
    ch "INSERT INTO $database.sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, created_at, person_id, person_mode, _timestamp, inserted_at)
      SELECT '$id', '\$ai_generation', '{\"\$ai_trace_id\":\"small\"}', $row, now(), $person" || fail 'no AI event'
    ch "INSERT INTO $database.sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, properties, trace_id, input, _timestamp)
      SELECT '$id', '\$ai_generation', $row, '{}', 'small', $text, now()" || fail 'no texts'
  done
  # The last one of the first name is there twice, and counts once.
  for name in 'old test event:5b1 5b2 5b3 5b3' 'load test finished:5c1 5c2'; do
    ids=${name#*:}
    ch "INSERT INTO $database.sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, created_at, person_id, person_mode, _timestamp, inserted_at)
      SETTINGS optimize_on_insert = 0 SELECT concat('00000000-0000-7000-8000-000000000', arrayJoin(splitByChar(' ', '$ids'))), '${name%:*}', '{}', $row, now(), $person" || fail 'no events to leave out'
  done
  is 'rows of the first name at the old instance' 4 "$(ch "SELECT count() FROM $database.sharded_events WHERE event = 'old test event'")"
}
# What the last command said about the events that are left out.
left_out() { # file
  local name
  for name in 'old test event]: 3' 'load test finished]: 2'; do
    grep -qF "events [environment 1, ${name%: *}: left out on the user's order: MIGRATE_LEAVE_OUT_EVENTS has their name (${name##* })" "$1" ||
      { grep -F 'left out' "$1"; fail "it does not count: $name"; }
  done
  echo 'both names are counted: 3 and 2'
}
copied() { ours "SELECT concat(toString(countIf(event = 'old test event')), ' ', toString(countIf(event = 'load test finished')), ' ',
  toString(countIf(uuid = '$little')), ' ', toString(countIf(uuid = '$large')), ' ', toString(maxIf(length(properties), uuid = '$large') > 27000000)) FROM events FINAL"; }
small_settings() {
  follow 'MIGRATE_LARGEST_AI_EVENT_MB='
  follow 'MIGRATE_LEAVE_OUT_EVENTS='
  grep -E '^MIGRATE_(M[A-Z_]+|COPY_[A-Z_]+|LARGEST_[A-Z_]+|LEAVE_[A-Z_]+)=' "$stack/migrate.env"
  if grep -q '^MIGRATE_MIN_FREE' "$stack/migrate.env"; then fail 'the reserve is not the usual one of 3 GB'; fi
  # What the page says to do in Dokploy.
  limits=(CLICKHOUSE_MEMORY=1536m)
  deploy "PUBLIC_URL=http://127.0.0.1:$port" "$geoip"
  is 'memory of ClickHouse' $((1536 << 20)) "$(docker inspect -f '{{.HostConfig.Memory}}' "$new-clickhouse-1")"
  small_data
}
small_check() {
  local id swap
  id=$(docker ps -aq --filter "label=analytics.migrate=$new" | head -1)
  swap=$((1024 << 20))
  # A kernel without this limit: Docker leaves it out.
  if [[ $(docker info -f '{{.SwapLimit}}') == false ]]; then swap=-1; fi
  is 'memory, with swap, and first to end' "$((1024 << 20)) $swap 1000" "$(docker inspect -f '{{.HostConfig.Memory}} {{.HostConfig.MemorySwap}} {{.HostConfig.OomScoreAdj}}' "$id")"
  # It counts rows, the double one too.
  expect "rows that are left out on the user's order: 6"
  expect 'Events that are left out: insights that use them'
  if grep -F 'is a name in MIGRATE_LEAVE_OUT_EVENTS that no event has' "$work/out"; then fail 'it does not find the names'; fi
}
small_copy() {
  grep -F "the AI event $large is put aside" "$work/said" || fail 'the large AI event is not named'
  left_out "$work/said"
  is 'left out, left out, the little one, the large one' '0 0 1 0 0' "$(copied)"
}
# The apps still send one of them, to the new instance now.
small_new() {
  local sent=0
  curl -fsS -H 'content-type: application/json' "http://127.0.0.1:$port/batch/" \
    -d "{\"api_key\": \"$TOKEN\", \"batch\": [{\"event\": \"old test event\", \"distinct_id\": \"move-test\"}]}" || fail 'the new event is not taken'
  echo
  for _ in {1..45}; do
    sent=$(ch "SELECT count() FROM $database.sharded_events WHERE event = 'old test event' AND JSONExtractString(properties, '\$mirrored_by') = 'move-2026'")
    if [[ $sent == 1 ]]; then break; fi
    sleep 2
  done
  is 'the new event at the old instance' 1 "$sent"
  # The mirror does not wait for our ClickHouse.
  for _ in {1..30}; do
    if [[ $(copied) == '1 0 1 0 0' ]]; then break; fi
    sleep 2
  done
  is 'with the new event' '1 0 1 0 0' "$(copied)"
}
small_end() {
  local file
  echo; echo '--- The large AI event keeps the move from its end'
  # 4: something is open.
  follow_file "$(grep -lx './analytics migrate cutover' "$work"/[0-9]*.sh)" 4
  expect 'AI events larger than MIGRATE_LARGEST_AI_EVENT_MB'
  follow 'migrate cutover --finish' 4
  if grep -F 'The migration is finished' "$work/out"; then fail 'it has ended without the large AI event'; fi
  echo; echo '--- With more memory, as the page says'
  limits=()
  deploy "PUBLIC_URL=http://127.0.0.1:$port/" "MIRROR_URL=http://$address:18080" MIRROR_MARKER=move-2026 "$geoip"
  sed -i '/^MIGRATE_LARGEST_AI_EVENT_MB=/d; s/^MIGRATE_MEMORY_MB=.*/MIGRATE_MEMORY_MB=2560/' "$stack/migrate.env"
  # The deployment has made the folder new.
  cd "$stack/code/deploy" || fail 'no folder'
  for file in copy verify; do echo "./analytics migrate $file --events" > "$work/small-$file"; done
  again "$work/small-copy" 'the later copy of events'
  if grep -F 'put aside' "$work/said"; then fail 'it is still put aside'; fi
  is 'with the large one' '1 0 1 1 1' "$(copied)"
  again "$work/small-verify" 'and its comparison'
  left_out "$work/said"
}

# docs/move-early-check.md, against the same stand-in. All that it reads is the same afterwards.
state() {
  docker exec "$old-db-1" pg_dump -U posthog -d "$database" > "$work/dump" || fail pg_dump
  # Newer ones write a random key.
  grep -vE '^.(un)?restrict ' "$work/dump" | sha256sum
  docker exec "$old-db-1" psql -U posthog -d "$database" -Atc 'SELECT sum(n_tup_ins + n_tup_upd + n_tup_del) FROM pg_stat_user_tables'
  ch "SELECT name, create_table_query FROM system.tables WHERE database = '$database' ORDER BY name" | sha256sum
  ch "SELECT name FROM system.tables WHERE database = '$database' AND engine LIKE '%MergeTree' ORDER BY name" > "$work/tables"
  local tables table
  mapfile -t tables < "$work/tables"
  for table in "${tables[@]}"; do echo "$table $(ch "SELECT count(), sum(cityHash64(*)) FROM $database.$table")"; done
  python3 - "$filer" <<'END'
import json, sys, urllib.parse, urllib.request
def walk(path):
    url = sys.argv[1] + urllib.parse.quote(path) + "/?limit=10000"
    asked = urllib.request.Request(url, headers={"Accept": "application/json"})
    for one in json.load(urllib.request.urlopen(asked)).get("Entries") or []:
        if one["Mode"] >> 31: walk(one["FullPath"])
        else: print(one["FullPath"], one["FileSize"], one["Mtime"])
walk("/buckets")
END
  docker ps -aq | sort | sha256sum
  docker volume ls -q | sort | sha256sum
}
refused() { # what was asked, the error to expect; the answer is on standard input
  local answer
  answer=$(cat)
  echo "$1: $(grep -m 1 -E "$2" <<< "$answer" | cut -c1-200)"
  grep -qE "$2" <<< "$answer" || fail "it may: $1"
}
early() {
  local asked kinds image=analytics:precheck
  docker tag analytics:move "$image"
  pages=$work/early
  page move-early-check.md "$pages"
  cat "$pages/list"
  sed -i "s/^IMAGE=.*/IMAGE=$image/; s/ analytics:arm64 / $image /" "$pages"/[0-9]*.sh
  state > "$work/before"
  wc -l "$work/before"
  # A build for tests has no web app in it, so the self test ends there.
  follow ' selftest' '0 1'
  expect 'analytics 0.'
  follow 'umask 077'
  expect "both databases: ${old}_default"
  follow 'Postgres user:'
  expect 'Postgres user: posthog'
  follow 'CREATE ROLE precheck'
  follow 'cat > settings'
  echo "MIGRATE_SOURCE_CLICKHOUSE_DATABASE=$database" >> settings
  echo; echo '--- With the two logins alone'
  # 1: a question stays open.
  follow 'migrate check --format json' '1 3 4'
  LINES_SHOWN=200 follow 'migrate report --counts'
  expect 'Counts of '
  follow 'cat >> settings'
  echo; echo '--- With the store and the keys'
  follow 'migrate check --format json' '3 4'
  LINES_SHOWN=200 follow 'migrate report --counts'
  expect ': BLOCKED'
  if grep -E '@|phc_|phx_|Fixture' counts.txt; then fail 'the counts have something personal'; fi
  follow 'migrate report <'
  expect 'STOP: solve or accept these'
  echo; echo '--- What the logins may not do'
  local sql=(docker exec -e "PGPASSWORD=$PG_PASSWORD" "$old-db-1" psql -h 127.0.0.1 -U precheck -d "$database")
  for asked in 'DELETE FROM posthog_team' "UPDATE posthog_team SET name = 'x'" 'CREATE TABLE precheck_x (a int)'; do
    "${sql[@]}" -c "$asked" 2>&1 | refused "$asked" 'read-only transaction'
    # Also if it changes that setting for itself, it has no right to.
    "${sql[@]}" -c 'SET default_transaction_read_only = off' -c "$asked" 2>&1 | refused "$asked" 'permission denied'
  done
  for asked in "INSERT INTO $database.person (team_id) VALUES (1)" "ALTER TABLE $database.person DELETE WHERE 1" \
    "CREATE TABLE $database.x (a Int8) ENGINE = Memory" 'SELECT 1 SETTINGS max_threads = 4' 'SELECT 1 SETTINGS readonly = 0'; do
    docker exec "$old-clickhouse-1" clickhouse-client -u precheck --password "$CH_PASSWORD" -q "$asked" 2>&1 | refused "$asked" 'DB::Exception'
  done
  ch 'SYSTEM FLUSH LOGS'
  kinds=$(ch "SELECT groupUniqArray(query_kind) FROM system.query_log WHERE user = 'precheck' AND type = 'QueryFinish'")
  echo "kinds of queries: $kinds"
  [[ $kinds == *Select* && ! $kinds =~ Insert|Alter|Create|Drop|Delete ]] || fail 'other queries than to read'
  follow 'DROP ROLE precheck'
  follow 'Postgres logins'
  for asked in 'Postgres logins: 0' 'ClickHouse logins: 0' 'containers: 0'; do expect "$asked"; done
  # Interrupted in the middle, and cleaned up from a new terminal.
  docker tag analytics:move "$image"
  follow 'umask 077'
  follow 'CREATE ROLE precheck'
  follow 'cat > settings'
  echo "MIGRATE_SOURCE_CLICKHOUSE_DATABASE=$database" >> settings
  # So much memory is never free, so it pauses until it is interrupted.
  echo MIGRATE_MIN_FREE_MEMORY_MB=99999999 >> settings
  # shellcheck disable=SC1090
  (source "$(block 'migrate check --format json')" 2> /dev/null) &
  for _ in {1..50}; do if [[ -n $(docker ps -q --filter name=^precheck$) ]]; then break; fi; sleep 0.1; done
  sleep 1
  docker kill precheck || fail 'the check was over before it was interrupted'
  env -i "PATH=$PATH" HOME=/root bash "$(block 'DROP ROLE precheck')"
  follow 'Postgres logins'
  for asked in 'Postgres logins: 0' 'ClickHouse logins: 0' 'containers: 0'; do expect "$asked"; done
  [[ ! -e /root/precheck/settings ]] || fail 'the settings are still there'
  state > "$work/after"
  diff "$work/before" "$work/after" || fail 'the early check has changed something'
  ls -l /root/precheck
  rm -r /root/precheck
  cd "$ROOT" || exit 1
  pages=$work
  echo "THE EARLY CHECK HAS CHANGED NOTHING, after $SECONDS s"
}

set +u
[[ -n $is_real$SKIP_EARLY ]] || early
[[ -z ${ONLY_EARLY:-} ]] || exit 0
step prepare
follow 'OLD='
follow 'free -h'
follow 'sharded_session_replay_events'
deploy "PUBLIC_URL=http://127.0.0.1:$port"
# Can the network of the app reach the old instance? Not a question to the product.
reaches() { docker run --rm "${label[@]}" --memory 64m --network "${new}_web" "$old_image" timeout 5 bash -c "< /dev/tcp/$address/18080"; }
if ! reaches 2> /dev/null; then
  echo 'containers do not reach this machine:'
  iptables -S INPUT | head
  # Only on a VM that is thrown away.
  [[ -z $is_real ]] || fail 'the firewall of this machine keeps containers from it'
  iptables -I INPUT -i 'br-+' -j ACCEPT
  reaches || fail 'the network of the app does not reach the old instance'
fi
follow 'GeoLite2-City.mmdb'
geoip=GEOIP_DATABASE=/data/GeoLite2-City.mmdb
deploy "PUBLIC_URL=http://127.0.0.1:$port" "$geoip"
follow './analytics status'
expect 'ready: 200'
step settings
follow 'CREATE ROLE migrate'
follow 'MIGRATE_NETWORK='
expect 14
sed 's/^nano /sed -i "s,^MIGRATE_SOURCE_API_KEY=,\&'"${OLD_KEY:-phx_made_up}"'," /' "$(block 'nano ')" > "$work/key.sh"
with_key() {
  # shellcheck disable=SC1091
  source "$work/key.sh" || fail 'the key was not written'
}
# In small mode it stays empty until the last comparison.
if [[ -n $small ]]; then small_settings; else with_key; fi
if [[ -n ${SETTINGS:-} ]]; then cat "$SETTINGS" >> "$stack/migrate.env"; fi
if [[ -n ${VERIFY_DAYS:-} ]]; then sed -i "s/verify --old-flags/& $VERIFY_DAYS/" "$work"/[0-9]*.sh; fi
[[ -n $is_real ]] || printf '%s\n' "MIGRATE_SOURCE_CLICKHOUSE_DATABASE=$database" MIGRATE_SOURCE_SECRET_KEY_FALLBACKS=synthetic-old-secret-key \
  MIGRATE_SOURCE_SALT_KEY=fixture-legacy-salt MIGRATE_SOURCE_FLAGS_SECRET_KEYS=fixture-flags-key-longer-than-thirty-two-bytes,short-flags-key \
  MIGRATE_WAIT_SECONDS=5 >> "$stack/migrate.env"
step check
LINES_SHOWN=70 follow 'migrate check' '0 3 4'
[[ -z $small ]] || small_check
accept
step first-copy
again "$(block 'migrate copy')" 'the first copies'
[[ -z $small ]] || small_copy
again "$(block 'migrate verify --events')" 'the first comparison'
sed -i "s/you@example.com/${ADMIN:-owner@example.test}/; s/person@example.com/${PERSON:-sso@example.test}/" "$work"/[0-9]*.sh
follow 'make-admin'
deploy "PUBLIC_URL=http://127.0.0.1:$port" "MIRROR_URL=http://$address:18080" MIRROR_MARKER=move-2026 "$geoip"
step mirror
follow 'move_test'
[[ $(tail -1 "$work/out") == 1 ]] || { ch "SELECT event, team_id, timestamp FROM $database.sharded_events ORDER BY inserted_at DESC LIMIT 5"; curl -sS "http://127.0.0.1:$port/metrics" | grep -i mirror | head -30; } || true
[[ $(tail -1 "$work/out") == 1 ]] || fail 'the event did not reach the old instance'
follow '-d analytics -q "SELECT JSONExtractString'
[[ $(wc -l < "$work/out") -ge 1 ]] || fail 'the event of the page is not here'
follow 'GROUP BY ip'
follow 'grep -i mirror' '0 1'
deploy "PUBLIC_URL=http://127.0.0.1:$port/" "MIRROR_URL=http://$address:18080" MIRROR_MARKER=move-2026 "$geoip"
step switch
follow '_ready'
expect 200
[[ -z $small ]] || small_new
follow 'FROM posthog_user'
follow 'reset-password'
expect '/reset/'
file=$(grep -l 'migrate copy --events' "$work"/[0-9]*.sh | sed -n 2p)
step copy
again "$file" 'check and the copies after the switch'
step verify
[[ -z $small ]] || with_key
again "$(block 'migrate verify --logs')" verify
step cutover
[[ -z $small ]] || small_end
follow_file "$(grep -lx './analytics migrate cutover' "$work"/[0-9]*.sh)" 0
expect 'Nothing is open'
LINES_SHOWN=60 follow 'migrate cutover --finish'
expect 'The migration is finished'
if [[ -z $small ]]; then
  step back
  follow 'migrate rollback --list' '0 3'
  [[ -e $stack/migration/only-here.tsv ]] || fail 'the list is not where the page says'
  follow 'migrate rollback --start' '0 3'
  follow_file "$(grep -lx './analytics migrate rollback' "$work"/[0-9]*.sh)" '0 3'
  step copy-again
  again "$file" 'coming again: the copies'
  step verify-again
  again "$(block 'migrate verify --logs')" 'coming again: verify'
  step cutover-again
  follow 'migrate cutover --finish'
  expect 'The migration is finished'
fi
deploy "PUBLIC_URL=http://127.0.0.1:$port/" "$geoip"
step close
follow 'migrate close'
[[ -z $(docker ps -aq --filter "label=analytics.migrate=$new") ]] || fail 'a container with the old passwords is still there'
sed -i "s/-q 'DROP USER/-d $database -q 'DROP USER/" "$(block 'DROP ROLE')"
follow 'DROP ROLE'
[[ ! -e $stack/migrate.env ]] || fail 'the settings are still there'
[[ $(ch "SELECT count() FROM system.users WHERE name = 'migrate'") == 0 ]] || fail 'the login is still there'
if [[ -n $small ]]; then echo "SMALL MODE: THE PAGE WAS FOLLOWED in $SECONDS s, without the early check and the way back"
else echo "ALL OF THE PAGE WAS FOLLOWED in $SECONDS s"; fi
