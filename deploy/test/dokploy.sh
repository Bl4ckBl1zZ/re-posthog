#!/usr/bin/env bash
# The stack in a real Dokploy: a domain with TLS, another stack with the same names,
# backup from a scheduled job and from a terminal, restore, a new version and back.
# Installs Dokploy on this machine, so only on a VM that is thrown away. As root.
# Usage: [FORM=compose.gate] dokploy.sh <image>, with it with the optional gate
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
}
key=$(head -c 32 /dev/urandom | base64 -w 0) password=$(openssl rand -hex 32)
env_file "$image"
app=$(client create analytics "http://$address:9419/repository" v1 "$work/env" analytics.test)
log=$(client deploy analytics)
code=/etc/dokploy/compose/$app/code/deploy
if grep -i 'warning' "$log"; then echo '(warnings of the deployment)'; fi

# Through Traefik, with its own certificate, as for a domain without Let's Encrypt.
export URL=https://analytics.test
site() { curl -ks --resolve analytics.test:443:127.0.0.1 --resolve analytics.test:80:127.0.0.1 "$@"; }
ready() {
  for _ in {1..120}; do if [[ $(site -o /dev/null -w '%{http_code}' "$URL/_ready") == 200 ]]; then return; fi; sleep 2; done
  docker logs --tail 30 "$app-app-1"
  site -i "$URL/_ready"
  fail 'not ready at its domain'
}
ready
[[ $(site -o /dev/null -w '%{http_code}' http://analytics.test/_health) =~ ^30[1278]$ ]] || fail 'HTTP is not redirected to HTTPS'
check 'deployed, with a domain and TLS, next to a stack with the same names'
for service in postgres clickhouse; do
  [[ $(docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}' "$app-$service-1") == "${app}_data " ]] ||
    fail "$service is in another network"
  [[ -z $(docker port "$app-$service-1") ]] || fail "$service has a port"
done
check 'the databases are only in their own network'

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
product load "$work/update" 60 & loader=$!
token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$work/session")
python3 "$ROOT/deploy/test/gap/probe.py" "$token" "$work/probe" "domain=$URL" & probe=$!
sleep 2
before=$(others '{{.Id}} {{.State.StartedAt}}')
client deploy analytics v2 "$work/env" > /dev/null
ready
sleep 3
docker restart "$app-app-1" > /dev/null
sleep 5
kill "$probe"
wait "$probe" || true
awk '{ if ($4 != 200) bad[$4]++; if ($5 > slowest) slowest = $5 } END { printf "%d requests during a deployment and a restart, the slowest took %.1f s", NR, slowest / 1000
  for (kind in bad) printf ", %d x %s", bad[kind], kind; print "" }' "$work/probe"
! awk '$4 != 200' "$work/probe" | grep -q . || fail 'requests failed during a deployment or a restart'
[[ $(docker inspect -f '{{.Config.Image}}' "$app-app-1") == "$newer" ]] || fail 'not the new image'
[[ $(others '{{.Id}} {{.State.StartedAt}}') == "$before" ]] || fail 'the deployment replaced more than the app'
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
