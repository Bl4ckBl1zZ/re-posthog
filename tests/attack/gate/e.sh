# The rescue of a stuck server. Before, in Git Bash on the PC:
#   tools/round take 7b5c74cae4aab481c16e993bea90db801845c391 analytics-amd64.tar.gz
#   mv round.tmp/analytics-amd64.tar.gz round.tmp/old-analytics-amd64.tar.gz
#   tools/round take <final commit> loadgen loadcheck analytics-amd64.tar.gz
set -u
export BUILT=$PWD/round.tmp
# Both files have the same tag inside.
docker load -q < round.tmp/old-analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:old
docker load -q < round.tmp/analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:new
for image in old new; do docker run --rm "rescue:$image" version; done
for kind in events logs; do
  echo "== RESCUE $kind"
  RESCUE_IMAGE=rescue:new RESCUE_KIND=$kind timeout 26m bash tools/test/run attack --seed 1 --image rescue:old --quick --only cases/rescue 2>&1 | stdbuf -oL cut -c1-700
done
