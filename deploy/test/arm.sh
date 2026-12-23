#!/usr/bin/env bash
# The arm64 image and both databases on a whole arm64 machine with 4 GB, emulated by QEMU:
# install, load, crashes, a power cut, update, backup, loss of everything, restore. It shows that the
# program, the databases, the page size and the scripts work there. It cannot show speed, nor
# mistakes in the order of memory accesses that only a real ARM processor makes.
# Installs QEMU, so only on a VM that is thrown away. Needs 8 CPUs, 8 GB and about 45 minutes.
# Usage: arm.sh <file of docker save, gzip, with analytics:arm64>
set -Eeuo pipefail
trap 'echo "failed: line $LINENO: $BASH_COMMAND" >&2' ERR
[[ -n ${BOAT_VM:-}${THROW_AWAY:-} ]] || { echo "only on a VM that is thrown away: THROW_AWAY=1" >&2; exit 2; }
file=$(realpath "$1")
cd "$(dirname "$0")/../.."
work=$(mktemp -d) base=https://cloud-images.ubuntu.com/releases/noble/release name=ubuntu-24.04-server-cloudimg-arm64.img
end() { local code=$?; trap - EXIT; ((code == 0)) || tail -c 1500 "$work/console" 2> /dev/null || true; kill -9 "$(cat "$work/pid" 2> /dev/null)" 2> /dev/null || true; rm -rf "$work"; exit $code; }
trap end EXIT
say() { echo "$((SECONDS / 60)):$(printf %02d $((SECONDS % 60))) $*"; }
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends qemu-system-arm qemu-efi-aarch64 qemu-utils cloud-image-utils > /dev/null 2>&1
curl -fsS --retry 3 -o "$work/$name" "$base/$name"
sum=$(curl -fsS --retry 3 "$base/SHA256SUMS" | sed -n "s/ [ *]$name\$//p")
[[ -n $sum && $(sha256sum "$work/$name" | cut -d' ' -f1) == "$sum" ]] || { echo "the image of Ubuntu has another checksum" >&2; exit 1; }
qemu-img resize -q "$work/$name" 24G
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
cat > "$work/user" <<END
#cloud-config
ssh_authorized_keys: [ $(cat "$work/key.pub") ]
disable_root: false
package_update: false
END
echo 'instance-id: arm' > "$work/meta"
cloud-localds "$work/seed.img" "$work/user" "$work/meta"
cp /usr/share/AAVMF/AAVMF_CODE.fd "$work/code.fd"
cp /usr/share/AAVMF/AAVMF_VARS.fd "$work/vars.fd"
# The processor of the ARM servers of most providers.
boot() {
  qemu-system-aarch64 -M virt -cpu neoverse-n1 -accel tcg,thread=multi -smp "${GUEST_CPUS:-6}" -m 4G -display none -serial "file:$work/console" -daemonize -pidfile "$work/pid" \
    -drive "if=pflash,format=raw,readonly=on,file=$work/code.fd" -drive "if=pflash,format=raw,file=$work/vars.fd" \
    -drive "if=virtio,format=qcow2,file=$work/$name,cache=writeback,discard=unmap" -drive "if=virtio,format=raw,readonly=on,file=$work/seed.img" \
    -netdev user,id=n,hostfwd=tcp:127.0.0.1:2222-:22 -device virtio-net-pci,netdev=n,romfile= -device virtio-rng-pci
  for _ in {1..300}; do if inside true 2> /dev/null; then return; fi; sleep 2; done
  echo "the machine does not start" >&2
  return 1
}
inside() { ssh -p 2222 -i "$work/key" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=20 -o ServerAliveInterval=30 root@127.0.0.1 "$@"; }
boot
say "a machine: $(inside 'uname -mr; nproc; getconf PAGESIZE; free -m | sed -n 2p' | tr -s '\n ' ' ')"
inside 'cloud-init status --wait > /dev/null; mkdir -p /etc/docker && echo "{\"registry-mirrors\":[\"https://mirror.gcr.io\"]}" > /etc/docker/daemon.json
  apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends docker.io docker-buildx docker-compose-v2 > /tmp/apt 2>&1 || { tail -5 /tmp/apt; exit 1; }'
say "$(inside 'docker version -f "{{.Server.Version}} {{.Server.Arch}}"')"
inside 'gunzip | docker load -q' < "$file"
tar -cz deploy | inside 'mkdir -p /source && tar -xz -C /source'
# shellcheck disable=SC2016
sed -n 's/^ *image: \(postgres:.*\|clickhouse.*\)/\1/p' deploy/compose.yml | inside 'while read -r image; do docker pull -q "$image" < /dev/null; done'
say 'images are there'
inside 'bash /source/deploy/test/arm-inside.sh first'
kill -9 "$(cat "$work/pid")"
say 'the power is cut under load'
sleep 1
boot
say 'the machine is back'
inside 'bash /source/deploy/test/arm-inside.sh second'
say 'done'
