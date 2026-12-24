#!/usr/bin/env bash
# The stack in a real Dokploy: a domain with TLS, another stack with the same names,
# backup from a scheduled job and from a terminal, restore, a new version and back.
# Installs Dokploy on this machine, so only on a VM that is thrown away. As root.
# Usage: [FORM=compose.gate] dokploy.sh <image>, with it with the optional gate.
# TRAEFIK=v3.6.7: with this version of Traefik, not the one of the installer.
# PART=move: only the change of a domain from another product to this one, and back.
# PART=tunnel: only an address without HTTPS, as behind a Cloudflare Tunnel, that goes from another product to this one and back.
# PART=pages: only what is lost of pages that people leave, and why.
set -Eeuo pipefail
trap 'echo "failed: line $LINENO: $BASH_COMMAND" >&2' ERR
[[ -n ${BOAT_VM:-}${THROW_AWAY:-} ]] || { echo "only on a VM that is thrown away: THROW_AWAY=1" >&2; exit 2; }
[[ $(id -u) == 0 ]] || exec sudo -E env THROW_AWAY=1 bash "$0" "$@"
cd "$(dirname "$0")/../.."
ROOT=$PWD image=$1 newer=analytics:newer
work=$(mktemp -d)
export STATE=$work/state HOME=/root
client() { python3 "$ROOT/deploy/test/dokploy.py" "$@"; }
check() { echo "ok: dokploy: $1"; }
fail() { echo "not ok: dokploy: $1" >&2; exit 1; }
quietly() { "$@" > "$work/out" 2>&1 || { tail -50 "$work/out"; fail "failed: $*"; }; }
address=$(hostname -I | cut -d' ' -f1)

if ! docker service inspect dokploy > /dev/null 2>&1; then
  curl -fsSL https://dokploy.com/install.sh > "$work/install.sh"
  # Dokploy keeps the Traefik that it was installed with, so a server can have an older one than a new Dokploy brings.
  if [[ -n ${TRAEFIK:-} ]]; then sed -i "s/traefik:v[0-9][0-9.]*/traefik:$TRAEFIK/g" "$work/install.sh"; fi
  # It refuses if port 443 is in use, also for a moment.
  for _ in {1..6}; do
    if env ADVERTISE_ADDR="$address" bash "$work/install.sh" > "$work/out" 2>&1; then break; fi
    grep -q 'already running on port' "$work/out" || break
    ss -tulnp | grep -E ':(80|443|3000) ' || true
    sleep 10
  done
  docker service inspect dokploy > /dev/null 2>&1 || { tail -50 "$work/out"; fail 'Dokploy was not installed'; }
fi
for _ in {1..150}; do if curl -fs http://127.0.0.1:3000/api/trpc/settings.health > /dev/null; then break; fi; sleep 2; done
docker service inspect dokploy --format '{{.Spec.TaskTemplate.ContainerSpec.Image}}' | cut -d@ -f1
echo "Traefik $(docker inspect -f '{{.Config.Image}}' dokploy-traefik)"
[[ -z ${TRAEFIK:-} || $(docker inspect -f '{{.Config.Image}} {{.State.Status}}' dokploy-traefik) == "traefik:$TRAEFIK running" ]] || { docker logs --tail 20 dokploy-traefik; fail "not Traefik $TRAEFIK"; }
# Another image with the same program: update-real.sh tests new migrations.
printf 'FROM %s\nLABEL newer=1\n' "$image" | docker buildx build --builder default -q --load -t "$newer" - > /dev/null
client signup
client foreign

