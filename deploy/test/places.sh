#!/usr/bin/env bash
# A fresh install knows countries and cities. A file of the operator wins, and a broken one is
# told. Usage: places.sh <image>. With an image for the other platform, the program runs under
# qemu, and the databases do not.
source "$(dirname "$0")/lib.sh"
begin places 22490
quietly analytics install --image "$1" --bind "127.0.0.1:$PORT" --url "$URL"
echo "installed: $(docker image inspect -f '{{.Architecture}}' "$1")"
python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" signup
token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$WORK/session")
# One proxy is trusted, so the last address is the one of the client.
place() { # address -> country and city
  local id
  id=$(cat /proc/sys/kernel/random/uuid)
  curl -fsS -o /dev/null -H "x-forwarded-for: $1" -H 'content-type: application/json' "$URL/batch/" \
    -d "{\"api_key\":\"$token\",\"batch\":[{\"event\":\"place\",\"distinct_id\":\"$id\",\"uuid\":\"$id\"${2:-}}]}"
  for _ in {1..60}; do
    if [[ $(ch -q "SELECT count() FROM events WHERE uuid = '$id'") == 1 ]]; then break; fi
    sleep 0.5
  done
  ch -q "SELECT JSONExtractString(properties, '\$geoip_country_code') || ' ' || JSONExtractString(properties, '\$geoip_city_name') FROM events WHERE uuid = '$id'"
}
is() { [[ $2 == "$3" ]] || fail "$1: '$2', not '$3'"; }
memory() { docker exec "$(service postgres)" true; awk '/^Rss(Anon|File)/ { printf "%s %d MB  ", $1, $2 / 1024 }' "/proc/$(docker inspect -f '{{.State.Pid}}' "$(service app)")/status"; docker stats --no-stream --format '{{.MemUsage}}' "$(service app)"; }
is 'an address of Google' "$(place 8.8.8.8)" 'US Mountain View'
is 'an address in London' "$(place 81.2.69.142)" 'GB London'
is 'IPv6' "$(place 2001:4860:4860::8888 | cut -d' ' -f1)" CA
is 'an address at home' "$(place 192.168.1.5)" ' '
# shellcheck disable=SC2016  # the name of a property
is 'an event that wants none' "$(place 8.8.8.8 ',"properties":{"$geoip_disable":true}')" ' '
check "a fresh install knows countries and cities; memory: $(memory)"
if docker logs "$(service app)" 2>&1 | grep -E 'no country|GeoIP|GEOIP'; then fail 'it warns'; fi

in_data 'echo broken > /data/own.mmdb; chmod 644 /data/own.mmdb'
echo GEOIP_DATABASE=/data/own.mmdb >> "$DIR/.env"
quietly analytics install
docker logs "$(service app)" 2>&1 | grep -q 'GEOIP_DATABASE.*The built-in one is used instead' || fail 'a broken file is not told'
is 'with a broken file' "$(place 81.2.69.142)" 'GB London'
check 'a broken file of the operator is told, and the built-in one is used'
