#!/usr/bin/env bash
# Does the reference always stop? Runs a copy of the script with stand-ins for
# docker and curl and with private folders, so no real container, volume or slot
# is touched. In the distro, about 1.5 min:
#   bash tests/reference/test_stop.sh
# shellcheck disable=SC2016,SC2317  # expanded in the copy; called through check
{
set -uo pipefail
repo=$(readlink -f "$(dirname "$0")/../..")
T=$(mktemp -d /home/dev/.test-reference-XXXXXX)
failed=0
mkdir -p "$T"/{bin,state,slot,reference/out} "$T"/reference/stack/{compose,share} "$T"/repo/{tests,tools/test}/reference
cp "$repo"/tests/reference/{services.txt,stages.txt,small.yaml,compose.override.yaml} "$T/repo/tests/reference/"
R=$T/repo/tools/test/reference/reference
sed -e "s#^export PATH=.*#export PATH=$T/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin#" \
  -e "s#/home/dev/reference#$T/reference#g" -e "s#/home/dev/state#$T/state#g" \
  "$repo/tools/test/reference/reference" >"$R"
if grep '/home/dev' "$R" | grep -vF "$T"; then echo "a real path is left, stopping"; exit 1; fi
echo pass >"$T/repo/tools/test/reference/setup.py"
echo "$(sed -n 's/^COMMIT=//p' "$R") $(sed -n 's/^EXPORT=\([0-9]*\).*/\1/p' "$R")" >"$T/reference/stack/commit"
touch "$T/reference/stack/.env"
echo x >"$T/reference/stack/share/GeoLite2-City.mmdb"
echo '{}' | tee "$T"/reference/{main,template}.json >/dev/null

cat >"$T/bin/docker" <<X
#!/bin/bash
echo "\$*" >>$T/docker.log
case "\$1 \$2" in
  "ps -aq" | "ps -q") cat $T/up 2>/dev/null ;;
  "volume ls") echo vol1 ;;
  run\ *) [[ ! -e $T/full ]] || exit 1 ;;
  "rm -f") rm -f $T/up ;;
  compose\ *) case "\$*" in
    *" up -d"*) echo c1 >$T/up ;;
    *" ps -a --format {{.Service}}") printf '%s\n' web capture clickhouse worker ;;
    *" exec -T redis7 "*) echo 2 >>$T/polls; if [[ \$(wc -l <$T/polls) -lt 3 ]]; then echo 1; else echo 0; fi ;;
    *" ps -q" | *" ps -aq "*) echo c1 ;;
  esac ;;
esac
exit 0
X
printf '#!/bin/bash\n[[ "$*" != *http_code* ]] || echo 400\necho "curl $*" >>%s/docker.log\n' "$T" >"$T/bin/curl"
cat >"$T/bin/dev" <<X
#!/bin/bash
export REWRITE_STATE=$T/slot REWRITE_FAKE_FREE_MB=$T/slot/free
case \$1 in
  slot) shift; exec $repo/tools/dev/slot "\$@" ;;
  watch-load) echo "win_free=\$(cat $T/slot/free)MB" ;;
