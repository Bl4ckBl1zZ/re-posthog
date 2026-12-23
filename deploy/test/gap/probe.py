"""What a client sees that never tries again: a new connection every 50 ms through each
address. Certificates are only checked with CA=<file>. Usage: probe.py <token> <file> <name>=<url>..."""
import http.client, json, os, signal, ssl, sys, threading, time, urllib.parse, uuid

token, path, *ways = sys.argv[1:]
context = ssl.create_default_context(cafile=os.environ["CA"]) if os.environ.get("CA") else ssl._create_unverified_context()
stop, out, lock = threading.Event(), open(path, "a", buffering=1), threading.Lock()
signal.signal(signal.SIGTERM, lambda *_: stop.set())
def one(name, url, n):
    parts, begin = urllib.parse.urlsplit(url), time.time()
    body = json.dumps({"api_key": token, "batch": [{"event": "gap", "distinct_id": "probe", "uuid": str(uuid.uuid4()), "properties": {"way": f"{name}-probe", "n": n}}]})
    try:
        connection = (http.client.HTTPSConnection(parts.hostname, parts.port, timeout=40, context=context)
                      if parts.scheme == "https" else http.client.HTTPConnection(parts.hostname, parts.port, timeout=40))
        connection.request("POST", "/batch/", body, {"content-type": "application/json"})
        response = connection.getresponse()
        answer = response.status
        if who := response.getheader("x-who"): answer = f"{answer}-{who}"
        connection.close()
    except OSError as error: answer = type(error).__name__
    except http.client.HTTPException as error: answer = type(error).__name__
    with lock: out.write(f"probe {name} {int(begin * 1000)} {answer} {int((time.time() - begin) * 1000)}\n")
def send(way):
    name, url = way.split("=", 1)
    n = 0
    while not stop.is_set():
        threading.Thread(target=one, args=(name, url, n)).start()
        n += 1
        time.sleep(0.05)
threads = [threading.Thread(target=send, args=(way,)) for way in ways]
for thread in threads: thread.start()
for thread in threads: thread.join()
