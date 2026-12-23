# shellcheck shell=bash
# Shared by the commands of ./analytics.

say() { echo "==> $*"; }
warn() { echo "warning: $*" >&2; }
die() { echo "error: $*" >&2; exit 1; }

# A setting from .env, the environment, or the default.
setting() {
  local value=''
  if [[ -f $HERE/.env ]]; then value=$(sed -n "s/^$1=//p" "$HERE/.env" | tail -1); fi
  # As Compose does, without quotes around the whole value.
  if [[ $value =~ ^\"(.*)\"$ || $value =~ ^\'(.*)\'$ ]]; then value=${BASH_REMATCH[1]}; fi
  value=${value:-${!1:-}}
  echo "${value:-${2:-}}"
}

# Dokploy deletes its checkout, in <stack>/code, on every deployment. What must stay
# is next to it.
# shellcheck disable=SC2034  # used by the other files
DOKPLOY='' KEEP=$HERE
# shellcheck disable=SC2034
if [[ $HERE == */compose/*/code/* ]]; then DOKPLOY=1 KEEP=${HERE%/code/*}; fi

set_setting() {
  local new
  # In .gitignore, for when it is left behind. The caller has the lock.
  new=$HERE/.env.new
  rm -f "$new"
  { if [[ -f $HERE/.env ]]; then sed "/^$1=/d" "$HERE/.env"; fi; echo "$1=$2"; } > "$new"
  mv "$new" "$HERE/.env"
}

PROJECT=

compose() {
  local files=(-f "$HERE/compose.yml") names
  if [[ -n $(setting GATE_BIND) ]]; then files=(-f "$HERE/compose.gate.yml"); fi
  if [[ -f $HERE/compose.override.yml ]]; then files+=(-f "$HERE/compose.override.yml"); fi
  # Compose prefers the environment to .env. A CLICKHOUSE_PASSWORD that happens to
  # be set in this shell must not replace the one of the installation.
  names=$(grep -ohE '\$\{[A-Z0-9_]+' "$HERE"/compose{,.gate}.yml | grep -v COMPOSE_PROJECT_NAME | sort -u | sed 's/^../-u /')
  # shellcheck disable=SC2086
  env $names COMPOSE_PROJECT_NAME="$PROJECT" docker compose --progress quiet --project-directory "$HERE" "${files[@]}" "$@"
}

# Containers are found by label, so this also works when a panel started them.
container() {
  local id
  id=$(docker ps -aq --filter "label=com.docker.compose.project=$PROJECT" \
    --filter "label=com.docker.compose.service=$1" --filter label=com.docker.compose.oneoff=False)
  [[ -n $id && $id != *$'\n'* ]] || die "no container '$1' in project '$PROJECT'. Is it installed? Set COMPOSE_PROJECT_NAME if it has another name."
  echo "$id"
}

inspect() { docker inspect --format "$2" "$1"; }

container_env() {
  inspect "$1" '{{range .Config.Env}}{{println .}}{{end}}' | sed -n "s/^$2=//p"
}

# One command that changes something at a time. The lock lasts as long as this process.
lock() {
  exec 9> "$KEEP/.lock"
  flock -n 9 || die "another ./analytics command is running"
}

http_status() { http_answer "$1" | head -1; }

# HTTP status and text of a path of the app, asked through its published port.
http_answer() {
  local address host port status
  address=$(docker port "$(container app)" 8000/tcp 2>/dev/null | grep -v '^\[' | head -1) || true
  if [[ -n $address ]]; then
    host=${address%:*} port=${address##*:}
    if [[ $host == 0.0.0.0 ]]; then host=127.0.0.1; fi
  else
    # Not published, as with some panels: ask the container itself.
    host=$(inspect "$(container app)" '{{range .NetworkSettings.Networks}}{{println .IPAddress}}{{end}}' | head -1) port=8000
  fi
  # shellcheck disable=SC2016  # expanded by the inner shell
  local ask='exec 3<> "/dev/tcp/$1/$2" || exit
    printf "GET %s HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n" "$3" >&3
    read -r _ status _ <&3 || exit
    echo "$status"
    end=$(printf "\r")
    while read -r line <&3 && [[ $line != "$end" ]]; do :; done
    cat <&3 || true'
  status=$(timeout 5 bash -c "$ask" _ "$host" "$port" "$1" 2>/dev/null) ||
    # In a container, such as a scheduled job of Dokploy, that port is another one.
    if [[ -e /.dockerenv ]]; then
      status=$(timeout 20 docker run --rm --memory 64m "${HELPER_OPTIONS[@]}" --network "container:$(container app)" --entrypoint timeout \
        "$(inspect "$(container postgres)" '{{.Config.Image}}')" 5 bash -c "$ask" _ 127.0.0.1 8000 "$1" 2>/dev/null) || true
    fi
  echo "${status:-none}"
}

# Waits until the app says that its databases are reachable and up to date.
wait_ready() {
  local deadline=$((SECONDS + $(setting READY_TIMEOUT 600))) answer='' status='' started='' refused='' restarts told=$SECONDS
  # It also starts again on purpose, after an error of the disk.
  restarts=$(inspect "$(container app)" '{{.RestartCount}}')
  while ((SECONDS < deadline)); do
    answer=$(http_answer /_ready)
    status=${answer%%$'\n'*}
    if [[ $status == 200 ]]; then return 0; fi
    if ((SECONDS >= told + 30)); then
      warn "still waiting for the app (GET /_ready: ${answer//$'\n'/ })"
      told=$SECONDS
    fi
    # The disk failed, or the log is not the one of this database. Then it stays up,
    # and looks again every 30 seconds. Before its first start it only waits for Postgres.
    if [[ $answer == *'no events are accepted'* ]] &&
      ! docker logs --since 10s "$(container app)" 2>&1 | grep -q 'Postgres does not answer, so nobody knows'; then
      refused=${refused:-$SECONDS}
      if ((SECONDS > refused + 45)); then
        warn "THE APP ACCEPTS NO EVENTS: its disk fails, or its log is missing, too old or another one. See docs/operations.md. It says:"
        docker logs "$(container app)" 2>&1 | grep -E 'NO EVENTS ARE ACCEPTED|the disk failed' | tail -1 >&2 || true
        break
      fi
    else
      refused=''
    fi
    if (($(inspect "$(container app)" '{{.RestartCount}}') >= restarts + 5)); then
      warn "the app keeps crashing"
      break
    fi
    # It says so every 10 seconds. That can take long, and to stop it would not help.
    if docker logs --since 20s "$(container app)" 2>&1 | grep -q 'parts of tables to rewrite'; then
      deadline=$((SECONDS + $(setting READY_TIMEOUT 600)))
    fi
    # It tries again, which helps if a database went away meanwhile, but no other way.
    if docker logs --since "$(inspect "$(container app)" '{{.State.StartedAt}}')" "$(container app)" 2>&1 | grep -qE 'refuses migration|executing migration|previously applied|waiting for the databases.*ClickHouse error'; then
      started=${started:-$SECONDS}
      if ((SECONDS > started + 30)); then warn "an update of the database schema fails"; break; fi
    fi
    sleep 1
  done
  docker logs --tail 20 "$(container app)" >&2 || true
  warn "the app is not ready (GET /_ready: ${answer//$'\n'/ })"
  return 1
}
