"""posthog-python with its own settings, ten events a second through each address.
Usage: python.py <token> <file> <name>=<url>..."""
import logging, signal, sys, threading, time
from posthog import Posthog

logging.disable(logging.CRITICAL)
token, path, *ways = sys.argv[1:]
stop, out, lock = threading.Event(), open(path, "a", buffering=1), threading.Lock()
signal.signal(signal.SIGTERM, lambda *_: stop.set())
def say(*words):
    with lock: out.write(" ".join(map(str, words)) + "\n")
def send(way):
    name, url = way.split("=", 1)
    client = Posthog(token, host=url, on_error=lambda *_: say("error", f"{name}-python", int(time.time() * 1000)))
    n = 0
    while not stop.is_set():
        client.capture("gap", distinct_id=f"python-{n}", properties={"way": f"{name}-python", "n": n})
        say("sent", f"{name}-python", n, int(time.time() * 1000))
        n += 1
        time.sleep(0.1)
    client.shutdown()
threads = [threading.Thread(target=send, args=(way,)) for way in ways]
for thread in threads: thread.start()
while any(thread.is_alive() for thread in threads): time.sleep(0.2)
