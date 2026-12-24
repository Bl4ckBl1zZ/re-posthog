# The first half of the attacks of a round, on a default VM: accounts, routes, flood, and bodies that were too much once.
# Together with two.sh each case runs once. start.sh gets the files and starts both. Usage: one.sh [minutes]
source tests/attack/gate/parts.sh "${1:-55}"
docker load -q < round.tmp/analytics-amd64.tar.gz
# 800 connections at once from one program.
ulimit -n 16384 || sudo prlimit --pid $$ --nofile=16384:16384
echo "open files: $(ulimit -n)"
part ROUTES 26 --image analytics:amd64 --only isolation,routes,flood
part "NEW CASES" 12 --image analytics:amd64 --quick --only cases/strangers,cases/trees
part CASES 20 --image analytics:amd64 --quick --only cases/dense,cases/turns,cases/rule-memory,cases/large-answers
exit "$code"
