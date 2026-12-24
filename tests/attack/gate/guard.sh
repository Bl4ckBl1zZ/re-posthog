# Only the requests that the server sends. It changes the machine, so only on a VM. Usage: guard.sh [minutes]
source tests/attack/gate/parts.sh "${1:-5}"
docker load -q < round.tmp/analytics-amd64.tar.gz
bash tests/attack/gate/net.sh
GUARD_NET=1 part GUARD 5 --image analytics:amd64 --quick --only cases/guard
exit "$code"
