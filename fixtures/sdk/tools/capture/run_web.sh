#!/usr/bin/env bash
# Usage: run_web.sh <browser.exe> <dir with node_modules> <out dir>. Ports 21000, 21001 and 21010-21013.
set -u
here=$(dirname "$0"); browser=$1 js=$2 out=$3
node "$here/recorder.mjs" "$out/web.jsonl" 21000 "$js/node_modules/posthog-js/dist" &
node "$here/recorder.mjs" "$out/webold.jsonl" 21001 "$js/node_modules/posthog-js-old/dist" &
sleep 1
timeout 75 node "$here/web_runner.mjs" "$browser" "$out/profile-new" http://127.0.0.1:21000 & a=$!
timeout 75 node "$here/web_runner.mjs" "$browser" "$out/profile-old" http://127.0.0.1:21001 old & b=$!
wait $a; ra=$?; wait $b; rb=$?
curl -s http://127.0.0.1:21000/__stop; curl -s http://127.0.0.1:21001/__stop; echo
node "$here/list.mjs" "$out/web.jsonl" "$out/webold.jsonl"
exit $((ra + rb))
