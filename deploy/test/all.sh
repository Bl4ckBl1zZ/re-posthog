#!/usr/bin/env bash
# All tests of the scripts, at the same time, on ports 22410-22489. TESTS names some,
# name:argument for a part of one.
set -euo pipefail
cd "$(dirname "$0")/../.."
shellcheck -x -P SCRIPTDIR deploy/analytics deploy/*.sh deploy/test/*.sh
# Docker Hub limits pulls. STANDIN_BASE names another registry with the same images.
base=()
image=$(sed -n 's/^FROM //p' deploy/test/standin.Dockerfile)
if [[ -n ${STANDIN_BASE:-} ]]; then base=(--build-context "$image=docker-image://$STANDIN_BASE/$image"); fi
build() { docker build -q --label job=rewrite --label lane=pack -f deploy/test/standin.Dockerfile "${base[@]}" "$@" . > /dev/null; }
build -t standin:1
build --build-arg VERSION=2 -t standin:2
build --build-arg VERSION=3 --build-arg BROKEN=1 -t standin:broken
out=$(mktemp -d)
read -ra tests <<< "${TESTS:-install update backup s3 faults switch:1 switch:2 switch:3 switch:4 ingest migrate}"
pids=() failed=0
for name in "${tests[@]}"; do (start=$SECONDS; code=0; IFS=: read -ra words <<< "$name"; bash "deploy/test/${words[0]}.sh" "${words[@]:1}" || code=$?; echo "$name took $((SECONDS - start)) s"; exit $code) > "$out/$name" 2>&1 & pids+=($!); done
for i in "${!tests[@]}"; do
  wait "${pids[i]}" || failed=1
  cat "$out/${tests[i]}"
done
if ((failed)); then exit 1; fi
echo "all passed in $SECONDS s"
