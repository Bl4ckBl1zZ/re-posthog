# shellcheck shell=bash
# ./analytics migrate: moves a PostHog to this installation. docs/move-runbook.md.
# Each command runs in a container of its own: the app has no shell and little memory,
# and the databases of PostHog are in another network. A lost connection to this server
# does not stop it.

migrate_usage() {
  cat <<END
Usage: ./analytics migrate <command> [options]
  check, copy, verify, cutover, rollback, close, findings, accept
              commands of the program: ./analytics migrate --help
  log         show the command that is running, or the last one
  stop        stop the running command. The same command goes on where it was
Settings of PostHog are read from $KEEP/migrate.env. See docs/move-runbook.md.
END
}

# The container of the running command. With -a, also of the last one.
migration() { docker ps "$@" -q --filter "label=analytics.migrate=$PROJECT"; }

refuse_if_migrating() {
  [[ -z $(migration) ]] || die "a command of the migration is running. Wait for it (./analytics migrate log), or stop it (./analytics migrate stop): the same command goes on later"
}

# Removes a container that has ended, and keeps its log. In its environment it has all that
# is in migrate.env.
forget_migration() { # container
  docker logs "$1" > "$KEEP/migrate-$(inspect "$1" '{{slice .Created 0 19}}' | tr -d ':-')-$(inspect "$1" '{{index .Args 1}}').log" 2>&1 || true
  docker rm "$1" > /dev/null
}

# The user of the image writes there. Only root can give the folder away. For somebody else a
# container gives it to the group of the image, so that no other user of this server gets in.
share_files() { # folder
  mkdir -p "$1"
  if chown 65532:65532 "$1" 2> /dev/null; then return; fi
  docker run --rm --network none --memory 64m "${HELPER_OPTIONS[@]}" -v "$1:/files" --entrypoint sh \
    "$(inspect "$(container postgres)" '{{.Config.Image}}')" -c 'chgrp 65532 /files && chmod 770 /files' ||
    die "cannot let the command write to $1"
}

# The settings of the app, and those in migrate.env, which win.
migrate_environment() { # app settings
  {
    cat "$2"
    echo "MIGRATE_TARGET_API_URL=http://$(inspect "$1" '{{.Name}}' | tr -d /):8000"
    inspect "$1" '{{range .Config.Env}}{{println .}}{{end}}'
  } | awk '!/^[[:space:]]*(#|$)/ { name = $0; sub(/=.*/, "", name); if (!(name in seen)) print; seen[name] = 1 }'
}

migrate() {
  local settings=$KEEP/migrate.env files=$KEEP/migration app id old name names networks=() memory free code=0 stopped=''
  case ${1:-help} in
    help) migrate_usage; return ;;
    log)
      id=$(migration -a | head -1)
      [[ -n $id ]] || die "no command of the migration has run"
      docker logs -f "$id"
      return ;;
    stop)
      id=$(migration)
      [[ -n $id ]] || die "no command of the migration is running"
      docker stop -t 120 "$id" > /dev/null
      say "stopped. The same command goes on where it was"
      return ;;
  esac
  refuse_if_migrating
  app=$(container app)
  if [[ -f $settings ]]; then chmod 600 "$settings"
  elif [[ " $* " == *' --help '* ]]; then settings=/dev/null
  else die "there is no $settings. docs/move-runbook.md says what belongs in it"; fi
  if name=$(grep -m 1 -oE "^MIGRATE_[A-Z0-9_]+=[\"']" "$settings"); then
    die "$settings: write ${name%%=*} without quotes. They would be part of the value"
  fi
  # Our own services have these names too, and could answer.
  if name=$(grep -m 1 -oE '^MIGRATE_SOURCE_[A-Z0-9_]+=[a-z]+://([^/@]*@)?(app|postgres|clickhouse|gate)([:/]|$)' "$settings"); then
    die "$settings: ${name%%=*} needs the name of PostHog's container, such as posthog-clickhouse-1. The short name could be ours. The names: docker ps"
  fi
  # shellcheck disable=SC2016  # variables of the template
  while read -r name; do networks+=(--network "$name"); done < <(inspect "$app" '{{range $name, $_ := .NetworkSettings.Networks}}{{println $name}}{{end}}' | grep .)
  names=$(sed -n 's/^MIGRATE_NETWORK=//p' "$settings" | tail -1)
  for name in ${names//,/ }; do
    docker network inspect "$name" > /dev/null 2>&1 || die "there is no Docker network '$name' (MIGRATE_NETWORK in $settings). See: docker network ls"
    if [[ " ${networks[*]} " != *" $name "* ]]; then networks+=(--network "$name"); fi
  done
  memory=$(sed -n 's/^MIGRATE_MEMORY_MB=//p' "$settings" | tail -1)
  memory=${memory:-1536}
  free=$(free -m | awk '$1 == "Mem:" { print $7 }')
  if ((free < memory)); then
    die "only $free MB of memory are free, and this command may use $memory. Free some, or set MIGRATE_MEMORY_MB in $settings lower. Below 1024 the command can stop at a large recording or AI event"
  fi
  share_files "$files"
  for old in $(migration -a); do forget_migration "$old"; done
  # No swap, and if this server has no memory left the system ends this command before all others:
  # the old instance is in use, and the same command goes on where it was.
  id=$(docker run -d --label "analytics.migrate=$PROJECT" "${HELPER_OPTIONS[@]}" "${networks[@]}" \
    --memory "${memory}m" --memory-swap "${memory}m" --oom-score-adj 1000 --pids-limit 512 --ulimit nofile=65536 --read-only --cap-drop ALL --security-opt no-new-privileges:true \
    --tmpfs /tmp:size=64m,mode=1777 --log-opt max-size=50m --log-opt max-file=2 --stop-timeout 120 \
    --volumes-from "$app" -v "$files:/migration" -w /migration \
    --env-file <(migrate_environment "$app" "$settings") "$(inspect "$app" '{{.Config.Image}}')" migrate "$@")
  # Ctrl-C stops the command. A connection that breaks does not.
  trap 'stopped=1; echo; say "stopping, this can take a minute"; docker stop -t 120 "$id" > /dev/null' INT
  docker logs -f "$id" || true
  code=$(docker wait "$id")
  trap - INT
  if [[ -n $stopped ]]; then docker logs --tail 3 "$id"; fi
  if [[ $(inspect "$id" '{{.State.OOMKilled}}') == true ]]; then
    warn "the command needed more than $memory MB. Set MIGRATE_MEMORY_MB in $settings higher and start it again: it goes on where it was"
  fi
  # Nothing reads the old instance after this, so its passwords must not stay either. Help ends with 0 too.
  if [[ $1 == close && $code == 0 && " $* " != *' --help '* && " $* " != *' -h '* ]]; then
    forget_migration "$id"
    say "the container with the passwords of the old instance is removed"
    if [[ -f $settings ]]; then say "they are still in $settings: delete it"; fi
  fi
  exit "$code"
}
