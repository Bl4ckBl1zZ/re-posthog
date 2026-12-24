# shellcheck shell=bash
# shellcheck disable=SC2154  # from dokploy.sh, which reads this with PART=tunnel
# As on a server behind a Cloudflare Tunnel: the domains in Dokploy have no HTTPS, and everything comes to
# port 80 of Traefik from one container in its network. A small nginx stands in for `cloudflared`; what
# Cloudflare itself does, also with its DNS records, is not in here.
printf '127.0.0.1 %s\n' analytics.test old.test >> /etc/hosts
visitor=198.51.100.7
config="server { listen 8090; client_max_body_size 0; location / { proxy_pass http://dokploy-traefik:80; proxy_http_version 1.1;
  proxy_set_header Host \$host; proxy_set_header CF-Connecting-IP $visitor; proxy_set_header X-Forwarded-For $visitor; proxy_set_header X-Forwarded-Proto https; } }"
docker run -d --memory 100m --name test-tunnel --network dokploy-network -p 127.0.0.1:8090:8090 -e "CONFIG=$config" mirror.gcr.io/library/nginx:1.29-alpine \
  sh -c 'printenv CONFIG > /etc/nginx/conf.d/default.conf && exec nginx -g "daemon off;"' > /dev/null
who() { curl -s -o /dev/null -w '%{http_code} %header{x-who}' "http://$1:8090/_health" || true; }
wait_for() { # host answer
  for _ in {1..60}; do if [[ $(who "$1") == "$2" ]]; then return; fi; sleep 0.5; done
  fail "$1 answers '$(who "$1")', not '$2'"
}
setting() { sed -i "/^$1=/d" "$work/env"; echo "$1=$2" >> "$work/env"; }
redeploy() { client deploy analytics v1 "$work/env" > /dev/null; }

wait_for analytics.test '200 '
[[ $(site -o /dev/null -w '%{http_code}' http://analytics.test/_health) == 200 ]] || fail 'HTTP is redirected, although the domain has no HTTPS'
python3 - "$app" 3< <(traefik routers) <<'P' || fail 'Traefik has other ways'
import json, os, sys
routers = [it for it in json.load(os.fdopen(3)) if "analytics.test" in it["rule"]]
routers.sort(key=lambda it: -it.get("priority", 0))
for it in routers: print(" ", it["name"], it["status"], it["entryPoints"], it.get("priority"), it.get("tls"), it.get("middlewares"))
first, second = routers
assert first["name"] == f"{sys.argv[1]}-hold@docker" and first.get("priority") == 1000 > second.get("priority", 0)
for it in routers: assert it["status"] == "enabled" and it["entryPoints"] == ["web"] and not it.get("tls")
assert not second.get("middlewares")
P
python3 - "$app" 3< <(traefik middlewares) <<'P' || fail 'Traefik does not count the waiting requests of each visitor'
import json, os, sys
found = {it["name"]: it for it in json.load(os.fdopen(3))}[f"{sys.argv[1]}-hold-each@docker"]
print(" ", found["status"], found["inFlightReq"])
assert found["status"] == "enabled" and found["inFlightReq"]["sourceCriterion"] == {"requestHeaderName": "CF-Connecting-IP"}
P
check 'without HTTPS, both ways are at the entrypoint web, first the one that holds requests, and nothing is redirected'

ORIGIN=https://analytics.test python3 "$ROOT/deploy/test/real.py" http://analytics.test:8090 "$work/session" signup
token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$work/session")
stored() { docker exec "$app-clickhouse-1" clickhouse-client -d analytics -q "$1"; }
address_of() { # event curl...
  local event=$1 found
  shift
  "$@" -fsS -o /dev/null -H 'content-type: application/json' -d "{\"api_key\":\"$token\",\"event\":\"$event\",\"distinct_id\":\"$event\"}"
  for _ in {1..60}; do
    found=$(stored "SELECT JSONExtractString(properties, '\$ip') FROM events WHERE event = '$event'")
    if [[ -n $found ]]; then break; fi
    sleep 1
  done
  echo "$found"
}
got=$(address_of by-tunnel curl http://analytics.test:8090/e/)
[[ $got == "$visitor" ]] || fail "through the tunnel, an event has the address '$got'"
# Somebody on the internet who knows the address of the server, and makes up the header.
ip netns add outside
ip link add outside0 type veth peer name eth0 netns outside
ip addr add 203.0.113.1/30 dev outside0
ip link set outside0 up
ip -n outside addr add 203.0.113.2/30 dev eth0
ip -n outside link set eth0 up
ip -n outside route add default via 203.0.113.1
got=$(address_of around-it ip netns exec outside curl --resolve analytics.test:80:203.0.113.1 -H 'CF-Connecting-IP: 192.0.2.66' http://analytics.test/e/)
[[ $got == 203.0.113.2 ]] || fail "around the tunnel, an event has the address '$got'"
check 'events have the address of the visitor, and who goes around the tunnel cannot make one up'

client old old.test
wait_for old.test '200 old'
python3 "$ROOT/deploy/test/gap/probe.py" "$token" "$work/probe" tunnel=http://old.test:8090 & probe=$!
to_new() { setting TRAEFIK_HOST old.test; setting PUBLIC_URL https://old.test; redeploy; wait_for old.test '200 '; }
to_old() { setting TRAEFIK_HOST analytics.test; setting PUBLIC_URL https://analytics.test; redeploy; wait_for old.test '200 old'; }
sleep 2
to_new
sleep 3
docker restart "$app-app-1" > /dev/null
sleep 3
docker stop "$app-app-1" > /dev/null
sleep 4
docker start "$app-app-1" > /dev/null
wait_for old.test '200 '
sleep 3
env_file "$newer"
setting TRAEFIK_HOST old.test
setting PUBLIC_URL https://old.test
client deploy analytics v2 "$work/env" > /dev/null
[[ $(docker inspect -f '{{.Config.Image}}' "$app-app-1") == "$newer" ]] || fail 'not the new image'
wait_for old.test '200 '
sleep 3
to_old
sleep 5
kill "$probe"
wait "$probe" || true
awk '{ n[$4]++; if ($5 > slowest) slowest = $5 } END { for (kind in n) printf "  %d x %s\n", n[kind], kind; printf "  the slowest took %.1f s\n", slowest / 1000 }' "$work/probe"
if awk '$4 !~ /^200/' "$work/probe" | sort -k3 -n | head -5 | grep .; then fail 'requests failed'; fi
[[ $(awk '$4 == 200' "$work/probe" | wc -l) -gt 100 && $(awk '$4 == "200-old"' "$work/probe" | wc -l) -gt 50 ]] || fail 'not both products got requests'
check "without HTTPS, an address goes to this product and back, with a restart, 4 s without the app and a new version, without a failed request, in $SECONDS s"
