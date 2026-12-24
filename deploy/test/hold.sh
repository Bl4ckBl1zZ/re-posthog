#!/usr/bin/env bash
# The way of TRAEFIK_HOST with the labels of compose.yml, a real Traefik, a CA for tests and an app that can
# break off: nothing is sent twice, everything arrives unchanged, the certificate of another product
# is used and none is asked for, and what many slow connections do.
# Needs no image of ours. Usage: [TRAEFIK=v3.8.0] hold.sh. Without it, the oldest version that is known to be in use.
set -Eeuo pipefail
trap 'echo "failed: line $LINENO: $BASH_COMMAND" >&2' ERR
cd "$(dirname "$0")/../.."
name=pack-hold version=${TRAEFIK:-v3.6.7} work=$(mktemp -d) port=22495 plain_port=22494
own=(--label job=rewrite --label lane=pack)
end() { local code=$?; trap - EXIT; docker ps -aq --filter "name=^$name" | xargs -r docker rm -fv > /dev/null; docker network rm "$name" > /dev/null 2>&1 || true; rm -rf "$work"; exit $code; }
trap end EXIT
check() { echo "ok: hold: $1"; }
# For points on which no other depends: the rest runs too, and the test fails at its end.
failed=0
problem() { failed=1; echo "not ok: hold: $1" >&2; }
fail() { echo "not ok: hold: $1" >&2; docker logs --tail 5 "$name-traefik" >&2 || true; exit 1; }
docker network create "${own[@]}" "$name" > /dev/null
# The labels as Compose makes them.
labels() { # TRAEFIK_HOST [setting=value...]
  env "${@:2}" TRAEFIK_HOST="$1" ANALYTICS_IMAGE=x PUBLIC_URL=x SECRET_KEY=x POSTGRES_PASSWORD=x CLICKHOUSE_PASSWORD=x CLICKHOUSE_READ_PASSWORD=x \
    COMPOSE_PROJECT_NAME=$name docker compose -f deploy/compose.yml config --format json |
    python3 -c 'import json, sys; [print(f"{key}={value}") for key, value in json.load(sys.stdin)["services"]["postgres"]["labels"].items()]' > "$work/labels"
}
holder() { # TRAEFIK_HOST [setting=value...]: the container with the labels, in no network of Traefik
  labels "$@"
  start_holder
}
start_holder() {
  docker rm -f "$name-postgres-1" > /dev/null 2>&1 || true
  docker run -d "${own[@]}" --label-file "$work/labels" --memory 20m --network none --name "$name-postgres-1" mirror.gcr.io/library/busybox:1.37 sleep 9999 > /dev/null
}
python() { # name options...
  local container=$1
  shift
  docker run -d "${own[@]}" --memory 400m --ulimit nofile=65536:65536 --name "$container" --network "$name" -v "$PWD/deploy/test/hold.py:/hold.py:ro" "$@" \
    mirror.gcr.io/library/python:3.13-alpine python /hold.py server > /dev/null
}
docker run -d "${own[@]}" --memory 100m --name "$name-ca" --network "$name" --network-alias pebble -e PEBBLE_VA_ALWAYS_VALID=1 -e PEBBLE_VA_NOSLEEP=1 -e PEBBLE_WFE_NONCEREJECT=0 \
  ghcr.io/letsencrypt/pebble:2.8.0 -config /test/config/pebble-config.json > /dev/null
docker cp "$name-ca:/test/certs/pebble.minica.pem" "$work/ca.pem" > /dev/null
chmod a+rX "$work" "$work/ca.pem"
# As Dokploy sets it up. Without a profile, this CA gives certificates for 90 days or for 6, by chance, and Traefik renews one
# for 6 days when it starts.
docker run -d "${own[@]}" --memory 1g --name "$name-traefik" --network "$name" -p "127.0.0.1:$port:443" -p "127.0.0.1:$plain_port:80" -v /var/run/docker.sock:/var/run/docker.sock:ro \
  -v "$work/ca.pem:/ca.pem:ro" -e LEGO_CA_CERTIFICATES=/ca.pem "mirror.gcr.io/library/traefik:$version" --providers.docker.exposedbydefault=false \
  --entrypoints.web.address=:80 --entrypoints.websecure.address=:443 --certificatesresolvers.letsencrypt.acme.caserver=https://pebble:14000/dir --certificatesresolvers.letsencrypt.acme.email=a@example.com \
  --certificatesresolvers.letsencrypt.acme.storage=/acme.json --certificatesresolvers.letsencrypt.acme.tlschallenge=true --certificatesresolvers.letsencrypt.acme.profile=default > /dev/null
