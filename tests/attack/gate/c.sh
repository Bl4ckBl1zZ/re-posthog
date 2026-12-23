set -u
docker load -q < round.tmp/analytics-amd64.tar.gz
export BUILT=$PWD/round.tmp
timeout 55m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/dense,cases/turns,cases/rule-memory,cases/large-answers 2>&1 | stdbuf -oL cut -c1-900
echo "== ONLY A MEASUREMENT"; timeout 12m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/opened 2>&1 | stdbuf -oL cut -c1-700 | grep --line-buffered "opened\|rror\|ended"
bash tests/attack/gate/net.sh
GUARD_NET=1 timeout 55m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/guard 2>&1 | stdbuf -oL cut -c1-900
