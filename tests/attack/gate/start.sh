#!/usr/bin/env bash
# Starts all attacks of a round, once, when the orchestrator says so. In Git Bash on the PC:
#   bash tests/attack/gate/start.sh <final commit> <folder for the logs> [job] [minutes of tests] [lane:port]
# A job is a file of this folder: one, two, rescue, repeated and so on. Without a job: one and two.
# First it waits here for the files of `tools/round build`, since a VM that waits costs hours. Then one.sh and two.sh run
# at the same time, each on a default VM of its own. Everything is of that commit. Only
# the attacks are those beside this script, so that they can be cut or mended without a new build.
set -euo pipefail
minutes=${4:-55}
commit=$(git rev-parse --verify "$1^{commit}")
mkdir -p "$2"
logs=$(cd "$2" && pwd)
# This one leaves a server stuck, which the final build then has to rescue.
old=7b5c74cae4aab481c16e993bea90db801845c391
files=(loadgen loadcheck analytics-amd64.tar.gz)
say() { echo "$(date +%T) $*"; }
for file in one two net; do
  git cat-file -e "$commit:tests/attack/gate/$file.sh" 2> /dev/null || { say "$commit has no tests/attack/gate/$file.sh, so it lacks the attacks. Nothing was started"; exit 1; }
done

are_there() { # commit file...
  MSYS_NO_PATHCONV=1 wsl -d rewrite -e bash -c 'cd "/home/dev/round/$0" 2> /dev/null || exit 1
    for file in "$@"; do grep -qE " [ *]?$file\$" SHA256SUMS && [[ -s $file ]] || exit 1; done' "$@" < /dev/null
}
needs_old() { [[ ${1:-two} == two || $1 == rescue ]]; }
! needs_old "${3:-}" || are_there "$old" analytics-amd64.tar.gz || { say "the old image is not in /home/dev/round/$old. Nothing was started"; exit 1; }
say "waiting for the files of $commit"
until are_there "$commit" "${files[@]}"; do
  if ((SECONDS > 4 * 3600)); then say "no files after 4 hours. Nothing was started"; exit 1; fi
  sleep 20
done

attacks=$(cd "$(dirname "$0")/.." && pwd)
source=$(mktemp -d)/source
git worktree add -q --detach "$source" "$commit"
trap 'git worktree remove --force "$source"' EXIT
(
  cd "$source"
  rm -rf tests/attack
  cp -r "$attacks" tests/attack
  # Only the rescue needs it, and it takes minutes to send.
  if needs_old "${3:-}"; then
    bash tools/round take "$old" analytics-amd64.tar.gz
    mv round.tmp/analytics-amd64.tar.gz round.tmp/old-analytics-amd64.tar.gz
  fi
  bash tools/round take "$commit" "${files[@]}"
) < /dev/null
say "the files are there and checked, asking for VMs"

# In a session of its own inside the distribution, so that it goes on if this script or its window ends.
run_there='log=$(wslpath -u "$1") name=$2 lane=$3 source=$4 minutes=$5 inner=$6
  rm -f "$log.exit"
  setsid nohup bash -c "$inner" "$log" "$name" "$lane" "$source" "$minutes" > "$log" 2>&1 < /dev/null &
  sleep 1'
inner='code=0; dev boat-run --size default "$2" "$3" -- timeout "$(($4 + 3))m" bash "tests/attack/gate/$1.sh" "$4" || code=$?; echo "$code" > "$0.exit"'
job() { # name lane:port
  local code log
  log=$(cygpath -m "$logs/$1.txt")
  MSYS_NO_PATHCONV=1 wsl -d rewrite -e bash -c "$run_there" start "$log" "$1" "$2" "$(cygpath -m "$source")" "$minutes" "$inner" < /dev/null
  until [[ -s $logs/$1.txt.exit ]]; do
    sleep 5
    if ! MSYS_NO_PATHCONV=1 wsl -d rewrite -e pgrep -f "gate/$1.sh" > /dev/null < /dev/null; then
      sleep 5
      if [[ ! -s $logs/$1.txt.exit ]]; then say "$1 HAS VANISHED without an exit code"; return 1; fi
    fi
  done
  code=$(< "$logs/$1.txt.exit")
  say "$1 has ended with $code, see $logs/$1.txt"
  return "$code"
}
pids=() code=0
if [[ -n ${3:-} ]]; then job "$3" "${5:-aiy:29400}" & pids+=($!)
else
  job one aix:29300 & pids+=($!)
  job two aiy:29400 & pids+=($!)
fi
for pid in "${pids[@]}"; do wait "$pid" || code=1; done
exit "$code"
