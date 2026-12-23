#!/usr/bin/env bash
# Turn a fresh Ubuntu 24.04 WSL distro into the build machine. Safe to re-run:
# what is installed at the pinned version is left alone.
#   wsl -d rewrite -u root -e bash tools/dev/provision.sh
set -euo pipefail
[[ $(id -u) == 0 ]] || { echo "run as root: wsl -d rewrite -u root -e bash tools/dev/provision.sh" >&2; exit 2; }
[[ ${WSL_DISTRO_NAME:-} == rewrite ]] || { echo "refusing: this is not the distro 'rewrite'" >&2; exit 2; }

RUST=1.100.1
RUSTUP=1.29.4
NODE=26.15.1
NODE_SHA=382e7f8a496c242fcfa2063d23d7904cb5b0629a6cb059e26548f047511e41ae
PNPM=12.30.1
PLAYWRIGHT=1.66.1
SCCACHE=0.22.0
SCCACHE_SHA=4b3f16ecc0fb2062961848ec79443fe1a925be80b9d1f9a6985a4fbd839e357c
NEXTEST=0.9.154
NEXTEST_SHA=4168dffaa1d41dd9490c7027e4f59fe654d0a139cebcc96bf418d42c7c4b0e31
SQLX=0.9.1
UV=0.14.0
UV_SHA=5ef099434875a9c9178db4c6d058b829f9b0619aaf9258ee38dec848acc216b9
BINFMT=tonistiigi/binfmt:qemu-v10.2.3-68@sha256:400a4873b838d1b89194d982c45e5fb3cda4593fbfd7e08a02e76b03b21166f0

