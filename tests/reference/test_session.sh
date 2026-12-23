#!/usr/bin/env bash
# Does the shared session keep its order, go on after a stop, and survive a failed step?
# With stand-ins for everything it calls:   bash tests/reference/test_session.sh
# shellcheck disable=SC2016  # expanded in the stand-ins
set -uo pipefail
repo=$(readlink -f "$(dirname "$0")/../..")
T=$(mktemp -d /home/dev/.test-session-XXXXXX)
trap 'rm -rf "${T:?}"' EXIT
mkdir -p "$T"/{bin,repo/tests/reference,repo/tests/differential,repo/tools/test/reference}
cp "$repo/tests/reference/session" "$T/repo/tests/reference/"
export LOG=$T/log REFERENCE_CREDENTIALS=x T PATH=$T/bin:$PATH
stub() { printf '#!/bin/bash\n%s\n' "$2" >"$1"; chmod +x "$1"; }
stub "$T/repo/tools/test/reference/reference" 'echo "reference $*" | sed "s/ -- .*//" >>"$LOG"; if [[ $1 == run ]]; then while [[ $1 != -- ]]; do shift; done; shift; "$@"; fi'
stub "$T/repo/tests/differential/record" 'echo record >>"$LOG"; [[ ! -e $T/no-events ]] || exit 3; bash -c "$WITH_PREPARE"; touch "$1"/{load,prepare}.done; echo x >"$2"; echo x >"$1/load.json.gz"; exit 1'
stub "$T/repo/tests/reference/schema" 'echo schema >>"$LOG"; [[ ! -e $T/no-schema ]]'
stub "$T/bin/docker" '[[ $1 == ps ]] && echo web-1 || echo "last words"'
stub "$T/bin/dev" 'echo "export LANE=$2"'
stub "$T/bin/python3" 'if [[ $* == *diff.py* ]]; then echo refused; elif [[ $* == *ask_flags* ]]; then echo flags; elif [[ $* == *definitions ]]; then echo "${*: -1}"; [[ ! -e $T/no-flags ]]; elif [[ $* == *moved_issues* ]]; then echo "before ${*: -1}" | sed "s# .*/# #"; else echo "${*: -2}"; fi >>"$LOG"'
stub "$T/move" 'echo "move $WHOLE_MOVE ${WHOLE_MOVE_FRESH:-} $LANE" >>"$LOG"; [[ $(cat "$T/break" 2>/dev/null) != "$WHOLE_MOVE" ]]'
stub "$T/mirror" 'echo "mirror $LANE" >>"$LOG"; [[ $(cat "$T/break" 2>/dev/null) != the-test ]]'
failed=0
go() { : >"$LOG"; MOVE=$T/move MIRROR=$T/mirror bash "$T/repo/tests/reference/session" "$T/folder" "$@" >"$T/out" 2>&1; }
check() { # name, wanted code, found code, wanted log
  if [[ $2 == "$3" && $(tr '\n' ';' <"$LOG") == "$4" ]]; then echo "ok   $1"; else echo "FAIL $1: $3, $(tr '\n' ';' <"$LOG")"; cat "$T/out"; failed=1; fi
}
start="reference run --set rehearsal --fresh --stage load;record;--only-definitions;reference stage everything;before issues.json;reference stage ask;refused;reference stage rehearsal;--only-recordings 12;reference stage databases;schema;move copy 1 g;reference stage ingest;move mirror  g;mirror ingest:22600;"
rest="move history  g;reference stage verify;move ask  g;flags;reference stage ingest;move finish  g;move back  g;move issues  g;"
go --fresh; check "everything, in order" 0 $? "$start$rest"
go; check "nothing twice" 0 $? "reference run --set rehearsal --stage databases;"
rm "$T/folder/move-finish.done"
go; check "starts with what the next step needs" 0 $? "reference run --set rehearsal --stage ingest;reference stage ingest;move finish  g;"
QUESTIONS="a|b" go; check "some questions again" 0 $? "reference run --set rehearsal --stage ask;reference stage ask;refused;"
rm "$T/folder/move-copy.done"; echo 'echo before >>"$LOG"' >"$T/folder/before-move"
go; check "work before the copy, once" 0 $? "reference run --set rehearsal --stage databases;reference stage databases;before;move copy  g;"
rm "$T/folder/move-copy.done"
go; check "  and not again" 0 $? "reference run --set rehearsal --stage databases;reference stage databases;move copy  g;"
go --fresh; check "not fresh over an old session" 2 $? ""

