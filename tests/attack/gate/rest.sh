# What had no result in the round on 6515b2ad. It changes the machine, so only on a VM. Usage: rest.sh [minutes]
source tests/attack/gate/parts.sh "${1:-25}"
docker load -q < round.tmp/analytics-amd64.tar.gz
part "TURNS, RULE-MEMORY, LARGE-ANSWERS" 8 --image analytics:amd64 --quick --only cases/turns,cases/rule-memory,cases/large-answers
cp deploy/compose.yml compose.before
bash tests/attack/gate/net.sh
GUARD_NET=1 part GUARD 6 --image analytics:amd64 --quick --only cases/guard
cp compose.before deploy/compose.yml
DENSE_ONLY='^(/i/v0/ai/otel/v1/traces: (empty attributes, as many as are allowed, protobuf|empty spans, protobuf)|/i/v1/logs: (a log with attributes \[\]|empty logs, protobuf|empty sources, protobuf|logs \[\])|/i/v1/traces: (1 MB of empty attributes of one span, protobuf|4 MB of empty spans|empty attributes of one span, protobuf|empty events of one span, protobuf|empty spans, protobuf|spans in lists only))$' \
  part "REST OF DENSE" 6 --image analytics:amd64 --quick --only cases/dense
exit "$code"