esac
X
printf '#!/bin/bash\necho jobstart; sleep "$1"; echo jobend; exit "${2:-0}"\n' >"$T/job"
chmod +x "$T"/bin/*
echo 60000 >"$T/slot/free"

finish() {
  bash "$R" down >/dev/null 2>&1
  pkill -KILL -f "$T/repo/tools/test/reference/reference" 2>/dev/null
  rm -rf "${T:?}"
}
trap finish EXIT
go() {
  : >"$T/out"
  env --default-signal=INT,TERM,HUP setsid bash "$R" run "${set[@]}" -- bash "$T/job" "$@" >"$T/out" 2>&1 &
  pid=$!
}
within() { # seconds, condition
  local end=$((SECONDS + $1))
  shift
  until "$@"; do ((SECONDS < end)) || return 1; sleep 0.2; done
}
started() { grep -q jobstart "$T/out"; }
stopped() { [[ ! -e $T/up ]]; }
job_gone() { ! pgrep -f "^bash $T/job" >/dev/null; }
ended() { ! kill -0 "$pid" 2>/dev/null; }
slot_of() { awk '{ print $3 }' "$T/reference/holder"; }
check() { # name, condition...
  local name=$1
  shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; sed 's/^/     /' "$T/out"; failed=1; fi
}
begin() { go "$@"; within 40 started || check "the job starts" false; }
set=()

go 0 7
wait "$pid"; check "keeps the exit code of the job" test $? = 7
check "stops after the job" stopped

for signal in INT HUP TERM; do
  begin 60
  kill "-$signal" -- "-$pid"
  check "$signal to the whole group" within 20 ended
  check "  and it stops" stopped
done

begin 60
kill -TERM "$pid"
check "TERM to the script alone ends the job" within 20 ended
check "  and it stops" stopped

begin 60
kill -KILL "$pid"
check "KILL of the script: the watcher stops all" within 25 stopped
check "  and the job is gone" job_gone

begin 60
kill -KILL "$pid" "$(slot_of)"
check "KILL of the script and the slot" within 25 stopped
check "  and the job is gone" job_gone

begin 60
kill -KILL "$pid"
began=$SECONDS
bash "$R" down >/dev/null 2>&1
check "down after a KILL works" stopped
check "  and at once" test $((SECONDS - began)) -lt 20

go 0
wait "$pid"
began=$SECONDS
go 0
wait "$pid"; check "a new run right after another" test $? = 0
sleep 60 & other=$!
echo "1 1 $other 1" >"$T/reference/holder"   # a pid that was used again
bash "$R" down >/dev/null 2>&1
check "down leaves a stranger's process alone" kill -0 "$other"
kill "$other"

: >"$T/docker.log"
for wrong in "" --fresh "--set template" "--all --set main" --set; do
  # shellcheck disable=SC2086
  bash "$R" wipe $wrong >/dev/null 2>&1
  check "wipe '$wrong' is refused" test $? = 2
done
check "  and deletes nothing" test -z "$(grep -E '(volume )?rm ' "$T/docker.log")"

set=(--set half --fresh)
touch "$T/full"
go 0; wait "$pid"
check "a copy that fails stops the run" test $? != 0
check "  and leaves no set that looks complete" test ! -e "$T/reference/half.json"
rm "$T/full"
set=(--set half)
: >"$T/docker.log"
go 0; wait "$pid"
check "the next run copies again" grep -q 'volume create' "$T/docker.log"
check "  and then it is complete" test -e "$T/reference/half.json"

set=(--stage load)
: >"$T/docker.log"
printf '#!/bin/bash\necho jobstart; bash %s stage ask; echo jobend\n' "$R" >"$T/job"
go; wait "$pid"
check "a run in stages" test $? = 0
check "  starts only what the first needs" grep -qE 'small.yaml up .* capture ' "$T/docker.log"
check "  and no replay" test -z "$(grep 'replay' "$T/docker.log")"
check "  stops what the next does not need" grep -qE ' stop -t 30 capture worker$' "$T/docker.log"
check "  when the worker has nothing left to do" test "$(wc -l <"$T/polls")" = 3
check "  then starts the rest" grep -qE 'small.yaml up .* web proxy personhog-replica personhog-router$' "$T/docker.log"
check "  and stops all" stopped
echo 'raise SystemExit("setup asked")' >"$T/repo/tools/test/reference/setup.py"
set=(--stage databases)
: >"$T/docker.log"; echo 'echo jobstart' >"$T/job"
go; wait "$pid"
check "a start without web asks it nothing" test $? = 0
set=(--stage load)
go; wait "$pid"
check "  and one with web does" test $? != 0
echo pass >"$T/repo/tools/test/reference/setup.py"
bash "$R" stage ask >/dev/null 2>&1
check "a stage without a run is refused" test $? = 2
: >"$T/docker.log"
printf '#!/bin/bash\necho jobstart; bash %s stage databases; echo jobend\n' "$R" >"$T/job"
go; wait "$pid"
check "a stage without web" grep -qE 'small.yaml up .* clickhouse kafka kafka-init objectstorage$' "$T/docker.log"
check "  does not wait for web" test "$(grep -c '^curl .*_health' "$T/docker.log")" = 1
exit "$failed"
}
