# The first half of the attacks of a round, on a default VM: accounts, routes, flood, and bodies that were too much once.
# Together with two.sh each case runs once. start.sh gets the files and starts both.
set -uo pipefail
code=0
docker load -q < round.tmp/analytics-amd64.tar.gz
export BUILT=$PWD/round.tmp
# 800 connections at once from one program.
ulimit -n 16384 || sudo prlimit --pid $$ --nofile=16384:16384
echo "open files: $(ulimit -n)"
echo "== ROUTES"; timeout 28m bash tools/test/run attack --seed 1 --image analytics:amd64 --only isolation,routes,flood 2>&1 | stdbuf -oL cut -c1-900 || code=1
echo "== CASES"; timeout 27m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/dense,cases/turns,cases/rule-memory,cases/large-answers,cases/trees,cases/strangers 2>&1 | stdbuf -oL cut -c1-900 || code=1
exit "$code"
