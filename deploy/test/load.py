#!/usr/bin/env python3
"""Sends events until SIGTERM and writes "time id" for each that was accepted.
Usage: load.py <url> <file> [threads]"""
import http.client, json, signal, sys, threading, time, uuid
from datetime import datetime, timezone

url, path = sys.argv[1].removeprefix("http://"), sys.argv[2]
stop, lock, slowest, failed = threading.Event(), threading.Lock(), [0.0], [0]
signal.signal(signal.SIGTERM, lambda *_: stop.set())


def send(number, out):
    connection = None
    while not stop.is_set():
        at = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%S.%f")
        events = [{"uuid": str(uuid.uuid4()), "distinct_id": f"user-{i * number % 500}", "at": at} for i in range(10)]
        start = time.time()
        try:
            connection = connection or http.client.HTTPConnection(url, timeout=30)
            connection.request("POST", "/e/", json.dumps(events))
            response = connection.getresponse()
            response.read()
            accepted = response.status == 200
        except (OSError, http.client.HTTPException):
            connection, accepted = None, False
        end = time.time()
        with lock:
            slowest[0] = max(slowest[0], end - start)
            if accepted:
                out.writelines(f"{end:.3f} {event['uuid']}\n" for event in events)
            else:
                failed[0] += 1
        stop.wait(0.05)


with open(path, "a") as out:
    threads = [threading.Thread(target=send, args=(n + 1, out)) for n in range(int((sys.argv[3:] or [4])[0]))]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
print(f"slowest request {slowest[0] * 1000:.0f} ms, {failed[0]} failed")