# The repository, over HTTP, with two versions.
git init -q --bare "$work/repository"
mkdir "$work/files"
cp -r deploy "$work/files/"
repository() { git -C "$work/files" -c user.name=t -c user.email=t@example.com "$@"; }
repository init -q -b master
repository add -A
repository commit -qm v1
repository tag v1
echo '# new in version 2' >> "$work/files/deploy/compose.yml"
repository commit -qam v2
repository tag v2
repository push -q "$work/repository" master v1 v2
cat > "$work/git.py" <<'P'
import os, subprocess, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
class Git(BaseHTTPRequestHandler):
    def do_GET(self):
        path, _, query = self.path.partition("?")
        length = int(self.headers.get("content-length") or 0)
        env = {**os.environ, "GIT_PROJECT_ROOT": sys.argv[1], "GIT_HTTP_EXPORT_ALL": "1", "PATH_INFO": path, "QUERY_STRING": query,
               "REQUEST_METHOD": self.command, "CONTENT_TYPE": self.headers.get("content-type", ""), "CONTENT_LENGTH": str(length),
               "GIT_PROTOCOL": self.headers.get("git-protocol", ""), "HTTP_CONTENT_ENCODING": self.headers.get("content-encoding", "")}
        out = subprocess.run(["git", "http-backend"], input=self.rfile.read(length), env=env, stdout=subprocess.PIPE).stdout
        head, _, body = out.partition(b"\r\n\r\n")
        headers = dict(line.split(": ", 1) for line in head.decode().split("\r\n"))
        self.send_response(int(headers.pop("Status", "200").split()[0]))
        for name, value in headers.items(): self.send_header(name, value)
        self.end_headers(); self.wfile.write(body)
    do_POST = do_GET
    def log_message(self, *_): pass
ThreadingHTTPServer(("0.0.0.0", 9419), Git).serve_forever()
P
git config --global --add safe.directory '*'
python3 "$work/git.py" "$work" & git=$!
trap 'kill $git' EXIT

env_file() { # image
  cat > "$work/env" <<END
ANALYTICS_IMAGE=$1
PUBLIC_URL=https://analytics.test
SECRET_KEY=$key
POSTGRES_PASSWORD=$password
CLICKHOUSE_PASSWORD=$password
CLICKHOUSE_READ_PASSWORD=$password
BACKUP_DIR=/var/backups/analytics
TRAEFIK_HOST=$([[ ${FORM:-} == *gate ]] || echo analytics.test)
END
  if [[ ${PART:-} == tunnel ]]; then printf '%s\n' TRAEFIK_HTTP_ENTRYPOINT=web CLIENT_IP_HEADER=CF-Connecting-IP >> "$work/env"; fi
}
if [[ ${PART:-} == tunnel ]]; then export HTTPS=no; fi
key=$(head -c 32 /dev/urandom | base64 -w 0) password=$(openssl rand -hex 32)
env_file "$image"
app=$(client create analytics "http://$address:9419/repository" v1 "$work/env" analytics.test)
log=$(client deploy analytics)
code=/etc/dokploy/compose/$app/code/deploy
if grep -i 'warning' "$log"; then echo '(warnings of the deployment)'; fi

