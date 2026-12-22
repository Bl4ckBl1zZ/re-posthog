# shellcheck shell=bash
# Shared by the tools/dev scripts. Source it, do not run it.
# shellcheck disable=SC2034  # variables are used by the scripts that source this
set -euo pipefail

# Fixed PATH: no Windows programs, so `docker` is always the native one.
export PATH=/home/dev/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

LANES=/home/dev/lanes
STATE=${REWRITE_STATE:-/home/dev/state}   # tests point this at a temp directory
# Name prefix of the shared databases. Tests use their own stack.
STACK=${REWRITE_STACK:-rewrite}
PWSH=/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe

die() { echo "${0##*/}: $*" >&2; exit 2; }

[[ $(id -un) == dev ]] || die "run as user dev: wsl -d rewrite -u dev -e dev ..."

# parse_lane <a-h | name | name:port> sets LANE, LANE_DB and LANE_PORT.
# LANE_PORT stays empty for a name without a port.
parse_lane() {
  local spec=${1:-} letters=abcdefgh before
  LANE=${spec%%:*}
  LANE_PORT=
  [[ $LANE =~ ^[a-z][a-z0-9-]{0,30}$ ]] || die "bad lane name '$LANE' (want a-z, 0-9, -)"
  if [[ $spec == *:* ]]; then
    LANE_PORT=${spec#*:}
    [[ ${#LANE} -gt 1 ]] || die "lane '$LANE' has a fixed port, do not pass one"
    [[ $LANE_PORT =~ ^2[1-9][0-9]00$ ]] || die "base port must be 21000..29900 in steps of 100"
  elif [[ $LANE =~ ^[a-h]$ ]]; then
    before=${letters%%"$LANE"*}
    LANE_PORT=$((20000 + 100 * ${#before}))
  elif [[ ${#LANE} -eq 1 ]]; then
    die "single-letter lanes are a-h; use a longer name with a port, like phase2:21000"
  fi
  LANE_DB=lane_${LANE//-/_}
}

# resolve_worktree <path> sets FROM, or refuses the path.
resolve_worktree() {
  FROM=$1
  if [[ $FROM =~ ^[A-Za-z]:[\\/] ]]; then FROM=$(wslpath -u "$FROM"); fi
  FROM=$(realpath -e -- "$FROM" 2>/dev/null) || die "no such directory: $1"
  # At least three levels below the drive, and the root of a git checkout. In a
  # worktree .git is a file.
  [[ $FROM =~ ^/mnt/[a-z]/[^/]+/[^/]+/[^/]+ ]] || die "refusing $FROM: not a worktree on a Windows drive"
  [[ -e $FROM/.git ]] || die "refusing $FROM: no .git, not the root of a worktree"
}

# One command at a time per lane: the lock (fd 7) lasts as long as this process,
# also across exec. A second command waits. A job started by `run` has it already.
lock_lane() {
  if [[ ${REWRITE_LANE_LOCK:-} == "$LANE" ]]; then return; fi
  mkdir -p "$STATE"
  exec 7>"$STATE/lane-$LANE.lock"
  if ! flock -n 7; then
    echo "${0##*/}: lane $LANE is busy with another command, waiting for it" >&2
    flock 7
  fi
  export REWRITE_LANE_LOCK=$LANE
}

# Windows free RAM in MB. Fails if Windows cannot be asked.
# Tests set REWRITE_FAKE_FREE_MB to a file holding the value.
win_free_mb() {
  local mb
  if [[ -n ${REWRITE_FAKE_FREE_MB:-} ]]; then
    mb=$(cat "$REWRITE_FAKE_FREE_MB" 2>/dev/null) || return 1
  else
    mb=$(timeout 15 "$PWSH" -NoProfile -NonInteractive -Command \
      '[int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)' \
      </dev/null 2>/dev/null | tr -d '\r') || return 1
  fi
  [[ $mb =~ ^[0-9]+$ ]] || return 1
  echo "$mb"
}

# held_unused <held> <present> <free in WSL>, all in MB: what the WSL VM holds of
# Windows' memory and does not use. A job in WSL takes that first. `present` includes
# what the kernel keeps for itself, unlike MemTotal.
held_unused() {
  local unused=$(($1 - $2 + $3))
  echo $((unused > 0 ? unused : 0))
}

# Prints free Windows memory and what WSL holds but does not use, in MB. A fake has
# the free memory and, if wanted, what WSL holds.
win_room_mb() {
  local both free held=0 present
  if [[ -n ${REWRITE_FAKE_FREE_MB:-} ]]; then
    both=$(cat "$REWRITE_FAKE_FREE_MB" 2>/dev/null) || return 1
  else
    # shellcheck disable=SC2016  # expanded by PowerShell
    both=$(timeout 15 "$PWSH" -NoProfile -NonInteractive -Command \
      '$f = [int]((Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory / 1024)
       $h = [int]((Get-Process vmmemWSL -ErrorAction SilentlyContinue).WorkingSet64 / 1MB)
       "$f $h"' </dev/null 2>/dev/null | tr -d '\r') || return 1
  fi
  read -r free held <<<"$both"
  [[ $free =~ ^[0-9]+$ && ${held:=0} =~ ^[0-9]+$ ]] || return 1
  present=$(awk '$1 == "present" { pages += $2 } END { print int(pages / 256) }' /proc/zoneinfo)
  echo "$free $(held_unused "$held" "$present" "$(meminfo_mb MemFree)")"
}

meminfo_mb() { awk -v key="$1:" '$1 == key { print int($2 / 1024) }' /proc/meminfo; }

# Start time of a process, to tell it from a later one with the same pid.
pid_start() { awk '{ print $22 }' "/proc/$1/stat" 2>/dev/null || true; }
