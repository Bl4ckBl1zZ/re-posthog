# shellcheck shell=bash
# shellcheck disable=SC2154  # from dokploy.sh, which reads this with PART=pages
# What becomes of the last event of pages that people leave, in five restarts of the app: what Traefik
# answered and how long it held each request. Needs SDK_DIR.
grep -q analytics.test /etc/hosts || echo '127.0.0.1 analytics.test' >> /etc/hosts
INSECURE=1 python3 "$ROOT/deploy/test/real.py" "$URL" "$work/session" signup
token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$work/session")
printf '\naccessLog: { filePath: /etc/dokploy/traefik/dynamic/access.log, format: json }\n' >> /etc/dokploy/traefik/traefik.yml
docker restart dokploy-traefik > /dev/null
ready
in_browser_net env SDK_DIR=/sdk PLAYWRIGHT_BROWSERS_PATH=/browsers CLOSING=1 node "$ROOT/deploy/test/gap/browser.mjs" "$token" "$work/js" 18499 "hold=$URL" & pages=$!
sleep 12
for n in 1 2 3 4 5; do
  begin=$(date +%s%3N)
  docker restart "$app-app-1" > /dev/null
  ready
  echo "restart-$n $begin $(date +%s%3N)" >> "$work/actions"
  sleep 6
done
kill "$pages"
wait "$pages" || true
sleep 15
docker exec "$app-clickhouse-1" clickhouse-client -d analytics -q "SELECT JSONExtractString(properties, 'way'), JSONExtractInt(properties, 'n'), uniqExact(uuid) FROM events WHERE event = 'gap' GROUP BY 1, 2" > "$work/stored-pages"
: > "$work/none"
python3 "$ROOT/deploy/test/gap/report.py" "$work/actions" "$work/stored-pages" "$work/js" "$work/none" || true
python3 - "$work/actions" "$work/js" "$work/stored-pages" /etc/dokploy/traefik/dynamic/access.log <<'P'
import collections, datetime, json, sys
actions = [(name, int(a), int(b)) for name, a, b in (line.split() for line in open(sys.argv[1]))]
stored = {int(n) for way, n, _ in (line.split() for line in open(sys.argv[3])) if way == "hold-closing"}
sent = {int(row[2]): int(row[3]) for row in (line.split() for line in open(sys.argv[2])) if row[1] == "hold-closing"}
print("pages left:", len(sent), "lost:", len(set(sent) - stored))
kinds = collections.Counter()
rows = []
for line in open(sys.argv[4]):
    it = json.loads(line)
    begin = datetime.datetime.fromisoformat(it["StartUTC"].replace("Z", "+00:00")[:26].rstrip("+") + ("+00:00" if "+" not in it["StartUTC"][:26] else "")).timestamp() * 1000
    rows.append((begin, it))
    kinds[it.get("RequestMethod"), it["RequestPath"].split("?")[0], it["DownstreamStatus"]] += 1
for kind, n in sorted(kinds.items(), key=str): print(n, *kind)
for n in sorted(set(sent) - stored):
    print(f"lost {n}, sent {min((abs(sent[n] - a), sent[n] - a, name) for name, a, _ in actions)[1:]} ms after")
for begin, it in rows:
    if it["DownstreamStatus"] != 200 and it["RequestMethod"] == "POST": print(int(begin - actions[0][1]), it["RequestMethod"], it["RequestPath"].split("&_=")[0][:60], it["DownstreamStatus"], "origin", it.get("OriginStatus"), "held", it["Duration"] // 1000000, "ms, tries", it.get("RetryAttempts"), it.get("RequestProtocol"))
P
