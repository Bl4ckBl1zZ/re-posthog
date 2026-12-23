"""A proxy that breaks things on purpose, to prove that the runner finds it.

    python3 -I faulty_proxy.py --target http://127.0.0.1:20700 --port 20710 --fault drop

It answers like a healthy server. What it broke is printed and kept in `broken`.
"""

import argparse
import gzip
import http.server
import json
import pathlib
import sys
import threading
import time
import urllib.error
import urllib.request
import uuid

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))   # python3 -I leaves it out

from collect import OPENER, checked

FAULTS = ("none", "drop", "duplicate", "timestamp", "swap", "property", "flag")
CAPTURE = ("/batch", "/e", "/i/v0/e", "/capture")
EVERY = 97  # one of so many ordinary events


class Proxy(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self, target, fault, port=0):
        if fault not in FAULTS:
            raise ValueError(f"unknown fault {fault}")
        self.target, self.fault = checked(target), fault
        super().__init__(("127.0.0.1", port), Handler)
        self.broken = []
        self.lock = threading.Lock()
        self.claims, self.held = {}, []
        self.url = f"http://127.0.0.1:{self.server_address[1]}"

    def __enter__(self):
        threading.Thread(target=self.serve_forever, daemon=True).start()
        return self

    def __exit__(self, *_):
        self.shutdown()
        self.server_close()

    def change(self, body):
        """Applies the fault to a capture body. Returns bodies to send afterwards."""
        later, events = [], []
        for event in body["batch"]:
            number = event["properties"].get("n", 0)
            ordinary = number % EVERY == 0 and number > 0 and event["event"] in ("$pageview", "$autocapture", "item viewed", "purchase")
            if self.fault == "swap" and event["event"] == "$identify":
                # Two people claim one id. Hold the first claim until the second passed.
                anon = event["properties"]["$anon_distinct_id"]
                if "~shared-" in anon:
                    if anon not in self.claims:
                        self.claims[anon] = event
                        self.held.append(anon)
                        continue
                    if anon in self.held:
                        self.held.remove(anon)
                        later.append({**body, "batch": [self.claims[anon]]})
                        self.broken.append(number)
            elif ordinary and self.fault == "drop":
                self.broken.append(number)
                continue
            elif ordinary and self.fault == "duplicate":
                self.broken.append(number)
                events.append({**event, "uuid": str(uuid.uuid4())})
            elif ordinary and self.fault == "timestamp" and "timestamp" in event:
                self.broken.append(number)
                hour = int(event["timestamp"][11:13])
                event = {**event, "timestamp": f"{event['timestamp'][:11]}{(hour + 1) % 24:02}{event['timestamp'][13:]}"}
            elif ordinary and self.fault == "property":
                self.broken.append(number)
                event = {**event, "properties": {**event["properties"], "$browser": "Unknown"}}
            events.append(event)
        body["batch"] = events
        return later


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server: Proxy

    def handle_any(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        path = self.path.split("?")[0].rstrip("/")
        later = []
        if self.command == "POST" and path in CAPTURE and self.server.fault not in ("none", "flag"):
            data = json.loads(gzip.decompress(body) if self.headers.get("Content-Encoding") == "gzip" else body)
            with self.server.lock:
                later = self.server.change(data)
            if not data["batch"]:
                return self.answer(200, b'{"status":"Ok"}')
            status, answer = self.forward(json.dumps(data, ensure_ascii=False).encode(), changed=True)
            for late in later:
                time.sleep(0.5)   # so that the server really handles it afterwards
                self.wait_and_send(late)
            return self.answer(status, answer)
        status, answer = self.forward(body)
        if self.server.fault == "flag" and path == "/flags" and status == 200:
            data = json.loads(answer)
            for key, flag in data["flags"].items():
                if key.endswith("_pro"):
                    flag["enabled"] = not flag["enabled"]
                    self.server.broken.append(key)
            answer = json.dumps(data).encode()
        self.answer(status, answer)

    def wait_and_send(self, body):
        # PostHog handles different distinct ids at the same time, so a moment
        # apart is not enough to be in order.
        time.sleep(3)
        self.forward(json.dumps(body, ensure_ascii=False).encode(), changed=True)

    def forward(self, body, changed=False):
        skip = {"host", "content-length", "connection", "accept-encoding"} | ({"content-encoding"} if changed else set())
        headers = {key: value for key, value in self.headers.items() if key.lower() not in skip}
        request = urllib.request.Request(self.server.target + self.path, data=body or None, method=self.command, headers=headers)
        try:
            with OPENER.open(request, timeout=300) as response:
                return response.status, response.read()
        except urllib.error.HTTPError as error:
            return error.code, error.read()
        except urllib.error.URLError as error:
            return 502, str(error).encode()

    def answer(self, status, body):
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    do_GET = do_POST = do_PATCH = do_DELETE = do_PUT = handle_any

    def log_message(self, *_):
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--target", required=True)
    parser.add_argument("--port", type=int, default=20710)
    parser.add_argument("--fault", choices=FAULTS, required=True)
    args = parser.parse_args()
    with Proxy(args.target, args.fault, args.port) as proxy:
        print(f"{proxy.url} -> {args.target}, fault: {args.fault}", flush=True)
        try:
            threading.Event().wait()
        except KeyboardInterrupt:
            print(f"broken: {proxy.broken}")


if __name__ == "__main__":
    main()
