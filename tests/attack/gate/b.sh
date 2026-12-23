set -u
docker load -q < round.tmp/analytics-amd64.tar.gz
export BUILT=$PWD/round.tmp
echo "== REPEATED"; timeout 28m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/repeated 2>&1 | stdbuf -oL cut -c1-700