rm -r "$T/folder"; echo history >"$T/break"
go --fresh; check "a failed move" 1 $? "${start}move history  g;reference stage verify;flags;"
rm "$T/break"
if grep -qs "last words" "$T/folder/logs/move-history/web-1.log"; then echo "ok     and keeps what the containers said"; else echo "FAIL no logs"; failed=1; fi
go; check "  goes on where it was" 0 $? "reference run --set rehearsal --stage ingest;reference stage ingest;${rest/flags;/}"

rm -r "$T/folder"; touch "$T/no-schema"
go --fresh; check "the move does not need the schema" 1 $? "$start$rest"
rm "$T/no-schema"

rm -r "$T/folder"; echo ask >"$T/break"
go --fresh; check "finish needs ask" 1 $? "${start}move history  g;reference stage verify;move ask  g;flags;"
rm "$T/break"

rm -r "$T/folder"; echo the-test >"$T/break"
go --fresh; check "the move does not need the mirror test" 1 $? "$start$rest"
rm "$T/break"

rm -r "$T/folder"; touch "$T/no-flags"
ONLY=recording go --fresh; check "only the recording" 0 $? "reference run --set rehearsal --fresh --stage load;record;--only-definitions;"
rm "$T/no-flags"
go; check "  the rest later, with what failed" 0 $? "reference run --set rehearsal --stage everything;reference stage everything;before issues.json;reference stage prepare;--only-definitions;${start#*issues.json;}$rest"

rm -r "$T/folder"; touch "$T/no-events"
go --fresh; check "nothing without events" 1 $? "reference run --set rehearsal --fresh --stage load;record;"

# The runbook: the right services for each step, and only a change of them if it needs others.
stub "$T/program" true
mkdir -p "$T/repo/deploy/test"
cp "$repo/tests/reference/runbook" "$T/repo/tests/reference/"
stub "$T/repo/deploy/test/move.sh" 'for step in $(sed -n "s/^step //p" "$T/steps"); do $HOOK $step || exit 1; if [[ $step == prepare ]]; then mkdir -p "$BASE/compose/b-analytics/code"; ln -s "$T/deploy" "$BASE/compose/b-analytics/code/deploy"; fi; done; echo "$OLD_PROJECT $OLD_URL $PORT" >>"$LOG"'
cp "$repo/deploy/test/move.sh" "$T/steps"
mkdir -p "$T/repo/docs"
cp "$repo/docs/move-runbook.md" "$T/repo/docs/"
PYTHON3=$(PATH=${PATH#"$T/bin:"} command -v python3)
export PYTHON3
stub "$T/bin/python3" 'if [[ $* == *move-runbook* ]]; then exec "$PYTHON3" "$@"; elif [[ $* == *moved_issues* ]]; then echo "issues ${*: -3:1}" >>"$LOG"; elif [[ $* == *web_analytics* ]]; then echo "web ${*: -3:1} ${*: -1}" | sed "s# /.*/# #" >>"$LOG"; [[ ! -e $T/no-web ]]; else echo "${*: -1}"; fi'
# It is ready at the third look after the end.
stub "$T/bin/docker" 'asked=$*; if [[ $* == *" -i "* ]]; then asked+=$(cat); fi
case "$asked" in *"count() FROM sessions_ready"*) echo 1 ;; *sessions_ready*) echo x >>"$T/looks"; if (($(wc -l <"$T/looks") > 3)); then echo ready; else echo "not yet"; fi ;; *system.parts*) echo "logs34 5" ;; esac'
mkdir -p "$T/deploy"
stub "$T/deploy/analytics" 'cat "$T/cutover"'
echo "- logs: about 5, of 1 day" >"$T/cutover"
export READY_PAUSE=0
book="reference run --set rehearsal --stage everything;issues before;reference stage verify;reference stage databases;reference stage verify;reference stage ingest;reference stage verify;reference stage databases;reference stage verify;reference stage databases;web ask web-before.json;web ask web-after.json;web same web-after.json;reference stage verify;reference stage databases;issues after;posthog-ref-rehearsal base_url 20750;"
follow() { rm -rf "$T/looks" "$T/book"; : >"$LOG"; bash "$T/repo/tests/reference/runbook" "$T/book" "$T/program" >"$T/out" 2>&1; }
follow; check "the runbook" 0 $? "$book"
if grep -q "SESSIONS before cutover --finish: not yet" "$T/out" && grep -q "SESSIONS the table is made" "$T/out" && grep -q "SESSIONS ready" "$T/out"; then echo "ok     says when web analytics is ready"; else echo "FAIL ready"; cat "$T/out"; failed=1; fi
echo "Nothing is open" >"$T/cutover"
follow; check "logs that nobody named, and the move goes on" 1 $? "$book"
echo "- logs: about 5, of 1 day" >"$T/cutover"; touch "$T/no-web"
follow; check "web analytics that does not answer" 1 $? "${book/web same web-after.json;/}"
rm "$T/no-web"
exit "$failed"
