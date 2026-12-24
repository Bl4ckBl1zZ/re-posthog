# One request again. Usage: join.sh [minutes]
source tests/attack/gate/parts.sh "${1:-5}"
docker load -q < round.tmp/analytics-amd64.tar.gz
part "A LARGE JOIN" 5 --image analytics:amd64 --quick --only cases/join
exit "$code"
