# Only the values that are repeated in memory. It opens the firewall of the machine, so only on a VM. Usage: repeated.sh [minutes]
source tests/attack/gate/parts.sh "${1:-25}"
docker load -q < round.tmp/analytics-amd64.tar.gz
# The firewall keeps deliveries from the listener of the case.
sudo iptables -I INPUT 1 -j ACCEPT
REPEATED_ONLY='4 KB on one person' part "REPEATED one, two and four at once" 12 --image analytics:amd64 --quick --only cases/repeated
REPEATED_ONLY='^(?!.*4 KB on one person)' part "REPEATED others" 12 --image analytics:amd64 --quick --only cases/repeated
exit "$code"
