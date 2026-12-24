# Only the rescue of two.sh. Usage: rescue.sh [minutes]
source tests/attack/gate/parts.sh "${1:-15}"
docker load -q < round.tmp/old-analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:old
docker load -q < round.tmp/analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:new
for image in old new; do docker run --rm "rescue:$image" version; done
export RESCUE_IMAGE=rescue:new
RESCUE_KIND=events part "RESCUE events" 8 --image rescue:old --quick --only cases/rescue
RESCUE_KIND=logs part "RESCUE logs" 7 --image rescue:old --quick --only cases/rescue
RESCUE_KIND=page part "RESCUE page" 9 --image rescue:old --quick --only cases/rescue
exit "$code"
