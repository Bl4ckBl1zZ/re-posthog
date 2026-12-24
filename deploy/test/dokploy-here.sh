#!/usr/bin/env bash
# dokploy.sh on a machine in a container: with a Docker, a network and ports of its own.
# Nothing of it is reachable from here, and nothing is left. The container is privileged,
# so only for a machine for development. Usage: [KEEP=1] dokploy-here.sh <image>.
# With SDK_DIR=<tests/sdk with node_modules>, posthog-node, posthog-python and posthog-js (in
# the Chromium of Playwright) send during the deployment too. KEEP: the container stays for a look at it: docker rm -fv pack-dokploy-...
set -euo pipefail
cd "$(dirname "$0")/../.."
name=pack-dokploy-$$
docker build -q --label job=rewrite --label lane=pack -t analytics:dokploy-machine - > /dev/null <<'END'
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends docker.io docker-buildx docker-compose-v2 ca-certificates curl git iproute2 iptables jq openssl procps python3 sudo ufw \
    libatomic1 libasound2t64 libatk-bridge2.0-0t64 libatk1.0-0t64 libatspi2.0-0t64 libcairo2 libcups2t64 libdbus-1-3 libdrm2 libgbm1 libglib2.0-0t64 libnspr4 libnss3 \
    libpango-1.0-0 libx11-6 libxcb1 libxcomposite1 libxdamage1 libxext6 libxfixes3 libxkbcommon0 libxrandr2 \
  && rm -rf /var/lib/apt/lists/*
END
if [[ -z ${KEEP:-} ]]; then trap 'docker rm -fv "$name" > /dev/null 2>&1 || true' EXIT; fi
sdk=()
if [[ -n ${SDK_DIR:-} ]]; then
  # Now, and not after minutes.
  if (cd "$SDK_DIR" && node -e 'require("playwright-core").chromium.launch().then((it) => it.close())') 2>&1 | grep "Executable doesn't exist"; then
    echo "first: node $SDK_DIR/node_modules/playwright-core/cli.js install chromium" >&2
    exit 1
  fi
  # The Python of the machine above.
  python=$(mktemp -d)
  uv pip install -q --python-version 3.12 --python-platform linux --target "$python" posthog==8.20.1
  chmod -R a+rX "$python"
  sdk=(-v "$(realpath "$SDK_DIR"):/sdk:ro" -v "$python:/python:ro" -v "$(readlink -f "$(command -v node)"):/usr/local/bin/node:ro"
    -v "${PLAYWRIGHT_BROWSERS_PATH:-$HOME/.cache/ms-playwright}:/browsers:ro")
fi
# The memory of a small server. Docker needs its processes in a cgroup below the first.
docker run -d --name "$name" --label job=rewrite --label lane=pack --privileged --memory 5g --tmpfs /run -v /var/lib/docker -v /etc/dokploy \
  -v "$PWD:/source:ro" "${sdk[@]}" analytics:dokploy-machine bash -c '
    mkdir /sys/fs/cgroup/init
    # Refused as long as a process is left in the first, and new ones can still appear.
    until grep -q memory /sys/fs/cgroup/cgroup.subtree_control; do
      while read -r id; do echo "$id" > /sys/fs/cgroup/init/cgroup.procs || true; done < /sys/fs/cgroup/cgroup.procs
      sed "s/ / +/g; s/^/+/" < /sys/fs/cgroup/cgroup.controllers > /sys/fs/cgroup/cgroup.subtree_control || sleep 0.1
    done 2> /dev/null
    # The installer refuses containers.
    rm -f /.dockerenv
    exec dockerd --registry-mirror https://mirror.gcr.io' > /dev/null
for _ in {1..60}; do if docker exec "$name" docker info > /dev/null 2>&1; then break; fi; sleep 1; done
docker exec "$name" docker info > /dev/null 2>&1 || { docker logs --tail 20 "$name"; exit 1; }
docker save "$1" | docker exec -i "$name" docker load -q
docker exec -e THROW_AWAY=1 -e FORM="${FORM:-compose}" -e PART="${PART:-}" -e TRAEFIK="${TRAEFIK:-}" "$name" bash /source/deploy/test/dokploy.sh "$1" || {
  docker exec "$name" bash -c 'docker service ls; docker ps -a --format "{{.Names}} {{.Status}}"; free -m | head -2' || true
  exit 1
}
