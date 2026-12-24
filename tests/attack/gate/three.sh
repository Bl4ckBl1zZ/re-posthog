#!/usr/bin/env bash
# What a build needs that changes how events are stored, and what had no result before. In Git Bash on the PC, after "GO":
#   bash tests/attack/gate/three.sh <final commit> <folder for the logs>
# Three jobs at the same time, each on a default VM of its own. They go on if this window ends.
set -euo pipefail
here=$(dirname "$0")
mkdir -p "$2"
begin() { # job minutes lane
  setsid nohup bash "$here/start.sh" "$commit" "$logs" "$1" "$2" "$3" > "$logs/start-$1.txt" 2>&1 < /dev/null &
}
commit=$1 logs=$(cd "$2" && pwd)
begin repeated 25 aiy:29400
begin rescue 15 aixr:29500
begin rest 25 aix:29300
