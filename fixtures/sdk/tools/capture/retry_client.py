"""Started by retry_probe.mjs."""
import logging, sys, threading, time, urllib.request
from posthog import Posthog

base, names, label = sys.argv[1:]
logging.disable(logging.CRITICAL)


def probe(name):
    host = f"{base}/~{label}_{name}"
    ph = Posthog("phc_fixture_project_token", host=host, flush_interval=0.2)
    cap = (lambda e: ph.capture("user-1", e)) if label == "python3" else (lambda e: ph.capture(e, distinct_id="user-1"))
    cap("probe")
    time.sleep(0.5)
    ph.flush() if label == "python3" else ph.flush(timeout_seconds=150)
    time.sleep(1)
    urllib.request.urlopen(host + "/__recover").read()
    cap("second")
    ph.shutdown()


threads = [threading.Thread(target=probe, args=(n,)) for n in names.split(",")]
[t.start() for t in threads]
[t.join() for t in threads]
