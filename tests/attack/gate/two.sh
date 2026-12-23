# The second half: values that are repeated in memory, the rescue of a stuck server, and requests that the server sends.
# It changes the firewall and addresses of the machine, so only on a VM.
set -uo pipefail
code=0
export BUILT=$PWD/round.tmp
# Both files have the same tag inside. The new one is last and keeps it.
docker load -q < round.tmp/old-analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:old
docker load -q < round.tmp/analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:new
for image in old new; do docker run --rm "rescue:$image" version; done
# The firewall keeps deliveries from the listener of the case.
sudo iptables -I INPUT 1 -j ACCEPT
echo "== REPEATED"; timeout 20m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/repeated 2>&1 | stdbuf -oL cut -c1-700 || code=1
# `page`: the commands of docs/operations.md for an app that is stuck, as they are written there.
for kind in events logs page; do
  limit=11m
  if [[ $kind == page ]]; then limit=9m; fi
  echo "== RESCUE $kind"
  RESCUE_IMAGE=rescue:new RESCUE_KIND=$kind timeout $limit bash tools/test/run attack --seed 1 --image rescue:old --quick --only cases/rescue 2>&1 | stdbuf -oL cut -c1-700 || code=1
done
# Last, since it changes how the app finds names.
bash tests/attack/gate/net.sh
echo "== GUARD"; GUARD_NET=1 timeout 5m bash tools/test/run attack --seed 1 --image analytics:amd64 --quick --only cases/guard 2>&1 | stdbuf -oL cut -c1-900 || code=1
exit "$code"
