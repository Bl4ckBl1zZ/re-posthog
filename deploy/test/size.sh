#!/usr/bin/env bash
# Time, load and space of backups and a restore at a real size, on 2 CPUs: 90 million
# events, 500,000 persons, 20 GB of recordings. Needs 130 GB of free disk and an hour,
# so only on a VM. Usage: [EVENTS=90000000] [RECORDINGS=20000] size.sh <image>
# To try the script: EVENTS=3000000 RECORDINGS=300 FILL_MEMORY=3g FILL_JOBS=2
source "$(dirname "$0")/lib.sh"
begin size 22495
image=$1 events=${EVENTS:-90000000} recordings=${RECORDINGS:-20000}
client() { python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" "$@"; }
note() { echo "$(date +%T) $*"; }
gb() { awk -v b="$1" 'BEGIN { printf "%.1f GB", b / 1e9 }'; }
used() { df -B1 --output=used / | tail -1; }
in_backups() { inside "du -sB1 /b/$1 | cut -f1"; }

# Not in the environment: there it does not count.
echo "CLICKHOUSE_MEMORY=${FILL_MEMORY:-12g}" > "$DIR/.env"
quietly analytics install --image "$image" --bind "127.0.0.1:$PORT" --url "$URL"
client signup
note "$(nproc) CPUs, $(df -BG --output=avail / | tail -1) free"
start=$(($(date +%s) - 180 * 86400))
fill() { # from count total
  ch --param_team=900001 --param_from="$1" --param_count="$2" --param_total="$3" --param_start="$start" --param_seconds=15552000 \
    --max_execution_time 3000 --max_memory_usage 0 --max_threads 1 -q "$(cat "$ROOT/crates/query/tests/insight_speed.sql")"
}
export -f fill ch service
export ROOT start COMPOSE_PROJECT_NAME
# shellcheck disable=SC2016
seq 0 100000 $((events - 1)) | xargs -P "${FILL_JOBS:-6}" -I{} bash -c "fill {} 100000 $events"
note "events are in after $SECONDS s"
pg "INSERT INTO persons (team_id, uuid, properties, created_at) SELECT 1, gen_random_uuid(), jsonb_build_object('email', 'user-' || n || '@example.com', 'plan', 'pro', 'name', md5(n::text)), now() FROM generate_series(1, 500000) n" &
# shellcheck disable=SC2016
in_data 'mkdir -p /data/blobs/replay/fill; cd /data/blobs/replay/fill; for ((i = 0; i < '"$recordings"'; i += 100)); do
  head -c 104857600 /dev/urandom | split -b 1048576 -a 3 -d - "$i-"; done; chown -R 65532:65532 /data/blobs/replay' &
wait
pg "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) SELECT 1, 'fill-' || id, id FROM persons WHERE team_id = 1 AND properties ? 'plan' ON CONFLICT DO NOTHING"
for _ in {1..60}; do
  if [[ $(ch -q "SELECT count() FROM system.merges") == 0 ]]; then break; fi
  sleep 5
done
sed -i "/^CLICKHOUSE_MEMORY=/d" "$DIR/.env"
quietly analytics install
# Everything on two CPUs, as on the server.
for name in app postgres clickhouse; do docker update --cpuset-cpus 0,1 "$(service "$name")" > /dev/null; done
HELPER_OPTIONS+=' --cpuset-cpus 0,1'
note "filled after $SECONDS s: ClickHouse $(gb "$(ch -q "SELECT sum(bytes_on_disk) FROM system.parts WHERE active")"), $(ch -q 'SELECT count() FROM events') events, Postgres $(gb "$(pg "SELECT pg_database_size('analytics')")"), recordings $(gb "$(in_data 'du -sB1 /data/blobs | cut -f1')")"

# What users notice meanwhile: sends an event 4 times a second and asks a query.
cat > "$WORK/probe.py" <<'P'
import json, sys, threading, time, urllib.request, uuid
url, session, stop = sys.argv[1], json.load(open(sys.argv[2])), threading.Event()
cookie, project, token = session
sent, asked, failed = [], [], [0.0]
def call(path, body, times, headers={}):
    start = time.time()
    request = urllib.request.Request(url + path, json.dumps(body).encode(), {"content-type": "application/json", "origin": url, **headers})
    try: urllib.request.urlopen(request, timeout=60).read(); times.append(time.time() - start)
    except OSError: failed[0] += max(0.25, time.time() - start) if times is sent else 0
def events():
    while not stop.is_set():
        call("/batch/", {"api_key": token, "batch": [{"event": "probe", "distinct_id": "probe", "uuid": str(uuid.uuid4())}]}, sent); time.sleep(0.25)
def queries():
    while not stop.is_set():
        query = f"SELECT count(), {time.time_ns()} FROM events"
        call(f"/api/environments/{project}/query/", {"query": {"kind": "HogQLQuery", "query": query}, "refresh": "force_blocking"}, asked, {"cookie": cookie}); time.sleep(2)
threads = [threading.Thread(target=work) for work in (events, queries)]
for thread in threads: thread.start()
sys.stdin.read(); stop.set()
for thread in threads: thread.join()
def show(times): times.sort(); return f"half {times[len(times) // 2] * 1000:.0f}, 99 % {times[int(len(times) * .99)] * 1000:.0f}, slowest {times[-1] * 1000:.0f} ms" if times else "none"
print(f"  events: {show(sent)}; not accepted for {failed[0]:.0f} s in all. Queries: {show(asked)}")
P
measured() { # name command...
  local name=$1 before began probe watch
  shift
  before=$(used) began=$(date +%s)
  mkfifo "$WORK/stop"
  python3 "$WORK/probe.py" "$URL" "$WORK/session" < "$WORK/stop" & probe=$!
  exec 7> "$WORK/stop"
  (most=0; while true; do now=$(used); if ((now > most)); then most=$now; echo "$most" > "$WORK/most"; fi; cut -d' ' -f1 /proc/loadavg >> "$WORK/load"; sleep 1; done) & watch=$!
  : > "$WORK/load"
  quietly "$@"
  note "$name: $(($(date +%s) - began)) s, disk at most +$(gb $(($(cat "$WORK/most") - before))), after it +$(gb $(($(used) - before))), highest load $(sort -n "$WORK/load" | tail -1)"
  exec 7>&-
  wait "$probe"
  kill "$watch"; wait "$watch" 2> /dev/null || true
  rm "$WORK/stop"
  grep -E '^(warning|read the)' "$WORK/out" || true
}
measured 'nothing for a minute' sleep 60
measured 'first backup' taskset -c 0,1 "$DIR/analytics" backup
first=$(last_backup)
note "  it has $(gb "$(in_backups "$first")") and recordings of $(gb "$(in_backups recordings)")"
fill 0 500000 500000
# shellcheck disable=SC2016
in_data 'cd /data/blobs/replay/fill; for i in {1..110}; do head -c 1048576 /dev/urandom > "later-$i"; done; chown -R 65532:65532 .'
BACKUP_KEEP=1 measured 'backup a day later' taskset -c 0,1 "$DIR/analytics" backup
inside 'cd /b/.checked && touch -d "24 days ago" 0?'
BACKUP_KEEP=1 measured 'the same with a sixteenth of the recordings to read again' taskset -c 0,1 "$DIR/analytics" backup
id=$(last_backup)
measured 'verify' taskset -c 0,1 "$DIR/analytics" verify "$id"
if ((${RESTORE:-1})); then
  measured 'restore' taskset -c 0,1 "$DIR/analytics" restore "$id" --keep-log --yes
  [[ $(ch -q 'SELECT count() FROM events WHERE team_id = 900001') -ge $events ]] || fail 'events are missing'
  measured 'finish' "$DIR/analytics" restore --finish
fi
note "all after $SECONDS s"