# Through Traefik, with its own certificate, as for a domain without Let's Encrypt.
export URL=https://analytics.test
if [[ ${PART:-} == tunnel ]]; then URL=http://analytics.test; fi
site() { curl -ks --resolve analytics.test:443:127.0.0.1 --resolve analytics.test:80:127.0.0.1 "$@"; }
ready() {
  for _ in {1..120}; do if [[ $(site -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]]; then return; fi; sleep 2; done
  docker logs --tail 30 "$app-app-1"
  site -i "$URL/_ready"
  fail 'not ready at its domain'
}
ready
# What Traefik made of the labels.
traefik() { docker exec dokploy-traefik wget -qO- "http://127.0.0.1:8080/api/http/$1?per_page=100"; }
if [[ ${PART:-} == tunnel ]]; then source "$ROOT/deploy/test/dokploy-tunnel.sh"; exit; fi
for _ in {1..20}; do if [[ $(site -o /dev/null -w '%{http_code}' http://analytics.test/_health) == 30? ]]; then break; fi; sleep 0.5; done
[[ $(site -o /dev/null -w '%{http_code}' http://analytics.test/_health) =~ ^30[1278]$ ]] || fail 'HTTP is not redirected to HTTPS'
check 'deployed, with a domain and TLS, next to a stack with the same names'
for service in postgres clickhouse; do
  [[ $(docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}' "$app-$service-1") == "${app}_data " ]] ||
    fail "$service is in another network"
  [[ -z $(docker port "$app-$service-1") ]] || fail "$service has a port"
done
check 'the databases are only in their own network'
# All stacks of Dokploy, and Traefik, are in dokploy-network. The service with the domain is reachable there, so
# the same attempt must work for it.
reach() { # address port
  docker run --rm --network dokploy-network busybox:1.37 nc -z -w 3 "$1" "$2" 2> /dev/null
}
front=$([[ ${FORM:-} == *gate ]] && echo gate || echo app)
reach "$app-$front-1" 8000 || fail "the $front cannot be reached from the network of Dokploy, so this shows nothing"
for service in postgres:5432 clickhouse:8123 clickhouse:9000; do
  name=${service%:*} port=${service#*:}
  for way in "$app-$name-1" "analytics-$name" "$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$app-$name-1")"; do
    if reach "$way" "$port"; then fail "$name can be reached from the network of Dokploy at $way"; fi
  done
done
check 'nothing in the network of Dokploy reaches the databases'
# The only way of this stack is to port 8000 of the app.
routes() { # host
  python3 - "$1" 3< <(traefik routers) 4< <(traefik services) <<'P'
import json, os, sys
routers, services = json.load(os.fdopen(3)), {it["name"]: it for it in json.load(os.fdopen(4))}
for it in sorted(routers, key=lambda it: -it.get("priority", 0)):
    if sys.argv[1] in it["rule"] and "websecure" in it["entryPoints"]:
        service = services[it["service"] if "@" in it["service"] else it["service"] + "@" + it["provider"]]
        print(it["name"], it["status"], it.get("priority"), " ".join(server["url"] for server in service["loadBalancer"]["servers"]))
P
}
if [[ ${FORM:-} != *gate ]]; then
  routes analytics.test | tee "$work/routes"
  [[ $(wc -l < "$work/routes") == 2 && $(head -1 "$work/routes") == "$app-hold@docker enabled 1000 http://$app-app-1:8000" ]] ||
    fail 'not first the way that holds requests, and then the domain of Dokploy'
  ip=$(docker inspect -f '{{(index .NetworkSettings.Networks "dokploy-network").IPAddress}}' "$app-app-1")
  if cut -d' ' -f4- "$work/routes" | tr ' ' '\n' | grep -vxE "http://($app-app-1|$ip):8000"; then fail 'a route leads somewhere else'; fi
  check 'Traefik has ways to port 8000 of the app only: the one that holds requests, and behind it the domain of Dokploy'
fi

# People do not browse on the server. A browser there sees the network cards of containers come and
# go, and ends all that it has open. So it gets a network with a card of its own.
in_browser_net() {
  if ! ip netns list | grep -q '^browser'; then
    ip netns add browser
    ip link add browser0 type veth peer name eth0 netns browser
    ip addr add 10.77.0.1/30 dev browser0
    ip link set browser0 up
    ip -n browser addr add 10.77.0.2/30 dev eth0
    ip -n browser link set eth0 up
    ip -n browser link set lo up
    ip -n browser route add default via 10.77.0.1
    mkdir -p /etc/netns/browser
    printf '127.0.0.1 localhost\n10.77.0.1 analytics.test second.test\n' > /etc/netns/browser/hosts
  fi
  exec ip netns exec browser "$@"
}
if [[ ${PART:-} == move ]]; then source "$ROOT/deploy/test/dokploy-move.sh"; exit; fi
if [[ ${PART:-} == pages ]]; then source "$ROOT/deploy/test/dokploy-pages.sh"; exit; fi
grep -q analytics.test /etc/hosts || echo '127.0.0.1 analytics.test' >> /etc/hosts
product() { INSECURE=1 python3 "$ROOT/deploy/test/real.py" "$URL" "$work/session" "$@"; }
ids() { docker exec "$app-clickhouse-1" clickhouse-client -d analytics -q 'SELECT DISTINCT toString(uuid) FROM events' | sort > "$work/stored"; cut -d' ' -f2 "$1" | sort | comm -23 - "$work/stored" | wc -l; }
complete() { # file
  for _ in {1..90}; do if [[ $(ids "$1") == 0 ]]; then break; fi; sleep 1; done
  [[ $(ids "$1") == 0 ]] || fail "$(ids "$1") events are missing"
  for _ in {1..30}; do if product check 2> /dev/null; then return; fi; sleep 1; done
  product check
}
product signup
product load "$work/before" 3
complete "$work/before"
seen=$(docker exec "$app-postgres-1" psql -U analytics -qAtc "SELECT count(*) FROM information_schema.tables WHERE table_schema = 'public'")
((seen > 10)) || fail 'the tables are not in our Postgres'
check 'sign-up, events and queries at the domain'

# Another installation on the same server, with only the domain in Dokploy.
sed -e 's/analytics.test/second.test/; s/^TRAEFIK_HOST=.*/HTTP_BIND=127.0.0.1:8002\nGATE_BIND=127.0.0.1:8003/; s|^BACKUP_DIR=.*|BACKUP_DIR=/var/backups/second|' "$work/env" > "$work/env-second"
second=$(client create second "http://$address:9419/repository" v1 "$work/env-second" second.test)
client deploy second > /dev/null
echo '127.0.0.1 second.test' >> /etc/hosts
other() { INSECURE=1 python3 "$ROOT/deploy/test/real.py" https://second.test "$work/session-second" "$@"; }
for _ in {1..60}; do if [[ $(curl -ks -o /dev/null -w '%{http_code}' https://second.test/_ready) == 200 ]]; then break; fi; sleep 2; done
other signup
other load "$work/second" 3
product load "$work/before" 3
complete "$work/before"
stored() { docker exec "$1-clickhouse-1" clickhouse-client -d analytics -q 'SELECT DISTINCT toString(uuid) FROM events' | sort; }
sent() { cut -d' ' -f2 "$1" | sort; }
for _ in {1..60}; do if [[ -z $(comm -23 <(sent "$work/second") <(stored "$second")) ]]; then break; fi; sleep 1; done
[[ -z $(comm -23 <(sent "$work/second") <(stored "$second")) ]] || fail 'events of the second installation are missing'
[[ -z $(comm -12 <(sent "$work/second") <(stored "$app"))$(comm -12 <(sent "$work/before") <(stored "$second")) ]] || fail 'events went to the other installation'
check 'two installations side by side, each with its own events'
probe_for() { # name url session command...
  local name=$1 url=$2 session=$3 probe
  shift 3
  python3 "$ROOT/deploy/test/gap/probe.py" "$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$session")" "$work/probe-$name" "$name=$url" & probe=$!
  sleep 2
  "$@"
  sleep 6
  kill "$probe"
  wait "$probe" || true
  awk -v name="$name" '{ if ($4 != 200) bad[$4]++; if ($5 > slowest) slowest = $5 } END { printf "%s: %d requests, the slowest took %.1f s", name, NR, slowest / 1000
    for (kind in bad) printf ", %d x %s", bad[kind], kind; print "" }' "$work/probe-$name"
}
if [[ -d /sdk/node_modules ]]; then
  # What pages lose that people leave at once: while nothing happens, and in a restart without TRAEFIK_HOST.
  token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$work/session-second")
  in_browser_net env SDK_DIR=/sdk PLAYWRIGHT_BROWSERS_PATH=/browsers CLOSING=1 node "$ROOT/deploy/test/gap/browser.mjs" "$token" "$work/js-second" 18498 only-the-domain=https://second.test & pages=$!
  sleep 5
  begin=$(date +%s%3N)
  sleep 12
  echo "nothing $begin $(date +%s%3N)" > "$work/actions-second"
  sleep 5
  begin=$(date +%s%3N)
fi
probe_for only-the-domain https://second.test "$work/session-second" docker restart "$second-app-1"
if [[ -n ${pages:-} ]]; then
  echo "restart $begin $(date +%s%3N)" >> "$work/actions-second"
  sleep 12
  kill "$pages"
  wait "$pages" || true
  sleep 5
  docker exec "$second-clickhouse-1" clickhouse-client -d analytics -q "SELECT JSONExtractString(properties, 'way'), JSONExtractInt(properties, 'n'), uniqExact(uuid) FROM events WHERE event = 'gap' GROUP BY 1, 2" > "$work/stored-second"
  python3 "$ROOT/deploy/test/gap/report.py" "$work/actions-second" "$work/stored-second" "$work/js-second" "$work/probe-only-the-domain"
fi
docker ps -aq --filter "label=com.docker.compose.project=$second" | xargs docker rm -fv > /dev/null

pid=$(docker inspect -f '{{.State.Pid}}' "$app-app-1")
kill -9 "$pid"
sleep 3
ready
[[ $(docker inspect -f '{{.State.Pid}}' "$app-app-1") != "$pid" ]] || fail 'the app was not started again'
complete "$work/before"
check 'the app is started again after a crash'

printf '#!/bin/bash\nset -e\ncd %s\n./analytics backup\n./analytics status\n' "$code" > "$work/job"
quietly client schedule "$work/job"
grep -q 'ready: 200' "$work/out" || { cat "$work/out"; fail 'status in a job of Dokploy'; }
first=$("$code/analytics" backups | tail -1 | cut -d' ' -f1)
[[ -n $first ]] || fail 'the scheduled job made no backup'
check 'backup from a scheduled job of Dokploy'

product load "$work/later" 2
# Killed in the middle, with a database stopped too. What goes on must not make new
# containers: this server's Compose is not the one of Dokploy.
# shellcheck disable=SC2046
others() { docker inspect -f "$1" $(docker ps -aq --filter "label=com.docker.compose.project=$app") | grep -v "$(docker inspect -f '{{.Id}}' "$app-app-1")"; }
before=$(others '{{.Id}}')
setsid "$code/analytics" restore "$first" --keep-log --yes > "$work/out" 2>&1 & restore=$!
for _ in {1..600}; do if [[ -s /etc/dokploy/compose/$app/.restore ]]; then break; fi; sleep 0.1; done
[[ -s /etc/dokploy/compose/$app/.restore ]] || { cat "$work/out"; fail 'the restore did not begin'; }
kill -9 -- "-$restore" || fail 'the restore was over before it could be killed'
wait "$restore" || true
docker stop "$app-postgres-1" > /dev/null
quietly "$code/analytics" restore --continue
ready
[[ $(others '{{.Id}}') == "$before" ]] || fail 'going on with a restore replaced the databases'
check 'a restore that was killed goes on, with the same containers'
complete "$work/before"
complete "$work/later"
quietly "$code/analytics" restore --finish
check 'restore from a terminal'

if "$code/analytics" update v2 > "$work/out" 2>&1; then fail 'update would be undone by Dokploy'; fi
sleep 1
quietly "$code/analytics" backup
last=$("$code/analytics" backups | tail -1 | cut -d' ' -f1)
env_file "$newer"
product load "$work/update" 100 & loader=$!
act() { # name command...
  local name=$1 begin
  shift
  begin=$(date +%s%3N)
  "$@" > /dev/null
  ready
  echo "$name $begin $(date +%s%3N)" >> "$work/actions"
  sleep 5
}
crash() {
  local old
  old=$(docker inspect -f '{{.State.Pid}}' "$app-app-1")
  kill -9 "$old"
  for _ in {1..100}; do if [[ $(docker inspect -f '{{.State.Pid}}' "$app-app-1") != @(0|"$old") ]]; then return; fi; sleep 0.1; done
  fail 'the app was not started again'
}
new_version() {
  local before
  before=$(others '{{.Id}}')
  act nothing sleep 15
  act deployment client deploy analytics v2 "$work/env"
  [[ $(others '{{.Id}}') == "$before" ]] || fail 'the deployment replaced more than the app'
  act restart docker restart "$app-app-1"
  act with-postgres docker restart "$app-app-1" "$app-postgres-1"
  act crash crash
  act clickhouse docker restart "$app-clickhouse-1"
  # The labels for Traefik are at Postgres.
  before=$(docker inspect -f '{{.Id}}' "$app-postgres-1")
  echo POSTGRES_MEMORY=600m >> "$work/env"
  act postgres-replaced client deploy analytics v2 "$work/env"
  [[ $(docker inspect -f '{{.Id}}' "$app-postgres-1") != "$before" ]] || fail 'Postgres was not replaced'
}
sdks=()
if [[ -d /sdk/node_modules ]]; then
  # The SDKs check certificates. Traefik takes new files from this folder at once.
  dynamic=/etc/dokploy/traefik/dynamic
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=analytics.test -addext 'subjectAltName=DNS:analytics.test' -keyout "$dynamic/test.key" -out "$dynamic/test.crt" 2> /dev/null
  printf 'tls:\n  certificates:\n    - { certFile: %s/test.crt, keyFile: %s/test.key }\n' "$dynamic" "$dynamic" > "$dynamic/test.yml"
  for _ in {1..30}; do if curl -fs --cacert "$dynamic/test.crt" "$URL/_health" > /dev/null; then break; fi; sleep 1; done
  curl -fsS --cacert "$dynamic/test.crt" "$URL/_health" > /dev/null || fail 'Traefik does not use the certificate of the test'
  token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$work/session")
  SDK_DIR=/sdk NODE_EXTRA_CA_CERTS=$dynamic/test.crt node "$ROOT/deploy/test/gap/node.mjs" "$token" "$work/node" "deployment-and-restart=$URL" & sdks+=($!)
  PYTHONPATH=/python REQUESTS_CA_BUNDLE=$dynamic/test.crt SSL_CERT_FILE=$dynamic/test.crt python3 "$ROOT/deploy/test/gap/python.py" "$token" "$work/python" "deployment-and-restart=$URL" & sdks+=($!)
  in_browser_net env SDK_DIR=/sdk PLAYWRIGHT_BROWSERS_PATH=/browsers CLOSING=1 node "$ROOT/deploy/test/gap/browser.mjs" "$token" "$work/js" 18499 "deployment-and-restart=$URL" & sdks+=($!)
  sleep 8
fi
probe_for deployment-and-restart "$URL" "$work/session" new_version
if ((${#sdks[@]})); then
  sleep 35 # Longer than any request hangs.
  kill "${sdks[@]}"
  wait "${sdks[@]}" || true
  for _ in {1..10}; do
    docker exec "$app-clickhouse-1" clickhouse-client -d analytics -q "SELECT JSONExtractString(properties, 'way'), JSONExtractInt(properties, 'n'), uniqExact(uuid) FROM events WHERE event = 'gap' GROUP BY 1, 2" > "$work/stored-sdk"
    if [[ $(wc -l < "$work/stored-sdk") == "${seen_rows:-}" ]]; then break; fi
    seen_rows=$(wc -l < "$work/stored-sdk")
    sleep 3
  done
  for sdk in node python js closing; do
    (($(grep -c "^sent [^ ]*-$sdk " "$work/${sdk/closing/js}") > 50)) || fail "$sdk did not send"
  done
  python3 "$ROOT/deploy/test/gap/report.py" "$work/actions" "$work/stored-sdk" "$work"/{node,python,js,probe-deployment-and-restart} | tee "$work/report"
  [[ $(grep -cE '^(lost in all|stored twice): nothing$' "$work/report") == 2 ]] || fail 'the SDKs lost events, or some are there twice'
  check 'posthog-node, posthog-python and posthog-js lose nothing during a deployment, restarts and a crash'
fi
# A crash cuts the requests that the app has at that moment. SDKs send them again.
read -r _ from to < <(grep ^crash "$work/actions")
if awk -v from="$from" -v to="$to" '($4 != 200 || $5 > 15000) && !($4 == 502 && $3 > from - 1000 && $3 < to)' "$work/probe-deployment-and-restart" | grep .; then fail 'requests failed or hung during a deployment or a restart'; fi
[[ $(docker inspect -f '{{.Config.Image}}' "$app-app-1") == "$newer" ]] || fail 'not the new image'
wait "$loader"
complete "$work/update"
[[ -n $("$code/analytics" backups) ]] || fail 'the backups are gone after a deployment'
check 'a new version, under load'

quietly "$code/analytics" restore "$last" --with-version --keep-log --yes
grep -q 'in Dokploy too' "$work/out" || fail 'does not say to change Dokploy'
env_file "$image"
client deploy analytics v1 "$work/env" > /dev/null
ready
[[ $(docker inspect -f '{{.Config.Image}}' "$app-app-1") == "$image" ]] || fail 'not the old image'
for file in before later update; do complete "$work/$file"; done
quietly "$code/analytics" restore --finish
check 'back to the version before, with all events'
# The data volume is gone, for example because Dokploy deleted unused volumes.
docker rm -f "$app-app-1" > /dev/null
docker volume rm "${app}_app-data" > /dev/null
client deploy analytics > /dev/null
for _ in {1..60}; do if docker logs "$app-app-1" 2>&1 | grep -q 'THE LOG IS MISSING'; then break; fi; sleep 1; done
docker logs "$app-app-1" 2>&1 | grep 'THE LOG IS MISSING' | tail -1 | cut -c1-300 || fail 'it does not say that the log is missing'
# Traefik finds the new container a little later.
for _ in {1..30}; do
  answer=$(site -w '\n%{http_code}' "$URL/_ready")
  if [[ $answer == *'no events are accepted'*503 ]]; then break; fi
  sleep 1
done
[[ $answer == *'no events are accepted'*503 ]] || fail "it started empty: $answer"
quietly "$code/analytics" restore "$last" --yes
ready
complete "$work/before"
check 'without its data volume it refuses, and a restore brings it back'
echo "dokploy: all passed in $SECONDS s"