export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l
here=$(dirname "$(readlink -f "$0")")
source "$here/provision-lib.sh"
not_applied=
busy() { [[ -n $(docker ps -q 2>/dev/null) ]] || sudo -u dev "$here/slot" --status | grep -q '  held '; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
step() { echo "== $*"; }
as_dev() { sudo -H -u dev env PATH=/home/dev/.cargo/bin:/usr/local/bin:/usr/bin:/bin "$@"; }
fetch() { # url sha256 file
  curl -fsSL --retry 3 -o "$3" "$1"
  echo "$2  $3" | sha256sum -c --quiet
}

step "distro settings and user dev"
put /etc/wsl.conf <<'END'
[boot]
systemd=true

[user]
default=dev

[interop]
appendWindowsPath=false
END
id dev >/dev/null 2>&1 || useradd -m -s /bin/bash dev
echo 'dev ALL=(ALL) NOPASSWD:ALL' >/etc/sudoers.d/dev
chmod 440 /etc/sudoers.d/dev
install -d -o dev -g dev /home/dev/lanes /home/dev/state /home/dev/.cache /home/dev/.cache/sccache
# The VMs made by boat-run and their hours. Only on a new machine: if the file is
# lost later, someone has to look up what was used.
if [[ ! -e /home/dev/state/boat ]]; then
  install -d -o dev -g dev /home/dev/state/boat
  install -o dev -g dev -m 644 /dev/null /home/dev/state/boat/vms-v2
fi

# All WSL distros share one network. Another distro's Docker owns docker0 and
# the DOCKER firewall chains, so ours gets its own bridge and address range and
# leaves the firewall alone; rewrite-net adds the few rules it needs. It must
# exist before the docker packages start the daemon.
step "docker network, separate from other distros"
put /usr/local/sbin/rewrite-net 755 <"$here/rewrite-net"
put /etc/systemd/system/rewrite-net.service <<'END'
[Unit]
Description=Bridge and firewall rules for the rewrite Docker
Before=docker.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/local/sbin/rewrite-net
[Install]
WantedBy=multi-user.target
END
mkdir -p /etc/docker /etc/systemd/system/docker.service.d
put /etc/systemd/system/docker.service.d/rewrite.conf <<'END'
[Unit]
Requires=rewrite-net.service
After=rewrite-net.service
END
put /etc/docker/daemon.json <<'END'
{
  "bridge": "rwdocker0",
  "iptables": false,
  "ip6tables": false,
  "default-address-pools": [{ "base": "10.210.0.0/16", "size": 24 }],
  "log-driver": "json-file",
  "log-opts": { "max-size": "10m", "max-file": "3" }
}
END

step "apt packages"
apt-get update -qq
apt-get install -y -qq --no-upgrade ca-certificates curl iptables >/dev/null
install -d /etc/apt/keyrings
[[ -s /etc/apt/keyrings/docker.asc ]] || curl -fsSL https://download.docker.com/linux/ubuntu/gpg -o /etc/apt/keyrings/docker.asc
chmod a+r /etc/apt/keyrings/docker.asc
echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/ubuntu noble stable" >/etc/apt/sources.list.d/docker.list
systemctl daemon-reload
systemctl enable -q --now rewrite-net.service
/usr/local/sbin/rewrite-net   # the unit may be active since an older version
apt-get update -qq
apt-get install -y -qq --no-upgrade \
  docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin \
  build-essential pkg-config libssl-dev clang lld mold cmake protobuf-compiler \
  jq rsync git python3 python3-venv xz-utils unzip shellcheck faketime >/dev/null
usermod -aG docker dev
systemctl enable -q docker
apply docker /etc/docker/daemon.json

# Not the Ubuntu binfmt packages: binfmt is shared by all distros too, and those
# rewrite the whole table. This only adds arm64, for every distro.
step "arm64 emulation"
put /etc/systemd/system/rewrite-binfmt.service <<END
[Unit]
Description=Register arm64 emulation
Requires=docker.service
After=docker.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/bin/docker run --rm --privileged --memory 256m --label job=rewrite $BINFMT --install arm64
[Install]
WantedBy=multi-user.target
END
systemctl daemon-reload
systemctl enable -q rewrite-binfmt.service
apply rewrite-binfmt.service /etc/systemd/system/rewrite-binfmt.service

step "node, pnpm, playwright"
if [[ $(node -v 2>/dev/null) != "v$NODE" ]]; then
  fetch "https://nodejs.org/dist/v$NODE/node-v$NODE-linux-x64.tar.xz" "$NODE_SHA" "$tmp/node.tar.xz"
  tar -xJf "$tmp/node.tar.xz" -C /usr/local --strip-components=1 --exclude='*.md' --exclude=LICENSE
fi
[[ $(pnpm -v 2>/dev/null) == "$PNPM" ]] || npm install -g --silent "pnpm@$PNPM"
[[ $(playwright --version 2>/dev/null) == "Version $PLAYWRIGHT" ]] || npm install -g --silent "playwright@$PLAYWRIGHT"
playwright install-deps chromium >/dev/null
as_dev playwright install chromium >/dev/null

step "sccache, nextest, uv"
if [[ $(sccache --version 2>/dev/null) != "sccache $SCCACHE" ]]; then
  name=sccache-v$SCCACHE-x86_64-unknown-linux-musl
  fetch "https://github.com/mozilla/sccache/releases/download/v$SCCACHE/$name.tar.gz" "$SCCACHE_SHA" "$tmp/sccache.tgz"
  tar -xzf "$tmp/sccache.tgz" -C "$tmp"
  install "$tmp/$name/sccache" /usr/local/bin/
fi
if [[ $(cargo-nextest nextest --version 2>/dev/null | head -1) != "cargo-nextest $NEXTEST"* ]]; then
  fetch "https://github.com/nextest-rs/nextest/releases/download/cargo-nextest-$NEXTEST/cargo-nextest-$NEXTEST-x86_64-unknown-linux-gnu.tar.gz" "$NEXTEST_SHA" "$tmp/nextest.tgz"
  tar -xzf "$tmp/nextest.tgz" -C /usr/local/bin cargo-nextest
fi
if [[ $(uv --version 2>/dev/null) != "uv $UV"* ]]; then
  fetch "https://github.com/astral-sh/uv/releases/download/$UV/uv-x86_64-unknown-linux-gnu.tar.gz" "$UV_SHA" "$tmp/uv.tgz"
  tar -xzf "$tmp/uv.tgz" -C /usr/local/bin --strip-components=1
fi

# One cache server for all lanes. As a service it belongs to no lane or slot. It
# starts the compilers itself, so it needs the low priority too.
step "sccache service"
put /etc/systemd/system/rewrite-sccache.service <<'END'
[Unit]
Description=Shared sccache server
[Service]
User=dev
RuntimeDirectory=rewrite-sccache
Environment=SCCACHE_SERVER_UDS=/run/rewrite-sccache/server.sock
Environment=SCCACHE_DIR=/home/dev/.cache/sccache
Environment=SCCACHE_CACHE_SIZE=40G
Environment=SCCACHE_IDLE_TIMEOUT=0
Environment=SCCACHE_START_SERVER=1
Environment=SCCACHE_NO_DAEMON=1
Environment=PATH=/home/dev/.cargo/bin:/usr/local/bin:/usr/bin:/bin
ExecStart=/usr/local/bin/sccache
Restart=always
Nice=10
IOSchedulingClass=best-effort
IOSchedulingPriority=7
[Install]
WantedBy=multi-user.target
END
systemctl daemon-reload
systemctl enable -q rewrite-sccache
apply rewrite-sccache /etc/systemd/system/rewrite-sccache.service

step "rust"
if [[ ! -x /home/dev/.cargo/bin/rustup ]]; then
  url=https://static.rust-lang.org/rustup/archive/$RUSTUP/x86_64-unknown-linux-gnu/rustup-init
  curl -fsSL -o "$tmp/rustup-init" "$url"
  (cd "$tmp" && curl -fsSL "$url.sha256" | sed 's# .*# rustup-init#' | sha256sum -c --quiet)
  chmod 755 "$tmp" "$tmp/rustup-init"
  as_dev "$tmp/rustup-init" -y --quiet --profile minimal --default-toolchain none
fi
as_dev rustup set auto-self-update disable 2>/dev/null
if ! as_dev rustup toolchain list | grep -q "^$RUST-"; then
  as_dev rustup toolchain install "$RUST" --profile minimal -c clippy -c rustfmt --no-self-update
fi
as_dev rustup default "$RUST" 2>/dev/null
if [[ $(as_dev sqlx --version 2>/dev/null) != "sqlx-cli $SQLX" ]]; then
  as_dev env CARGO_BUILD_JOBS=7 nice -n 10 cargo install --quiet --locked "sqlx-cli@$SQLX" \
    --no-default-features --features postgres,rustls
fi

step "tools/dev -> /opt/rewrite/dev, command: dev"
# Every version stays in its own directory, so running scripts are never changed.
# Switching the link is one step.
if ! diff -rq "$here" /opt/rewrite/dev/ >/dev/null 2>&1; then
  release=/opt/rewrite/releases/$(date +%Y%m%d-%H%M%S)-$$
  mkdir -p /opt/rewrite/releases
  rsync -r --chmod=D755,F755 "$here/" "$release/"
  ln -s "$release" "$release.link"
  if [[ -d /opt/rewrite/dev && ! -L /opt/rewrite/dev ]]; then mv /opt/rewrite/dev /opt/rewrite/releases/first; fi
  mv -T "$release.link" /opt/rewrite/dev
fi
ln -sf /opt/rewrite/dev/dev /usr/local/bin/dev
# Interactive shells: the same PATH as the scripts, without Windows programs.
echo 'export PATH=/home/dev/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin' \
  >/etc/profile.d/rewrite.sh

step "installed"
# shellcheck disable=SC2016  # expanded by the inner shell
as_dev bash -c '
  docker --version; docker compose version; docker buildx version; containerd --version
  rustc --version; cargo clippy --version; rustfmt --version; sccache --version
  cargo nextest --version | head -1; sqlx --version; mold --version; ld.lld --version
  echo "node $(node -v)"; echo "pnpm $(pnpm -v)"; echo "playwright $(playwright --version)"
  ls ~/.cache/ms-playwright; protoc --version; clang --version | head -1
  cmake --version | head -1; jq --version; rsync --version | head -1
  python3 --version; uv --version; shellcheck --version | sed -n 2p'
if [[ -n $not_applied ]]; then exit 3; fi
