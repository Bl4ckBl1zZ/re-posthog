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
  if [[ -f $HERE/compose.override.yml ]]; then files+=(-f "$HERE/compose.override.yml"); fi
  # Compose prefers the environment to .env. A CLICKHOUSE_PASSWORD that happens to
  # be set in this shell must not replace the one of the installation.
  names=$(grep -oE '\$\{[A-Z0-9_]+' "$HERE/compose.yml" | sort -u | sed 's/^../-u /')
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
  exec 9> "$HERE/.lock"
  flock -n 9 || die "another ./analytics command is running"
}

# HTTP status of a path of the app, asked through its published port.
http_status() {
  local address host port
  address=$(docker port "$(container app)" 8000/tcp 2>/dev/null | grep -v '^\[' | head -1) || true
  if [[ -n $address ]]; then
    host=${address%:*} port=${address##*:}
    if [[ $host == 0.0.0.0 ]]; then host=127.0.0.1; fi
  else
    # Not published, as with some panels: ask the container itself.
    host=$(inspect "$(container app)" '{{range .NetworkSettings.Networks}}{{println .IPAddress}}{{end}}' | head -1) port=8000
  fi
  # shellcheck disable=SC2016  # expanded by the inner shell
  timeout 5 bash -c 'exec 3<> "/dev/tcp/$1/$2"
    printf "GET %s HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n" "$3" >&3
    read -r _ status _ <&3; echo "$status"' _ "$host" "$port" "$1" 2>/dev/null || echo none
}

# Waits until the app says that its databases are reachable and up to date.
wait_ready() {
  local deadline=$((SECONDS + $(setting READY_TIMEOUT 600))) status=
  while ((SECONDS < deadline)); do
    status=$(http_status /_ready)
    if [[ $status == 200 ]]; then return 0; fi
    if [[ $(inspect "$(container app)" '{{.RestartCount}}') -ge 5 ]]; then
      warn "the app keeps crashing"
      break
    fi
    sleep 1
  done
  docker logs --tail 20 "$(container app)" >&2 || true
  warn "the app is not ready (GET /_ready: $status)"
  return 1
}
