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
