# shellcheck shell=bash
# shellcheck disable=SC2154  # from dokploy.sh, which reads this with PART=move
# The order of docs/move-runbook.md in Dokploy: an address goes from the old product (a
# server that answers `old`) to this one, and back, while a client sends all the time.
printf '127.0.0.1 %s\n' analytics.test old.test >> /etc/hosts
dynamic=/etc/dokploy/traefik/dynamic
# As with a certificate that Let's Encrypt gave for the old product: Traefik has it.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=old.test -addext 'subjectAltName=DNS:old.test' -keyout "$dynamic/old.key" -out "$dynamic/old.crt" 2> /dev/null
printf 'tls:\n  certificates:\n    - { certFile: %s/old.crt, keyFile: %s/old.key }\n' "$dynamic" "$dynamic" > "$dynamic/old.yml"
INSECURE=1 python3 "$ROOT/deploy/test/real.py" "$URL" "$work/session" signup
token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$work/session")
setting() { sed -i "/^$1=/d" "$work/env"; echo "$1=$2" >> "$work/env"; }
redeploy() { client deploy analytics v1 "$work/env" > /dev/null; }
old_app() { client deploy old > /dev/null; }
who() { curl -s --cacert "$dynamic/old.crt" -o /dev/null -w '%{http_code} %header{x-who}' https://old.test/_health; }
wait_for() { # answer
  for _ in {1..60}; do if [[ $(who) == "$1" ]]; then return; fi; sleep 0.5; done
  fail "old.test answers '$(who)', not '$1'"
}
during() { # name command...
  local name=$1 probe begin
  shift
  CA=$dynamic/old.crt python3 "$ROOT/deploy/test/gap/probe.py" "$token" "$work/probe-$name" "$name=https://old.test" & probe=$!
  sleep 2
  begin=$(date +%s%3N)
  "$@"
  echo "$name: the steps took $((($(date +%s%3N) - begin) / 1000)) s"
  sleep 5
  kill "$probe"
  wait "$probe" || true
  # Who answered, one line for each change. Requests that hang end later, so by their begin.
  sort -n -k3 "$work/probe-$name" | awk '
    function line() { printf "  from %6.1f s to %6.1f s: %4d x %s, the slowest %.1f s\n", (first - zero) / 1000, (last - zero) / 1000, n, kind, slowest / 1000 }
    NR == 1 { zero = $3 }
    $4 != kind { if (n) line(); kind = $4; first = $3; n = slowest = 0 }
    { n++; last = $3; if ($5 > slowest) slowest = $5 }
    END { line() }'
  awk '$4 !~ /^200/ { bad++ } END { printf "  %d of %d failed\n", bad, NR }' "$work/probe-$name"
}

echo '--- both run: the old product has the address, this one its own, in its own place'
client old old.test
wait_for '200 old'
# A name that nobody has: copies are not what this looks at.
setting MIRROR_URL http://old-1.invalid
setting MIRROR_MARKER marker-of-the-test
redeploy
ready
wait_for '200 old'

to_new() {
  setting TRAEFIK_HOST old.test
  setting PUBLIC_URL https://old.test
  redeploy
  wait_for '200 '
}
to_old() {
  setting TRAEFIK_HOST analytics.test
  setting PUBLIC_URL https://analytics.test
  redeploy
  wait_for '200 old'
}
move_domain() { # Not needed at once: for the next certificate.
  client domain old none
  old_app
  sleep 3
  client domain analytics old.test
  redeploy
}
domain_back() {
  client domain old old.test web 8000
  old_app
  sleep 3
  client domain analytics analytics.test
  redeploy
}
during 1-there to_new
wait_for '200 '
check 'this one answers at the address, with the certificate that Traefik had; the old product runs, with its domain'
during 2-back to_old
check 'the old product answers again'
during 3-there-again to_new
# The labels for Traefik are at Postgres. While it is replaced, the old product must not get anything.
replace_postgres() {
  local before
  before=$(docker inspect -f '{{.Id}}' "$app-postgres-1")
  setting POSTGRES_MEMORY 600m
  redeploy
  [[ $(docker inspect -f '{{.Id}}' "$app-postgres-1") != "$before" ]] || fail 'Postgres was not replaced'
}
during postgres-replaced replace_postgres
if awk '$4 == "200-old"' "$work/probe-postgres-replaced" | grep .; then fail 'the old product got requests while Postgres was replaced'; fi
during 4-the-domain-in-Dokploy-too move_domain
wait_for '200 '
during 5-the-domain-back domain_back
wait_for '200 '
during 6-back to_old
for file in "$work"/probe-*; do
  if awk '$4 !~ /^200/' "$file" | sort -k3 -n | head -3 | grep .; then failed=1; fi
done
[[ -z ${failed:-} ]] || fail 'requests failed while the address changed its owner'
check "an address goes to this product and back without a failed request, in $SECONDS s"

# Copies of new events go from this app to a second domain of the old product, which leads
# back to this server. Last, because ufw also stops the test's own server for git.
client second old second.old.test web 8000
old_app
traefik_ip=$(docker inspect -f '{{(index .NetworkSettings.Networks "dokploy-network").IPAddress}}' dokploy-traefik)
gateway=$(docker network inspect bridge -f '{{(index .IPAM.Config 0).Gateway}}')
inside() { # curl in the network of the app
  docker run --rm --network "container:$app-app-1" mirror.gcr.io/library/nginx:1.29-alpine curl -sk -m 8 -o /dev/null -w '%{http_code} %header{x-who}' "$@" || true
}
second() { # address: the second domain, if the name leads there
  inside --resolve "second.old.test:443:$1" https://second.old.test/e/
}
for _ in {1..30}; do if [[ $(curl -sk --resolve second.old.test:443:127.0.0.1 -o /dev/null -w '%{http_code}' https://second.old.test/) == 200 ]]; then break; fi; sleep 1; done
look() {
  echo "  $1: address of the server '$(second "$address")', gateway of Docker '$(second "$gateway")', Traefik in dokploy-network '$(second "$traefik_ip")'," \
    "the container itself '$(inside "http://$(docker ps --format '{{.Names}}' | grep '^old-.*web-1$'):8000/e/")'; a port of the server that ufw closes: $(inside -m 4 "http://$address:9419/")"
  [[ $(second "$address") == '200 old' ]] || unreachable="${unreachable:-} $1,"
}
look 'without ufw'
ufw default deny incoming > /dev/null
for port in 22 80 443; do ufw allow "$port/tcp" > /dev/null; done
ufw --force enable > /dev/null
ufw status | head -1
look 'with ufw'
curl -fsSL https://raw.githubusercontent.com/chaifeng/ufw-docker/master/ufw-docker -o "$work/ufw-docker"
bash "$work/ufw-docker" install > "$work/out" 2>&1 || tail -5 "$work/out"
ufw reload > /dev/null
look 'with ufw and ufw-docker'
[[ -z ${unreachable:-} ]] || fail "from inside the app, the second domain of the old product is out of reach:$unreachable"
check 'this app reaches the second domain of the old product through Traefik, also with ufw'
