#!/usr/bin/env bash
# How long a restart and an update interrupt events, and what real SDKs lose: posthog-node,
# posthog-python and posthog-js send all the time, straight to the app and through each
# proxy. Usage: SDK_DIR=<tests/sdk with node_modules> PYTHON=<python with posthog> gap.sh <image>
source "$(dirname "$0")/lib.sh"
begin gap 22400
image=$1
export SDK_DIR=${SDK_DIR:-$ROOT/tests/sdk}
here=$ROOT/deploy/test/gap
proxies=() clients=()
stop_all() { if ((${#clients[@]})); then kill "${clients[@]}" 2> /dev/null; fi; if ((${#proxies[@]})); then docker rm -f "${proxies[@]}" > /dev/null; fi; }
trap 'code=$?; stop_all; (exit $code); end' EXIT
proxy() { # name image arguments...
  local name=$COMPOSE_PROJECT_NAME-$1 image=$2
  shift 2
  # shellcheck disable=SC2086
  docker run -d --name "$name" --label job=rewrite --label lane=pack --memory 200m ${NETWORK:---network host} \
    -v "$WORK:/work:ro" -v /var/run/docker.sock:/var/run/docker.sock:ro "mirror.gcr.io/library/$image" "$@" > /dev/null
  proxies+=("$name")
}
# As Dokploy sets it up: `traefik` has a route from the label of the app, `hold` the one of
# compose.yml for TRAEFIK_HOST, here without TLS. `gate` is the optional service.
name=$COMPOSE_PROJECT_NAME
# shellcheck disable=SC2016  # not for this shell
sed -i 's|^  app: { labels: \*labels, |  app: { labels: { <<: *labels, gap: "yes", traefik.enable: "true", traefik.http.services.bare.loadbalancer.server.port: "8000", traefik.http.routers.bare.rule: PathPrefix(`/`), traefik.http.routers.bare.entrypoints: bare }, |
  s|^  postgres: { labels: \*labels, |  postgres: { labels: { <<: *labels, gap: "yes", traefik.http.routers.'"$name-hold.tls: \"false\", traefik.http.routers.$name-events.tls: \"false\" }, |" "$DIR/compose.override.yml"
printf '%s\n' TRAEFIK_HOST=127.0.0.1 GATE_BIND=127.0.0.1:22407 > "$DIR/.env"
quietly analytics install --image "$image" --bind "127.0.0.1:$PORT" --url "$URL"
python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" signup
token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$WORK/session")

cat > "$WORK/Caddyfile" <<END
{
	admin off
	auto_https off
}
:22402 {
	reverse_proxy 127.0.0.1:$PORT
}
$(sed -n "/^    analytics.example.com {/,/^    }/s/^    //p" "$ROOT/docs/install.md" | sed "s/^analytics.example.com/:22403/; s/127.0.0.1:8000/127.0.0.1:$PORT/")
END
cat > "$WORK/nginx.conf" <<END
events {}
http {
  access_log off;
  server {
    listen 22404;
    client_max_body_size 64m;
    location / { proxy_pass http://127.0.0.1:$PORT; proxy_http_version 1.1; }
  }
}
END
proxy caddy caddy:2 caddy run --config /work/Caddyfile &
proxy nginx nginx:1.29-alpine nginx -c /work/nginx.conf -g 'daemon off;' &
# shellcheck disable=SC2016  # not for this shell
NETWORK="--network ${name}_web -p 127.0.0.1:22405:22405 -p 127.0.0.1:22406:22406" \
  proxy traefik traefik:v3.8.0 --providers.docker.exposedbydefault=false '--providers.docker.constraints=Label(`gap`,`yes`)' \
  --providers.docker.network="${COMPOSE_PROJECT_NAME}_web" --entrypoints.websecure.address=:22405 --entrypoints.bare.address=:22406 &
wait
proxies=("$COMPOSE_PROJECT_NAME-caddy" "$COMPOSE_PROJECT_NAME-nginx" "$COMPOSE_PROJECT_NAME-traefik")
ways=("direct=$URL" caddy=http://127.0.0.1:22402 caddy-hold=http://127.0.0.1:22403 nginx=http://127.0.0.1:22404 traefik=http://127.0.0.1:22406 traefik-hold=http://127.0.0.1:22405 gate=http://127.0.0.1:22407)
for way in "${ways[@]}"; do
  for _ in {1..60}; do if curl -fs "${way#*=}/_health" > /dev/null; then break; fi; sleep 0.5; done
  curl -fsS "${way#*=}/_health" > /dev/null || { docker logs --tail 5 "$COMPOSE_PROJECT_NAME-traefik"; fail "no way to the app: $way"; }
done

(exec node "$here/node.mjs" "$token" "$WORK/node" "${ways[@]}") & clients+=($!)
(exec "${PYTHON:-python3}" "$here/python.py" "$token" "$WORK/python" "${ways[@]}") & clients+=($!)
(exec node "$here/browser.mjs" "$token" "$WORK/js" 22409 "${ways[@]}") & clients+=($!)
(exec python3 "$here/probe.py" "$token" "$WORK/probe" "${ways[@]}") & clients+=($!)
now() { date +%s%3N; }
action() { # name command...
  local name=$1 start
  shift
  sleep 6
  start=$(now)
  quietly "$@"
  echo "$name $start $(now)" >> "$WORK/actions"
  sleep 14
}
sleep 4
gate=$(docker inspect -f '{{.State.StartedAt}}' "$(service gate)")
action restart docker restart "$(service app)"
printf 'FROM %s\nLABEL newer=1\n' "$image" | docker build -q --label job=rewrite --label lane=pack -t analytics:pack-gap - > /dev/null
action update analytics update analytics:pack-gap
kill "${clients[@]}"
wait "${clients[@]}" || true
clients=()
for _ in {1..30}; do
  ch -q "SELECT JSONExtractString(properties, 'way'), JSONExtractInt(properties, 'n'), uniqExact(uuid) FROM events FINAL WHERE event = 'gap' GROUP BY 1, 2" > "$WORK/stored"
  if [[ $(wc -l < "$WORK/stored") == "${last:-}" ]]; then break; fi
  last=$(wc -l < "$WORK/stored")
  sleep 3
done
[[ $(docker inspect -f '{{.State.StartedAt}}' "$(service gate)") == "$gate" ]] || fail 'the gate was started again'
docker stats --no-stream --format "memory of the gate: {{.MemUsage}}" "$(service gate)"
python3 "$here/report.py" "$WORK/actions" "$WORK/stored" "$WORK"/{node,python,js,probe}
docker rmi analytics:pack-gap > /dev/null 2>&1 || true
