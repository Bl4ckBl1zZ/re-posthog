#!/usr/bin/env bash
# ./analytics migrate: its container, what it refuses, and how it is stopped.
source "$(dirname "$0")/lib.sh"
begin migrate 22488
quietly analytics install --image standin:1 --bind "127.0.0.1:$PORT"
settings=$DIR/migrate.env

analytics migrate help | grep -q cutover || fail 'no help'
refuses 'no command of the migration has run' "$DIR/analytics" migrate log
refuses 'there is no .*migrate.env' "$DIR/analytics" migrate check
echo 'MIGRATE_SOURCE_CLICKHOUSE_URL="http://old-clickhouse-1:8123"' > "$settings"
refuses 'without quotes' "$DIR/analytics" migrate check
for url in http://clickhouse:8123 postgres://migrate:x@postgres:5432/posthog; do
  echo "MIGRATE_SOURCE_X_URL=$url" > "$settings"
  refuses 'could be ours' "$DIR/analytics" migrate check
done
printf '%s\n' MIGRATE_NETWORK=no-such-network > "$settings"
refuses "no Docker network 'no-such-network'" "$DIR/analytics" migrate check
check 'refusals'

docker network create --label job=rewrite --label lane=pack "$COMPOSE_PROJECT_NAME-old" > /dev/null
printf '%s\n' '# a comment' "MIGRATE_NETWORK=$COMPOSE_PROJECT_NAME-old" 'MIGRATE_SOURCE_API_KEY=a=b c' MIGRATE_MEMORY_MB=200 > "$settings"
running() { docker ps -q --filter "label=analytics.migrate=$COMPOSE_PROJECT_NAME"; }
code=0
analytics migrate check --format json > "$WORK/out" 2>&1 || code=$?
[[ $code == 3 ]] || { cat "$WORK/out"; fail "exit code $code, not that of the command"; }
for line in 'command check --format json' 'MIGRATE_SOURCE_API_KEY=a=b c' "MIGRATE_TARGET_API_URL=http://$COMPOSE_PROJECT_NAME-app-1:8000"; do
  grep -qxF "$line" "$WORK/out" || { cat "$WORK/out"; fail "it does not get: $line"; }
done
grep -q '^DATABASE_URL=postgres://' "$WORK/out" || fail 'it does not get the settings of the app'
[[ -e $DIR/migration/written && $(stat -c %a "$settings") == 600 ]] || fail 'files'
analytics migrate log | grep -q 'command check' || fail 'no log of the last command'
check 'a command gets its settings, and gives its result'

# The connection breaks: the whole terminal goes, and the command goes on.
setsid "$DIR/analytics" migrate copy > "$WORK/out" 2>&1 & terminal=$!
for _ in {1..100}; do if grep -q copying "$WORK/out"; then break; fi; sleep 0.1; done
kill -HUP -- "-$terminal" || { cat "$WORK/out"; fail "it ended at once"; }
wait "$terminal" || true
sleep 1
[[ -n $(running) ]] || fail 'a broken connection stopped it'
networks=$(docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}' "$(running)")
[[ $networks == *"$COMPOSE_PROJECT_NAME-old"* && $networks == *"${COMPOSE_PROJECT_NAME}_data"* ]] || fail "networks: $networks"
refuses 'is running' "$DIR/analytics" migrate copy
refuses 'is running' "$DIR/analytics" install
refuses 'is running' "$DIR/analytics" update standin:2
quietly analytics backup
[[ -n $(running) ]] || fail 'a backup stopped it'
quietly analytics migrate stop
[[ -z $(running) ]] || fail 'not stopped'
analytics migrate log | grep -q saved || fail 'it was killed, not stopped'
ls "$DIR"/migrate-*-check.log > /dev/null || fail 'the log of the command before is gone'
check 'it goes on without a terminal, until it is stopped'

# Ctrl-C, which the terminal gives to every process. A shell lets those that it starts in the
# background ignore it, so Python starts this one.
python3 -c 'import os, signal, sys; signal.signal(signal.SIGINT, signal.SIG_DFL); os.setsid(); os.execv(sys.argv[1], sys.argv[1:])' "$DIR/analytics" migrate copy > "$WORK/out" 2>&1 & terminal=$!
for _ in {1..100}; do if grep -q copying "$WORK/out"; then break; fi; sleep 0.1; done
kill -INT -- "-$terminal"
code=0
wait "$terminal" || code=$?
[[ $code == 5 && -z $(running) ]] || { cat "$WORK/out"; fail "Ctrl-C: $code"; }
check 'Ctrl-C'

# Somebody who is not root cannot give a folder away. No other user may get into it then either.
mkdir "$WORK/fake"
printf '#!/bin/sh\nexit 1\n' > "$WORK/fake/chown"
chmod +x "$WORK/fake/chown"
rm -rf "$DIR/migration"
PATH=$WORK/fake:$PATH analytics migrate check > "$WORK/out" 2>&1 || true
[[ -e $DIR/migration/written ]] || { cat "$WORK/out"; fail 'the command cannot write its files'; }
[[ $(stat -c '%a %g %u' "$DIR/migration") == "770 65532 $(id -u)" ]] || fail "rights of the folder: $(stat -c '%a %g %u' "$DIR/migration")"
check 'the folder for files is closed to others'

# Its container has the passwords of the old instance. Until `close`, `log` needs it.
[[ -n $(docker ps -aq --filter "label=analytics.migrate=$COMPOSE_PROJECT_NAME") ]] || fail 'the container of the last command is gone'
# Help is no `close`, with the file or without it. Else it tells people to delete what they still need.
quietly analytics migrate close --help
if grep -q 'delete it' "$WORK/out"; then cat "$WORK/out"; fail 'help says to delete the settings'; fi
quietly analytics migrate close -h
if grep -q 'delete it' "$WORK/out"; then cat "$WORK/out"; fail 'help says to delete the settings'; fi
mv "$settings" "$settings.away"
quietly analytics migrate close --help
if grep -qE 'delete it|/dev/null' "$WORK/out"; then cat "$WORK/out"; fail 'help names a file to delete'; fi
mv "$settings.away" "$settings"
[[ -n $(docker ps -aq --filter "label=analytics.migrate=$COMPOSE_PROJECT_NAME") ]] || fail 'help removed the container of the last command'
quietly analytics migrate close
grep -qF "still in $settings: delete it" "$WORK/out" || { cat "$WORK/out"; fail 'close does not say where the passwords still are'; }
[[ -z $(docker ps -aq --filter "label=analytics.migrate=$COMPOSE_PROJECT_NAME") ]] || fail 'the container is still there after close'
grep -qx 'command close' "$DIR"/migrate-*-close.log || fail 'the log of close is gone'
[[ -z $(find "$DIR" -maxdepth 1 -name 'migrate-*-close.log' ! -perm 600) ]] || fail 'the log of close is readable by others'
check 'close leaves no passwords of the old instance in a container'
