#!/usr/bin/env bash
# The gate shares its connections to the app among clients. Whatever one of them does (a
# body that is refused before its end, a client that leaves in the middle, "Connection:
# close", long pauses), the events of the others arrive, once. Usage: gate.sh <image>
source "$(dirname "$0")/lib.sh"
begin gate 22480
printf 'GATE_BIND=127.0.0.1:22481\n' > "$DIR/.env"
quietly analytics install --image "$1" --bind "127.0.0.1:$PORT" --url "$URL"
python3 "$ROOT/deploy/test/real.py" "$URL" "$WORK/session" signup
token=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[2])' "$WORK/session")
cat > "$WORK/client.py" <<'P'
import collections, http.client, json, os, socket, sys, threading, time, uuid
token, path = sys.argv[1:]
end, lock, answers, sent = time.time() + 55, threading.Lock(), collections.defaultdict(collections.Counter), open(path, "w")
def body(size=0):
    id = str(uuid.uuid4())
    return id, json.dumps({"api_key": token, "batch": [{"event": "gate", "distinct_id": "gate", "uuid": id, "properties": {"text": "x" * size}}]}).encode()
def good(kind, pause, headers={}, size=0):
    connection = None
    while time.time() < end:
        connection = connection or http.client.HTTPConnection("127.0.0.1", 22481, timeout=30)
        id, data = body(size)
        try:
            connection.request("POST", "/batch/", data, {"content-type": "application/json", **headers})
            answer = connection.getresponse()
            answer.read()
            status = answer.status
            if answer.will_close: connection = None
        except (OSError, http.client.HTTPException) as error: status, connection = type(error).__name__, None
        with lock:
            answers[kind][status] += 1
            if status == 200: sent.write(f"0 {id}\n")
        time.sleep(pause)
def bad(kind, length, part, wait):
    """Says that `length` bytes come, sends `part` of them, and reads an answer or leaves."""
    while time.time() < end:
        status = "left"
        try:
            with socket.create_connection(("127.0.0.1", 22481), timeout=10) as it:
                it.sendall(f"POST /batch/ HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {length}\r\n\r\n".encode())
                left = part
                try:
                    while left > 0: left -= it.send(b"x" * min(left, 65536))
                except OSError: pass
                if wait: status = it.recv(100).split(b" ")[1].decode()
        except (OSError, IndexError) as error: status = type(error).__name__
        with lock: answers[kind][status] += 1
        time.sleep(0.05)
work = [(good, "small", 0.01)] * 12 + [(good, "closes", 0.02, {"connection": "close"})] * 4 + [(good, "200 KB", 0.05, {}, 200_000)] * 2
# Around the 20 s after which the gate ends an idle connection, and the 30 s of the app.
work += [(good, "pauses", pause) for pause in (4.9, 5, 9.9, 10, 19.8, 19.9, 20, 20.1, 25, 29.9, 30)]
work += [(bad, "too large", 200_000_000, 200_000_000, True), (bad, "not JSON", 100_000, 100_000, True)] * 3
work += [(bad, "leaves", 1_000_000, 300_000, False), (bad, "leaves at once", 5_000, 10, False)] * 3
threads = [threading.Thread(target=function, args=arguments) for function, *arguments in work]
for thread in threads: thread.start()
for thread in threads: thread.join()
for kind, counts in answers.items(): print(f"  {kind}: {dict(counts)}")
wrong = {kind: dict(answers[kind]) for kind in ("small", "closes", "200 KB", "pauses") if set(answers[kind]) != {200}}
sys.exit(f"events were refused: {wrong}" if wrong else None)
P
python3 "$WORK/client.py" "$token" "$WORK/acked" || fail 'others suffer from bad requests'
for _ in {1..60}; do
  waits=$(comm -23 <(cut -d' ' -f2 "$WORK/acked" | sort) <(ch -q "SELECT DISTINCT toString(uuid) FROM events WHERE event = 'gate'" | sort) | wc -l)
  if [[ $waits == 0 ]]; then break; fi
  sleep 1
done
stored "$WORK/acked"
[[ $(ch -q "SELECT count() - uniqExact(uuid) FROM events FINAL WHERE event = 'gate'") == 0 ]] || fail 'events are there twice'
check "$(wc -l < "$WORK/acked") events arrived once, next to clients that break off"
[[ $(docker inspect -f '{{.State.OOMKilled}} {{.RestartCount}}' "$(service gate)") == 'false 0' ]] || fail 'the gate ended'
