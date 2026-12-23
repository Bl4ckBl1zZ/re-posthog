set -u
docker load -q < round.tmp/analytics-amd64.tar.gz
export BUILT=$PWD/round.tmp

timeout 55m bash tools/test/run attack --seed 1 --image analytics:amd64 --only isolation,routes,flood 2>&1 | stdbuf -oL cut -c1-900
