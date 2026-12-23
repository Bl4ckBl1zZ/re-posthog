#!/usr/bin/env bash
# Runs a command as root in a whole x86 machine of its own (Ubuntu 24.04 with Docker, QEMU with KVM), which is thrown away at the
# end. For tests that write to /etc, fill disks or need ports, on a machine for development without a VM of a provider.
# Usage: machine.sh prepare        once: makes the disk, with Docker and both databases, in the volume pack-machine
#        [CPUS=2] [MEMORY=4] [DISK=<at least 40>] machine.sh run <folder> <command>
# The folder is copied to /source, where the command runs with BOAT_VM=1 and THROW_AWAY=1. If it leaves files in
# /source/out.tmp, they are copied to out.tmp of the folder. Several can run at the same time. Nothing of the machine can be
# reached from here. It takes MEMORY and about 0.5 GB more.
set -Eeuo pipefail
trap 'echo "failed: line $LINENO: $BASH_COMMAND" >&2' ERR
here=$(cd "$(dirname "$0")" && pwd)
label=(--label job=rewrite --label lane=pack)

if [[ ${1:-} == inside ]]; then
  shift
  base=https://cloud-images.ubuntu.com/releases/noble/release name=ubuntu-24.04-server-cloudimg-amd64.img
  boot() { # disk
    # shellcheck disable=SC2153  # from the environment
    # cache=none: the disk must not fill the memory of this computer.
    qemu-system-x86_64 -M q35 -cpu host -accel kvm -smp "$CPUS" -m "${MEMORY}G" -display none -serial file:/tmp/console -daemonize -pidfile /tmp/pid \
      -drive "if=virtio,format=qcow2,file=$1,cache=none,discard=unmap" -drive if=virtio,format=raw,readonly=on,file=/base/seed.img \
      -netdev user,id=n,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=n,romfile= -device virtio-rng-pci
    for _ in {1..90}; do if guest true 2> /dev/null; then return; fi; sleep 1; done
    tail -c 1500 /tmp/console >&2
    echo 'the machine does not start' >&2
    return 1
  }
  guest() { ssh -p 2222 -i /base/key -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=5 -o ServerAliveInterval=30 root@127.0.0.1 "$@"; }
  if [[ $1 == prepare ]]; then
    cd /base
    rm -f ./*
    curl -fsS --retry 3 -o new.qcow2 "$base/$name"
    sum=$(curl -fsS --retry 3 "$base/SHA256SUMS" | sed -n "s/ [ *]$name\$//p")
    [[ -n $sum && $(sha256sum new.qcow2 | cut -d' ' -f1) == "$sum" ]] || { echo 'the image of Ubuntu has another checksum' >&2; exit 1; }
    qemu-img resize -q new.qcow2 40G
    ssh-keygen -q -t ed25519 -N '' -f key
    printf '#cloud-config\nssh_authorized_keys: [ %s ]\ndisable_root: false\npackage_update: false\n' "$(< key.pub)" > /tmp/user
    echo 'instance-id: machine' > /tmp/meta
    cloud-localds seed.img /tmp/user /tmp/meta
    boot new.qcow2
    # shellcheck disable=SC2016
    guest 'set -e; cloud-init status --wait > /dev/null; mkdir -p /etc/docker; echo "{\"registry-mirrors\":[\"https://mirror.gcr.io\"]}" > /etc/docker/daemon.json
      apt-get update -qq; export DEBIAN_FRONTEND=noninteractive
      apt-get install -y -qq --no-install-recommends docker.io docker-buildx docker-compose-v2 git python3 curl openssl jq ufw > /tmp/apt 2>&1 || { tail -5 /tmp/apt; exit 1; }
      # Its own updates would take the lock of apt, and time, in the middle of a test.
      systemctl disable -q --now unattended-upgrades apt-daily.timer apt-daily-upgrade.timer 2> /dev/null || true
      docker version -f "Docker {{.Server.Version}}"'
    # shellcheck disable=SC2016
    sed -n 's/^ *image: \(postgres:.*\|clickhouse.*\)/\1/p' /compose.yml | guest 'while read -r image; do docker pull -q "$image" < /dev/null; done; sync; systemctl poweroff' || true
    # QEMU removes the file when it ends.
    for _ in {1..60}; do if [[ ! -e /tmp/pid ]]; then break; fi; sleep 1; done
    if [[ -e /tmp/pid ]]; then echo 'the machine does not turn off' >&2; exit 1; fi
    mv new.qcow2 base.qcow2
    exit
  fi
  qemu-img create -q -f qcow2 -b /base/base.qcow2 -F qcow2 /tmp/disk.qcow2 "${DISK}G"
  boot /tmp/disk.qcow2
  guest 'cloud-init status --wait > /dev/null; until docker info > /dev/null 2>&1; do sleep 0.5; done; mkdir /source'
  tar -C /folder --exclude=./out.tmp --exclude=./.git -c . | guest 'tar -x --no-same-owner -C /source'
  echo "the machine runs after $SECONDS s: $CPUS CPUs, $(guest 'free -m' | awk '/^Mem/ { print $2 }') MB" >&2
  code=0
  # shellcheck disable=SC2029
  guest "cd /source && export HOME=/root BOAT_VM=1 THROW_AWAY=1 && $1" < /dev/null || code=$?
  if guest 'test -d /source/out.tmp' 2> /dev/null; then guest 'tar -C /source/out.tmp -c .' | tar -x --no-same-owner -C /out && chown -R "$OWNER" /out; fi
  exit "$code"
fi

[[ -c /dev/kvm ]] || { echo 'this computer has no /dev/kvm' >&2; exit 2; }
command=${1:-}
docker build -q "${label[@]}" -t analytics:pack-qemu - > /dev/null <<'END'
FROM ubuntu:24.04
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates cloud-image-utils curl openssh-client qemu-system-x86 qemu-utils && rm -rf /var/lib/apt/lists/*
END
name=pack-machine-$$
run() { # access memory options and command
  local access=$1 memory=$2
  shift 2
  trap 'docker rm -fv "$name" > /dev/null 2>&1 || true' EXIT
  trap 'exit 130' INT TERM
  docker run --rm --init --name "$name" "${label[@]}" --device /dev/kvm --memory "${memory}m" --cpu-shares 512 \
    -v "pack-machine:/base:$access" -v "$here:/tests:ro" -e CPUS="${CPUS:-2}" -e MEMORY="${MEMORY:-4}" -e DISK="${DISK:-40}" -e OWNER="$(id -u):$(id -g)" "$@"
}
case $command in
  prepare)
    docker volume create "${label[@]}" pack-machine > /dev/null
    run rw 5000 -v "$here/../compose.yml:/compose.yml:ro" analytics:pack-qemu bash /tests/machine.sh inside prepare ;;
  run)
    [[ -d ${2:-} && -n ${3:-} ]] || { sed -n '4,9p' "$0"; exit 2; }
    folder=$(realpath "$2")
    mkdir -p "$folder/out.tmp"
    run ro $((${MEMORY:-4} * 1024 + 800)) -v "$folder:/folder:ro" -v "$folder/out.tmp:/out" analytics:pack-qemu bash /tests/machine.sh inside "$3" ;;
  *) sed -n '2,9p' "$0"; exit 2 ;;
esac
