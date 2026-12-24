#!/usr/bin/env bash
# Starts all attacks of a round, once, when the orchestrator says so. In Git Bash on the PC:
#   bash tests/attack/gate/start.sh <final commit> <folder for the logs> [one | two | rescue | join | guard | rest] [minutes of tests]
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
[[ ${3:-} == rest ]] || are_there "$old" analytics-amd64.tar.gz || { say "the old image is not in /home/dev/round/$old. Nothing was started"; exit 1; }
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
  if [[ ${3:-} != rest ]]; then
    bash tools/round take "$old" analytics-amd64.tar.gz
    mv round.tmp/analytics-amd64.tar.gz round.tmp/old-analytics-amd64.tar.gz
  fi
  bash tools/round take "$commit" "${files[@]}"
) < /dev/null
say "the files are there and checked, asking for VMs"

job() { # name lane:port
  local code=0
  MSYS_NO_PATHCONV=1 wsl -d rewrite -e dev boat-run --size default "$2" "$(cygpath -m "$source")" -- timeout "$((minutes + 3))m" bash "tests/attack/gate/$1.sh" "$minutes" < /dev/null > "$logs/$1.txt" 2>&1 || code=$?
  say "$1 has ended with $code, see $logs/$1.txt"
  return "$code"
}
pids=() code=0
if [[ ${3:-one} == one ]]; then job one aix:29300 & pids+=($!); fi
if [[ ${3:-two} == two ]]; then job two aiy:29400 & pids+=($!); fi
if [[ ${3:-} == rescue || ${3:-} == join || ${3:-} == guard ]]; then job "$3" aiy:29400 & pids+=($!); fi
if [[ ${3:-} == rest ]]; then job rest aix:29300 & pids+=($!); fi
for pid in "${pids[@]}"; do wait "$pid" || code=1; done
exit "$code"
