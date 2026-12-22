#!/usr/bin/env bash
# Memory of ClickHouse and Postgres: idle, and after loading and querying events.
# Usage: measure.sh ours|default [events]
#   ours     the settings of compose.yml
#   default  the images as they come, with the same limits
set -euo pipefail
variant=$1 events=${2:-3000000}
here=$(cd "$(dirname "$0")" && pwd) root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
export COMPOSE_PROJECT_NAME=pack-measure-$variant BACKUP_DIR=$work ANALYTICS_IMAGE=none SECRET_KEY=x \
  POSTGRES_PASSWORD=x CLICKHOUSE_PASSWORD=x CLICKHOUSE_READ_PASSWORD=x PUBLIC_URL=http://x
files=(-f "$root/deploy/compose.yml" -f "$here/compose.labels.yml")
if [[ $variant == default ]]; then
  cat > "$work/default.yml" <<'END'
services:
  clickhouse:
    configs: !reset []
    environment: { CLICKHOUSE_SKIP_USER_SETUP: "0" }
  postgres:
    command: !reset null
END
  files+=(-f "$work/default.yml")
fi
compose() { docker compose --progress quiet "${files[@]}" "$@"; }
trap 'compose down -v; rm -rf "$work"' EXIT
ch() { compose exec -T clickhouse clickhouse-client --user analytics --password x -d analytics "$@"; }
# What `docker stats` shows, and the part that cannot be given back.
memory() {
  compose exec -T "$1" cat /sys/fs/cgroup/memory.current /sys/fs/cgroup/memory.stat |
    awk 'NR == 1 { all = $1 } $1 == "anon" { anon = $2 } $1 == "inactive_file" { file = $2 }
         END { printf "%d MB (anonymous %d)", (all - file) / 1048576, anon / 1048576 }'
}
report() { echo "$variant | $1 | clickhouse $(memory clickhouse) | postgres $(memory postgres)"; }

compose up -d --wait postgres clickhouse
sleep 45
report idle
cat "$root"/migrations/clickhouse/*.sql | ch
batch=50000
start=$SECONDS
for ((from = 0; from < events; from += batch)); do
  echo "INSERT INTO events SELECT 1, generateUUIDv4(), ['\$pageview','\$autocapture','\$pageleave','signup','purchase'][1 + rand(1) % 5] AS e,
    toString(rand(2) % 200000) AS d, now64(6) - rand(3) % 5184000, now64(6),
    format('{{\"\$current_url\":\"https://example.com/p/{}\",\"\$browser\":\"{}\",\"\$os\":\"{}\",\"\$screen_width\":{},\"plan\":\"{}\",\"\$lib\":\"web\",\"\$lib_version\":\"1.2.3\",\"token\":\"{}\",\"\$session_id\":\"{}\",\"\$referrer\":\"https://search.example/{}\"}}',
      toString(rand(4) % 5000), ['Chrome','Safari','Firefox'][1 + rand(5) % 3], ['Mac','Windows','Linux'][1 + rand(6) % 3], toString(rand(7) % 2000), ['free','pro'][1 + rand(8) % 2], hex(rand64(9)), hex(rand64(10)), hex(rand64(11))),
    '', toUUID(UUIDNumToString(toFixedString(unhex(leftPad(lower(hex(toUInt64(d))), 32, '0')), 16))), now64(3),
    '{\"email\":\"x@example.com\",\"plan\":\"pro\",\"\$initial_browser\":\"Chrome\"}', 'full', '', '', '', '', '', hex(rand(12) % 300000), false, toUInt64(toUnixTimestamp64Micro(now64(6)))
    FROM numbers($batch) SETTINGS max_block_size = $batch, min_insert_block_size_rows = 0, min_insert_block_size_bytes = 0;"
done | ch
echo "$variant | loaded $events events in $((SECONDS - start)) s, $(ch -q "SELECT formatReadableSize(sum(bytes_on_disk)), count() FROM system.parts WHERE active AND table = 'events' FORMAT CSV") parts"
report 'after load'
queries=(
  "SELECT toDate(timestamp) d, event, count() FROM events WHERE team_id = 1 GROUP BY d, event"
  "SELECT toDate(timestamp) d, uniq(person_id) FROM events WHERE team_id = 1 GROUP BY d"
  "SELECT JSONExtractString(properties, '\$current_url') u, count() c FROM events WHERE team_id = 1 GROUP BY u ORDER BY c DESC LIMIT 25"
  "SELECT count() FROM events FINAL WHERE team_id = 1"
  "SELECT level, count() FROM (SELECT person_id, windowFunnel(604800)(toDateTime(timestamp), event = '\$pageview', event = 'signup', event = 'purchase') level FROM events WHERE team_id = 1 GROUP BY person_id) GROUP BY level"
  "SELECT * FROM events WHERE team_id = 1 ORDER BY timestamp DESC LIMIT 100"
  "SELECT count(DISTINCT uuid) FROM events WHERE team_id = 1"
)
for query in "${queries[@]}"; do
  if result=$(ch --time --memory-usage=readable -q "$query FORMAT Null" 2>&1); then
    echo "$variant | $(tr '\n' ' ' <<< "$result")| ${query:0:90}"
  else
    echo "$variant | FAILED $(grep -oE 'Code: [0-9]+|MEMORY_LIMIT[A-Z_]*' <<< "$result" | tr '\n' ' ')| ${query:0:90}"
  fi
done
for query in "${queries[@]:0:4}"; do ch -q "$query FORMAT Null" & done
wait
report 'after queries'
sleep 60
report 'idle again'
echo "$variant | peak clickhouse $(($(compose exec -T clickhouse cat /sys/fs/cgroup/memory.peak) / 1048576)) MB with page cache, $(ch -q "SELECT count() FROM system.tables WHERE database = 'system' AND engine LIKE '%MergeTree'") system log tables"
