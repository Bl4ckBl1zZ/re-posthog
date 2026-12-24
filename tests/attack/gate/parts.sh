# For one.sh and two.sh: parts one after the other until the minutes of the job are over, the most important ones first.
# Usage: source parts.sh <minutes>. Then `part <name> <most minutes> <arguments of the attacks>`.
set -uo pipefail
code=0
export BUILT=$PWD/round.tmp
end=$((SECONDS + $1 * 60))
part() {
  local name=$1 most=$(($2 * 60)) left=$((end - SECONDS)) result=0
  shift 2
  # Less is not enough to start the server and learn something.
  if ((left < 150)); then echo "== $name: NOT RUN, no time left"; code=1; return; fi
  echo "== $name, $(date +%T), at most $((left < most ? left : most)) s"
  timeout $((left < most ? left : most)) bash tools/test/run attack --seed 1 "$@" 2>&1 | stdbuf -oL cut -c1-900 || result=$?
  echo "== $name ended with $result (124 is the time limit), $(date +%T)"
  ((result == 0)) || code=1
}
