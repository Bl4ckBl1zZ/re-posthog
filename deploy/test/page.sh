#!/usr/bin/env bash
# Follows docs/install.md on an empty machine: every command and file is taken from the page
# as it is. The version of the page is made from this source, and Git and Docker find it
# there and not at GitHub. A machine in a container, privileged: only for development.
# Usage: page.sh <image>
set -Eeuo pipefail
cd "$(dirname "$0")/../.."
if [[ ${1:-} != inside ]]; then
  image=$1 name=pack-page-$$
  version=$(sed -n 's/^    git clone --branch \([^ ]*\) .*/\1/p' docs/install.md)
  work=$(mktemp -d)
  trap 'docker rm -fv "$name" > /dev/null 2>&1 || true; rm -rf "$work"' EXIT
  mkdir "$work/source"
  cp -r deploy docs "$work/source/"
  git -C "$work/source" init -q
  git -C "$work/source" add -A
  git -C "$work/source" -c user.name=t -c user.email=t@example.com commit -qm "$version"
  git -C "$work/source" tag "$version"
  docker build -q --label job=rewrite --label lane=pack -t analytics:page-machine - > /dev/null <<'END'
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends docker.io docker-compose-v2 ca-certificates curl git iproute2 iptables procps python3 openssl caddy nginx \
  && rm -rf /var/lib/apt/lists/*
END
  docker run -d --name "$name" --label job=rewrite --label lane=pack --privileged --memory 4g -v /var/lib/docker -v "$work/source:/source:ro" \
    -v "$PWD:/checkout:ro" analytics:page-machine bash -c '
      mkdir /sys/fs/cgroup/init
      until grep -q memory /sys/fs/cgroup/cgroup.subtree_control; do
        while read -r id; do echo "$id" > /sys/fs/cgroup/init/cgroup.procs || true; done < /sys/fs/cgroup/cgroup.procs
        sed "s/ / +/g; s/^/+/" < /sys/fs/cgroup/cgroup.controllers > /sys/fs/cgroup/cgroup.subtree_control || sleep 0.1
      done 2> /dev/null
      exec dockerd --registry-mirror https://mirror.gcr.io' > /dev/null
  for _ in {1..60}; do if docker exec "$name" docker info > /dev/null 2>&1; then break; fi; sleep 1; done
  docker save "$image" | docker exec -i "$name" docker load -q > /dev/null
  docker exec "$name" docker tag "$image" "ghcr.io/bl4ckbl1zz/re-posthog:$version"
  docker exec "$name" git config --system safe.directory '*'
  docker exec "$name" git config --system url.file:///source.insteadOf https://github.com/Bl4ckBl1zZ/re-posthog.git
  docker exec "$name" bash /checkout/deploy/test/page.sh inside
  exit
fi

trap 'echo "failed: line $LINENO: $BASH_COMMAND" >&2' ERR
page=/source/docs/install.md
check() { echo "ok: page: $1"; }
# The indented blocks of a section, one per call: block <heading without its number> <number>
block() {
  awk -v heading="## $1" -v wanted="$2" '
    /^##+ / { title = $0; sub(/^## [0-9]+\. /, "## ", title); inside = (title == heading) }
    inside && /^    / { if (!open) { n++; open = 1 } if (n == wanted) print substr($0, 5); next }
    inside && /^$/ && open { if (n == wanted) print ""; next }
    { open = 0 }
    END { if (n < wanted) { print "docs/install.md has no block " wanted " in: " heading > "/dev/stderr"; exit 1 } }' "$page"
}
block Install 1 > /tmp/install
cat /tmp/install
bash -e /tmp/install
check 'the commands of the first step'

echo '127.0.0.1 analytics.example.com' >> /etc/hosts
# Only this is not on the page: certificates of its own, since nobody can reach this machine.
{ printf '{\n\tlocal_certs\n\tskip_install_trust\n}\n'; block 'Reverse proxy' 1; } > /etc/caddy/Caddyfile
caddy start --config /etc/caddy/Caddyfile > /tmp/caddy 2>&1 || { cat /tmp/caddy; exit 1; }
for _ in {1..30}; do if curl -fks https://analytics.example.com/_ready > /dev/null; then break; fi; sleep 1; done
product() { INSECURE=1 python3 /checkout/deploy/test/real.py https://analytics.example.com /tmp/session "$@"; }
product signup
product load /tmp/sent 2
for _ in {1..60}; do if product check 2> /dev/null; then break; fi; sleep 1; done
product check
check 'sign-up, events and a query through the Caddy of the page'
caddy stop > /dev/null 2>&1

openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=analytics.example.com -keyout /tmp/key.pem -out /tmp/cert.pem 2> /dev/null
rm -f /etc/nginx/sites-enabled/default
{ echo 'server { listen 443 ssl; server_name analytics.example.com; ssl_certificate /tmp/cert.pem; ssl_certificate_key /tmp/key.pem;'
  block 'Reverse proxy' 2
  echo '}'; } > /etc/nginx/conf.d/analytics.conf
nginx
product check
check 'the same through the nginx of the page'

(cd /opt/analytics/deploy && ./analytics install --gate 127.0.0.1:8001) > /tmp/out || { cat /tmp/out; exit 1; }
sed -i 's/127.0.0.1:8000/127.0.0.1:8001/' /etc/nginx/conf.d/analytics.conf
nginx -s reload
sleep 1
product check
check 'the gate behind nginx'

block Backups 1 > /tmp/backups
mkdir -p /etc/cron.d
bash -e /tmp/backups
# As cron would run it, without the time and the user.
sed 's/^\([^ ]* \)\{5\}root //' /etc/cron.d/analytics > /tmp/job
env -i PATH=/usr/bin:/bin sh -e /tmp/job || { cat /var/log/analytics-backup.log; exit 1; }
/opt/analytics/deploy/analytics status
check 'the backup of the cron line'
echo "page: all passed in $SECONDS s"
