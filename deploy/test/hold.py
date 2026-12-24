"""Both ends of hold.sh. `server`: an app that says what it got, and can break off. `client`: checks
what the way of TRAEFIK_HOST does with requests, and that it never sends one twice."""
import asyncio, base64, collections, gzip, hashlib, http.client, http.server, json, os, socket, socketserver, ssl, sys, threading, time

if sys.argv[1] == "server":
    seen, lock = collections.Counter(), threading.Lock()
    class App(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def answer(self):
            if self.path == "/head":
                body = json.dumps({name.lower(): value for name, value in self.headers.items()}).encode()
            elif self.path.startswith("/count/"):
                body = str(seen[self.path[7:]]).encode()
            elif self.headers.get("upgrade") == "websocket":
                key = self.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
                accept = base64.b64encode(hashlib.sha1(key.encode()).digest()).decode()
                self.wfile.write(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n".encode())
                self.wfile.flush()
                while data := self.connection.recv(1000): self.connection.sendall(data[::-1])
                self.close_connection = True
                return
            else:
                size = int(self.headers.get("content-length") or 0)
                if self.path.startswith("/early/"): # Counted when the head is there, before the body.
                    with lock: seen[self.path[1:]] += 1
                    self.connection.shutdown(socket.SHUT_RDWR); self.close_connection = True; return
                data = self.rfile.read(size)
                with lock: seen[self.path[1:]] += 1
                if self.path.startswith("/break/"): # Has read it all, and dies.
                    self.connection.shutdown(socket.SHUT_RDWR); self.close_connection = True; return
                body = json.dumps({"sha": hashlib.sha256(data).hexdigest(), "encoding": self.headers.get("content-encoding"), "size": len(data)}).encode()
            self.send_response(200); self.send_header("content-length", str(len(body))); self.end_headers()
            if self.command != "HEAD": self.wfile.write(body)
        do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = answer
        def log_message(self, *_): pass
    class Server(http.server.ThreadingHTTPServer): request_queue_size = 4096
    Server(("0.0.0.0", 8000), App).serve_forever()

host, port, command, address = sys.argv[2], int(sys.argv[3]), sys.argv[4], os.environ.get("ADDRESS", "127.0.0.1")
context = ssl.create_default_context(cafile=os.environ["CA"]) if os.environ.get("CA") else ssl._create_unverified_context()
# As behind a tunnel: without TLS.
plain = bool(os.environ.get("PLAIN"))
tls = {} if plain else {"ssl": context, "server_hostname": host}
def connect(timeout=30):
    connection = socket.create_connection((address, port), timeout)
    return connection if plain else context.wrap_socket(connection, server_hostname=host)
def call(method, path, body=b"", headers={}, timeout=30):
    connection = http.client.HTTPConnection(host, port, timeout=timeout) if plain else http.client.HTTPSConnection(host, port, timeout=timeout, context=context)
    connection._create_connection = lambda *_: socket.create_connection((address, port), timeout)
    try:
        connection.request(method, path, body, headers)
        answer = connection.getresponse()
        return answer.status, answer.read()
    except OSError as error: return type(error).__name__, b""
    finally: connection.close()
def must(true, text):
    if not true: sys.exit(f"wrong: {text}")

if command == "once":
    # A connection that Traefik keeps from before, and a new one: both kinds break.
    for round in range(20):
        for kind in ("break", "early"):
            for method in ("POST", "PUT", "PATCH", "DELETE"):
                call("GET", "/warm")
                name = f"{kind}/{method}-{round}"
                status, _ = call(method, "/" + name, b"x" * (200_000 if round % 2 else 20))
                must(status == 502, f"{name} was answered with {status}")
                count = int(call("GET", f"/count/{name}")[1])
                must(count == 1, f"{name} came to the app {count} times")
    print("  160 changes that broke off after the app had them: 502, and each came to the app once")
if command == "kinds":
    for name, body, headers in [("small", b"{}", {}), ("gzip", gzip.compress(os.urandom(100) * 5000), {"content-encoding": "gzip"}), ("30 MB", os.urandom(30_000_000), {})]:
        status, answer = call("POST", "/kinds", body, headers)
        answer = json.loads(answer or b"{}")
        must(status == 200 and answer["sha"] == hashlib.sha256(body).hexdigest() and answer["encoding"] == headers.get("content-encoding"), f"{name}: {status} {answer}")
    it = connect()
    it.sendall(f"GET /live HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {base64.b64encode(os.urandom(16)).decode()}\r\n\r\n".encode())
    must(b" 101 " in it.recv(1000), "no websocket")
    for text in (b"abc", b"hello"):
        it.sendall(text); must(it.recv(100) == text[::-1], "the websocket gives something else")
    print("  small, gzip and 30 MB bodies arrive unchanged; a websocket works in both directions")
if command == "head":
    head = json.loads(call("GET", "/head", headers={"cf-connecting-ip": "198.51.100.7", "x-forwarded-for": "6.6.6.6"})[1])
    must(head.get("cf-connecting-ip") == "198.51.100.7", f"the header of the tunnel did not arrive: {head}")
    must(head.get("x-forwarded-for", "6.6.6.6").count(",") == 0 and "6.6.6.6" not in head["x-forwarded-for"], f"Traefik passes on what strangers say: {head}")
    print(f"  the app sees the header of the tunnel, and {head['x-forwarded-for']} as the end of it")
if command == "each":
    # For a limit of one request for each visitor: one that does not end is in the way of its own visitor only.
    held = connect()
    held.sendall(f"POST /slow HTTP/1.1\r\nHost: {host}\r\nCF-Connecting-IP: 198.51.100.7\r\nContent-Length: 100000\r\n\r\nx".encode())
    time.sleep(1)
    same, other = (call("GET", "/warm", headers={"cf-connecting-ip": visitor})[0] for visitor in ("198.51.100.7", "198.51.100.8"))
    held.close()
    must((same, other) == (503, 200), f"the same visitor got {same}, another one {other}")
    # Nobody else asks for these. Traefik would for the page of a refusal if its service was the app: for the
    # path in `query`, or for / without one.
    for page in ("_health", ""):
        asked = int(call("GET", f"/count/{page}", headers={"cf-connecting-ip": "198.51.100.8"})[1])
        must(asked == 0, f"{asked} refusals were work for the app, at /{page}")
if command == "away":
    # The app is not there at all. By calculation 9 to 11 s; more for a slow machine.
    answers, lock = [], threading.Lock()
    def one():
        begin = time.time(); status, _ = call("POST", "/away", b"{}")
        with lock: answers.append((time.time() - begin, status))
    threads = [threading.Thread(target=one) for _ in range(30)]
    for thread in threads: thread.start()
    for thread in threads: thread.join()
    answers.sort()
    print(f"  without an app, requests were given up after {answers[0][0]:.1f} to {answers[-1][0]:.1f} s")
    must({status for _, status in answers} == {502} and answers[0][0] > 7 and answers[-1][0] < 14, f"answers {collections.Counter(status for _, status in answers)}")
if command == "certificate":
    print(hashlib.sha256(connect().getpeercert(True)).hexdigest())
if command == "slow":
    # Connections that say that much comes, and send a byte a second, for 25 s.
    async def slow(count):
        answers, held, end = collections.Counter(), [0, 0], time.time() + 25
        async def one():
            while time.time() < end:
                writer = None
                try:
                    reader, writer = await asyncio.wait_for(asyncio.open_connection(address, port, **tls), 15)
                    writer.write(f"POST /slow HTTP/1.1\r\nHost: {host}\r\nContent-Length: 100000\r\n\r\n".encode())
                    held[0] += 1; held[1] = max(held)
                    try:
                        while time.time() < end:
                            writer.write(b"x"); await writer.drain()
                            try:
                                line = await asyncio.wait_for(reader.readline(), 1)
                                answers[line.split(b" ")[1].decode() if line else "closed"] += 1
                                break
                            except TimeoutError: pass
                    finally: held[0] -= 1
                except (OSError, TimeoutError) as error: answers[type(error).__name__] += 1
                if writer: writer.close()
                await asyncio.sleep(0.5)
        await asyncio.gather(*(one() for _ in range(count)))
        print(f"  {count} slow connections: at most {held[1]} open, answers {dict(answers)}")
    asyncio.run(slow(int(sys.argv[5])))
if command == "normal":
    # Ten clients, for 12 s.
    normal, slowest, lock, stop = collections.Counter(), [0.0], threading.Lock(), time.time() + 12
    def good():
        while time.time() < stop:
            begin = time.time(); status, _ = call("POST", "/normal", b"x" * 1000)
            with lock: normal[status] += 1; slowest[0] = max(slowest[0], time.time() - begin)
            time.sleep(0.1)
    threads = [threading.Thread(target=good) for _ in range(10)]
    for thread in threads: thread.start()
    for thread in threads: thread.join()
    print(f"  normal requests of others: {dict(normal)}, the slowest {slowest[0]:.1f} s")
    if len(sys.argv) > 5: must(set(normal) == {200} and slowest[0] < 5, "others suffer")
if command == "burst":
    # One server that sends 500 requests a second, for 10 s, and tries again as posthog-node does.
    async def burst():
        first, last, away, lost = collections.Counter(), collections.Counter(), [], []
        async def post():
            writer = None
            try:
                reader, writer = await asyncio.wait_for(asyncio.open_connection(address, port, **tls), 10)
                writer.write(f"POST /burst HTTP/1.1\r\nHost: {host}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}".encode())
                return (await asyncio.wait_for(reader.readline(), 20)).split(b" ")[1].decode()
            except (OSError, TimeoutError, IndexError) as error: return type(error).__name__
            finally:
                if writer: writer.close()
        async def one():
            tries = []
            for attempt in range(4):
                if attempt: await asyncio.sleep(3)
                sent = time.time() - begin
                answer = await post()
                tries.append(f"{sent:.1f}-{time.time() - begin:.1f} s {answer}")
                if not attempt:
                    first[answer] += 1
                    if answer != "200": away.append(sent)
                if answer == "200": break
            else: lost.append(", ".join(tries))
            last[answer] += 1
        begin, work = time.time(), []
        for n in range(5000):
            work.append(asyncio.create_task(one()))
            await asyncio.sleep(max(0, begin + n / 500 - time.time()))
        await asyncio.gather(*work)
        print(f"  5000 requests in {n / 500:.0f} s from one address: at first {dict(first)}, in the end {dict(last)}")
        if away: print(f"  first tries failed from {min(away):.1f} to {max(away):.1f} s")
        for one_lost in lost[:5]: print(f"  lost, its tries: {one_lost}")
        must(set(last) == {"200"}, "requests are lost, although they were tried again")
    asyncio.run(burst())