# The other product, with the domain as Dokploy writes it.
# shellcheck disable=SC2016
python "$name-old" --label traefik.enable=true --label 'traefik.http.routers.old.rule=Host(`old.test`)' --label traefik.http.routers.old.entrypoints=websecure \
  --label traefik.http.routers.old.tls.certresolver=letsencrypt --label traefik.http.services.old.loadbalancer.server.port=8000
# One without HTTPS in Dokploy, as behind a Cloudflare Tunnel.
# shellcheck disable=SC2016
python "$name-plain" --label traefik.enable=true --label 'traefik.http.routers.plain-web.rule=Host(`plain.test`)' --label traefik.http.routers.plain-web.entrypoints=web \
  --label traefik.http.services.plain-web.loadbalancer.server.port=8000 --label traefik.http.routers.plain-web.service=plain-web
python "$name-app-1"
plain() { PLAIN=1 python3 deploy/test/hold.py client plain.test "$plain_port" "$@"; }
client() { python3 deploy/test/hold.py client old.test "$port" "$@"; }
orders() { docker logs "$name-ca" 2>&1 | grep -c 'Issued certificate serial' || true; }
for _ in {1..60}; do if [[ $(orders) == 1 ]]; then break; fi; sleep 0.5; done
[[ $(orders) == 1 ]] || fail 'the test has no certificate'
running=$(docker exec "$name-traefik" traefik version | awk '$1 == "Version:" { print "v" $2 }')
echo "  Traefik $running"
[[ $running == "$version" ]] || fail "not Traefik $version"
sleep 3
certificate=$(client certificate)
# What tells why a certificate is another one, without any key.
about_certificate() {
  echo "--- wanted $certificate, got:"
  client certificate 2>&1 | tail -n 3 || true
  timeout 5 openssl s_client -connect "127.0.0.1:$port" -servername old.test < /dev/null 2>&1 | grep -aE '^(subject|issuer)|error|refused|CONNECTED' || true
  docker inspect -f 'Traefik: {{.State.Status}}, started {{.State.StartedAt}}, exit {{.State.ExitCode}}' "$name-traefik" || true
  docker port "$name-traefik" || true
  docker exec "$name-traefik" cat /acme.json 2>&1 | python3 -c 'import json, sys; print("stored:", [it["domain"] for it in json.load(sys.stdin)["letsencrypt"]["Certificates"] or []])' || true
  echo "ordered: $(orders)"
  docker logs --since "$1" "$name-traefik" 2>&1 | tail -n 40 || true
  docker logs --since "$1" "$name-ca" 2>&1 | tail -n 15 || true
}
asks() { docker exec "$name-$1" python -c "import urllib.request; print(urllib.request.urlopen('http://127.0.0.1:8000/count/kinds').read().decode())"; }
client kinds
[[ $(asks old) == 3 && $(asks app-1) == 0 ]] || fail 'the other product does not have its address'

for wrong in '' https://old.test old.test/path other.test; do
  holder "$wrong"
  sleep 3
  client kinds > /dev/null
  [[ $(asks app-1) == 0 ]] || fail "TRAEFIK_HOST='$wrong' takes the address"
done
check 'without TRAEFIK_HOST, or with a wrong one, the address stays where it is'

holder old.test
sleep 3
client kinds
[[ $(asks app-1) == 3 ]] || { docker logs "$name-traefik" 2>&1 | grep -a 'not found' | tail -n 3 || true; fail 'the address did not move'; }
[[ $(client certificate) == "$certificate" ]] || fail 'another certificate'
docker rm -f "$name-old" > /dev/null
sleep 3
[[ $(client certificate) == "$certificate" ]] || fail 'another certificate, after the other product is gone'
restarted=$(date +%s)
docker restart "$name-traefik" > /dev/null
# While it starts, Traefik can show its own certificate for a moment: 0.25 s, longer on a busy machine.
begin=$(date +%s%3N)
back=''
while (($(date +%s%3N) - begin < 30000)); do
  if [[ $(client certificate 2> /dev/null) == "$certificate" ]]; then back=$(($(date +%s%3N) - begin)); break; fi
  sleep 0.2
done
if [[ -n $back ]]; then
  echo "  the certificate was back $back ms after the restart of Traefik"
  sleep 5
  [[ $(client certificate 2> /dev/null) == "$certificate" ]] || back=''
fi
if [[ -n $back && $(orders) == 1 ]]; then check 'the address moves with its certificate, and none is ordered, also when the other product is gone and Traefik starts again'
else about_certificate "$restarted"; problem 'another certificate, or none, after Traefik was started again'; fi
ordered=$(orders)

