set -u
docker load -q < round.tmp/analytics-amd64.tar.gz
export BUILT=$PWD/round.tmp
# 800 connections at once from one program.
ulimit -n 16384 || sudo prlimit --pid $$ --nofile=16384:16384
echo "open files: $(ulimit -n)"
timeout 40m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/strangers,cases/trees,cases/turns,cases/rule-memory,cases/large-answers 2>&1 | stdbuf -oL cut -c1-900
