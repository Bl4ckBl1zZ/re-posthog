# shellcheck shell=bash
# Helpers of provision.sh.

# put <file> [mode]: write stdin to the file in one step, only if it differs.
put() {
  local new=$1.new
  cat >"$new"
  chmod "${2:-644}" "$new"
  if cmp -s "$new" "$1"; then rm -f "${new:?}"; else mv "$new" "$1"; fi
}

# stale <unit> <file...>: the unit runs since before a file last changed. This
# also notices a change made by an earlier run that was interrupted.
stale() {
  local unit=$1 since file
  shift
  since=$(systemctl show "$unit" -p ActiveEnterTimestamp --timestamp=us --value)
  [[ -n $since ]] || return 0
  since=$(date -d "$since" +%s%6N)
  for file in "$@"; do
    if (($(stat -c %.6Y "$file" | tr -d .) > since)); then return 0; fi
  done
  return 1
}

# apply <unit> <file...>: start the unit, or restart it if a file changed since.
# While others work here nothing is restarted; the next run does it.
apply() {
  local unit=$1
  shift
  if ! systemctl is-active -q "$unit"; then
    systemctl start "$unit"
  elif stale "$unit" "$@"; then
    if busy; then
      echo "NOT applied, machine in use: new settings of $unit. Run this again later." >&2
      # shellcheck disable=SC2034  # read by provision.sh
      not_applied=1
    else
      systemctl restart "$unit"
    fi
  fi
}
