# The second half: the rescue of a stuck server, values that are repeated in memory, and requests that the server sends.
# It changes the firewall and addresses of the machine, so only on a VM. Usage: two.sh [minutes]
source tests/attack/gate/parts.sh "${1:-55}"
# Both files have the same tag inside. The new one is last and keeps it.
docker load -q < round.tmp/old-analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:old
docker load -q < round.tmp/analytics-amd64.tar.gz && docker tag analytics:amd64 rescue:new
for image in old new; do docker run --rm "rescue:$image" version; done
export RESCUE_IMAGE=rescue:new
RESCUE_KIND=events part "RESCUE events" 11 --image rescue:old --quick --only cases/rescue
RESCUE_KIND=logs part "RESCUE logs" 11 --image rescue:old --quick --only cases/rescue
# The firewall keeps deliveries from the listener of the case.
sudo iptables -I INPUT 1 -j ACCEPT
REPEATED_ONLY='4 KB on one person' part "REPEATED one, two and four at once" 12 --image analytics:amd64 --quick --only cases/repeated
REPEATED_ONLY='^(?!.*4 KB on one person)' part "REPEATED others" 15 --image analytics:amd64 --quick --only cases/repeated
# The commands of docs/operations.md for an app that is stuck, as they are written there.
RESCUE_KIND=page part "RESCUE page" 9 --image rescue:old --quick --only cases/rescue
# Last, since it changes how the app finds names.
bash tests/attack/gate/net.sh
GUARD_NET=1 part GUARD 5 --image analytics:amd64 --quick --only cases/guard
exit "$code"
