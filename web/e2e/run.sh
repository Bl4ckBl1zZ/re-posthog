#!/bin/sh
# Chrome aborts requests, also to this machine, whenever a network interface comes or goes, such as when some
# container starts. A network of its own keeps the tests out of that, and their ports free.
if unshare -rn ip link set lo up 2>/dev/null; then
  exec unshare -rn sh -c '
    ip link set lo up
    # Without a second interface the browser believes that it is offline.
    ip link add test0 type dummy && ip link set test0 addrgenmode none && ip addr add 10.0.0.1/24 dev test0 && ip link set test0 up
    exec "$@"' sh playwright test "$@"
fi
exec playwright test "$@"
