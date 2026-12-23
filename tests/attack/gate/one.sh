# The first half of the attacks of a round, on a default VM: accounts, routes, flood, and bodies that were too much once.
# Together with two.sh each case runs once. Before, in Git Bash on the PC, for both:
#   tools/round take 7b5c74cae4aab481c16e993bea90db801845c391 analytics-amd64.tar.gz
#   mv round.tmp/analytics-amd64.tar.gz round.tmp/old-analytics-amd64.tar.gz
#   tools/round take <final commit> loadgen loadcheck analytics-amd64.tar.gz
set -u
docker load -q < round.tmp/analytics-amd64.tar.gz
export BUILT=$PWD/round.tmp
# 800 connections at once from one program.
ulimit -n 16384 || sudo prlimit --pid $$ --nofile=16384:16384
echo "open files: $(ulimit -n)"
echo "== ROUTES"; timeout 28m bash tools/test/run attack --seed 1 --image analytics:amd64 --only isolation,routes,flood 2>&1 | stdbuf -oL cut -c1-900
echo "== CASES"; timeout 27m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/dense,cases/turns,cases/rule-memory,cases/large-answers,cases/trees,cases/strangers 2>&1 | stdbuf -oL cut -c1-900