# TRAEFIK_HTTP_ENTRYPOINT and CLIENT_IP_HEADER.
moved() { # who has to get three requests at plain.test
  local before
  before=$(asks "$1")
  plain kinds
  [[ $(asks "$1") == $((before + 3)) ]] || fail "plain.test is not at $1"
}
moved plain
holder plain.test
sleep 3
moved plain
tunnel=(TRAEFIK_HTTP_ENTRYPOINT=web CLIENT_IP_HEADER=CF-Connecting-IP)
holder plain.test "${tunnel[@]}"
sleep 3
moved app-1
plain head
(ulimit -n 20000; plain burst) & sender=$!
sleep 3
docker stop -t 0 "$name-app-1" > /dev/null
sleep 2
docker start "$name-app-1" > /dev/null
wait "$sender" || fail 'without TLS, requests are lost while the app is away'
sed -i 's/\(hold-each.inflightreq.amount\)=[0-9]*/\1=1/' "$work/labels"
grep -q 'hold-each.inflightreq.amount=1$' "$work/labels" || fail 'the limit for each visitor has another name'
start_holder
sleep 3
plain each
docker rm -f "$name-postgres-1" > /dev/null
sleep 3
moved plain
[[ $(orders) == "$ordered" ]] || problem "$(orders) certificates were ordered, $ordered before the part without HTTPS"
check 'an address without HTTPS moves with TRAEFIK_HTTP_ENTRYPOINT and back, without a redirect, is held too, and each visitor of a tunnel has a limit'
holder old.test
sleep 3

if client once; then check 'nothing is sent to the app twice'; else problem 'something is sent to the app twice, or not answered as it should be'; fi

docker stop -t 0 "$name-app-1" > /dev/null
if client away; then check 'a request waits about 10 s for the app, and no longer'; else problem 'a request waits too long for the app, or not long enough'; fi
docker start "$name-app-1" > /dev/null
sleep 2

# 1 s is an update. With a limit of 500 for one address, and work for the app with each refusal, up to 34 were
# lost in 4 s, refused each time, and in one of three runs none: so 4 s three times. 8 s is only measured.
for away in 1 4 4 4 8; do
  (ulimit -n 20000; client burst) & sender=$!
  sleep 3
  docker stop -t 0 "$name-app-1" > /dev/null
  sleep "$away"
  docker start "$name-app-1" > /dev/null
  echo "  the app was away for $away s"
  if wait "$sender"; then check "a server that sends 500 requests a second and tries again, with the app away for $away s, loses nothing"
  elif ((away == 8)); then echo '  only measured, and no failure: some are lost with the app away for 8 s'
  else problem "a server that sends 500 requests a second loses some of 5000 while the app is away for $away s"; fi
done

used() { docker stats --no-stream --format '{{.MemUsage}}' "$name-traefik" | cut -d/ -f1; }
echo "  memory of Traefik: $(used)"
attack() { # connections addresses [must]
  local place
  for ((place = 1; place <= $2; place++)); do
    docker run -d "${own[@]}" --memory 700m --ulimit nofile=20000:20000 --name "$name-attack-$1-$2-$place" --network "$name" -e "ADDRESS=$name-traefik" \
      -v "$PWD/deploy/test/hold.py:/hold.py:ro" mirror.gcr.io/library/python:3.13-alpine python /hold.py client old.test 443 slow "$1" > /dev/null || fail "no attacker"
  done
  sleep 8
  echo "  $1 slow connections from each of $2 addresses; memory of Traefik: $(used)"
  # Many addresses can use up what is there. Then this only measures.
  local code=0
  client normal ${3:+"$3"} || code=1
  for ((place = 1; place <= $2; place++)); do docker wait "$name-attack-$1-$2-$place" > /dev/null; docker logs "$name-attack-$1-$2-$place"; done
  return "$code"
}
few=yes
attack 750 1 must || few=no
attack 3000 1 must || few=no
attack 750 3 must || few=no
attack 1600 2 must || few=no
if [[ $few == yes ]]; then check 'a few addresses with many slow connections do not stop others'; else problem 'a few addresses with many slow connections stop others'; fi
attack 600 9
sleep 3
client normal must || problem 'after the slow connections, others are not served normally'
[[ $(docker inspect -f '{{.State.OOMKilled}} {{.RestartCount}}' "$name-traefik") == 'false 0' ]] || fail 'Traefik ended'
check 'Traefik survives many addresses with slow connections'
[[ $failed == 0 ]]
