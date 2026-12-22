#!/usr/bin/env python3
"""A small stand-in for the server, with what backup and restore depend on.

It follows the rules of crates/core/src/log.rs: an fsynced log with offsets that
are never used twice, a position per consumer, prepared batches, insert tokens
with the log's id, and segments that go away once they are processed.
"""
import glob, http.client, json, os, sys, threading, time, urllib.parse, uuid, zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG, BLOBS = "/data/log", "/data/blobs"
SEGMENT = 500  # records
KEEP = int(os.environ.get("KEEP_SEGMENTS", "2"))
DELAY = float(os.environ.get("INGEST_DELAY", "0.5"))
NAMESPACE = uuid.UUID("5d3b2a10-0000-4000-8000-000000000000")


def write_durably(path, data):
    with open(path + ".tmp", "wb") as file:
        file.write(data)
        os.fsync(file.fileno())
    os.replace(path + ".tmp", path)
    folder = os.open(os.path.dirname(path), os.O_RDONLY)
    os.fsync(folder)
    os.close(folder)


class Log:
    def __init__(self, root=LOG, make_id=True):
        self.root, self.lock = root, threading.Condition()
        os.makedirs(f"{root}/events", exist_ok=True)
        if make_id and not os.path.exists(f"{root}/id"):
            write_durably(f"{root}/id", uuid.uuid4().hex.encode())
        self.id = open(f"{root}/id").read() if make_id else None
        self.committed, self.prepared = 0, None
        if os.path.exists(f"{root}/position"):
            self.committed, self.prepared = json.load(open(f"{root}/position"))
        self.records, self.first = [], None
        for path in self.segments():
            start = int(os.path.basename(path)[:-4])
            if self.first is None:
                self.first = start
            assert start == self.first + len(self.records), f"gap in the log before {path}"
            good = 0
            for line in open(path, "rb"):
                crc, _, body = line.rstrip(b"\n").partition(b" ")
                if not line.endswith(b"\n") or int(crc, 16) != zlib.crc32(body):
                    assert path == self.segments()[-1], f"bad record inside {path}"
                    print("cut off a torn record", flush=True)
                    os.truncate(path, good)
                    break
                good += len(line)
                self.records.append(json.loads(body))
        self.first = self.first or 0
        end = max(self.prepared or 0, self.committed)
        assert self.end >= end or not self.records, f"the log ends at {self.end}, before {end}"
        if self.end < end:
            self.first = end
        self.file = None

    @property
    def end(self):
        return self.first + len(self.records)

    def segments(self):
        return sorted(glob.glob(f"{self.root}/events/*.log"))

    def append(self, records):
        with self.lock:
            if self.file is None or self.written >= SEGMENT:
                self.file, self.written = open(f"{self.root}/events/{self.end:020}.log", "ab"), 0
            for record in records:
                body = json.dumps(record).encode()
                self.file.write(b"%08x %s\n" % (zlib.crc32(body), body))
            self.file.flush()
            os.fsync(self.file.fileno())
            self.written += len(records)
            self.records += records

    def position(self, committed, prepared):
        write_durably(f"{self.root}/position", json.dumps([committed, prepared]).encode())
        self.committed, self.prepared = committed, prepared

    def trim(self):
        with self.lock:
            segments = self.segments()
            done = [a for a, b in zip(segments, segments[1:]) if int(os.path.basename(b)[:-4]) <= self.committed]
            for path in done[: max(0, len(done) - KEEP)]:
                first = int(os.path.basename(segments[segments.index(path) + 1])[:-4])
                os.remove(path)
                self.records, self.first = self.records[first - self.first:], first


def clickhouse(sql, data=b"", **settings):
    url = urllib.parse.urlparse(os.environ["CLICKHOUSE_URL"])
    connection = http.client.HTTPConnection(url.hostname, url.port, timeout=60)
    query = urllib.parse.urlencode({"query": sql, "database": "analytics", **settings})
    connection.request("POST", "/?" + query, data, {
        "X-ClickHouse-User": os.environ["CLICKHOUSE_USER"], "X-ClickHouse-Key": os.environ["CLICKHOUSE_PASSWORD"]})
    response = connection.getresponse()
    body = response.read().decode()
    if response.status != 200:
        raise RuntimeError(body)
    return body


def migrate(postgres):
    with postgres, postgres.cursor() as cursor:
        cursor.execute("SELECT to_regclass('persons')")
        if cursor.fetchone()[0] is None:
            for path in sorted(glob.glob("/migrations/postgres/*.sql")):
                cursor.execute(open(path).read())
    for path in sorted(glob.glob("/migrations/clickhouse/*.sql")):
        lines = [line for line in open(path) if not line.strip().startswith("--")]
        for statement in "".join(lines).split(";"):
            if statement.strip():
                clickhouse(statement)


def process(log, postgres, start, batch):
    """Persons, recordings, their index and the events, all repeatable."""
    with postgres, postgres.cursor() as cursor:
        for person in sorted({record["distinct_id"] for record in batch}):
            cursor.execute("INSERT INTO persons (team_id, uuid, created_at) VALUES (1, %s, now()) ON CONFLICT DO NOTHING",
                           (str(uuid.uuid5(NAMESPACE, person)),))
    token = f"{log.id}:events:{start}-{start + len(batch)}"
    blocks, now = [], time.time_ns() // 1000
    for offset, record in enumerate(batch, start):
        if offset % 10 == 0:
            key = f"replay/2026-12-22/{log.id[:8]}-{offset}"
            os.makedirs(f"{BLOBS}/replay/2026-12-22", exist_ok=True)
            write_durably(f"{BLOBS}/{key}", record["uuid"].encode() * 50)
            blocks.append(json.dumps({"team_id": 1, "session_id": record["uuid"], "block_id": record["uuid"],
                                      "location": key, "length": 1800, "version": now}))
    if blocks:
        clickhouse("INSERT INTO replay_blocks FORMAT JSONEachRow", "\n".join(blocks).encode(), insert_deduplication_token=token)
    rows = [json.dumps({"team_id": 1, "uuid": record["uuid"], "event": "test", "distinct_id": record["distinct_id"],
                        "timestamp": record["at"], "created_at": record["at"], "properties": "{}",
                        "person_id": str(uuid.uuid5(NAMESPACE, record["distinct_id"])), "version": now})
            for record in batch]
    clickhouse("INSERT INTO events FORMAT JSONEachRow", "\n".join(rows).encode(), insert_deduplication_token=token)


def ingest(log, state):
    import psycopg2
    postgres = None
    while not state["stop"].is_set():
        try:
            if postgres is None or postgres.closed:
                postgres = psycopg2.connect(os.environ["DATABASE_URL"])
                migrate(postgres)
                state["ready"] = not os.environ.get("BROKEN")
            start = log.committed
            end = log.prepared or min(log.end, start + 400)
            if end > start:
                log.position(start, end)
                process(log, postgres, start, log.records[start - log.first:end - log.first])
                log.position(end, None)
                log.trim()
            state["stop"].wait(DELAY)
        except Exception as error:
            print("ingest:", repr(error)[:300], flush=True)
            state["ready"] = False
            if postgres:
                postgres.close()
            state["stop"].wait(1)


def serve():
    import signal
    log, state = Log(), {"stop": threading.Event(), "ready": False}

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def answer(self, status, body):
            body = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self):
            if self.path == "/_ready":
                self.answer(200 if state["ready"] else 503, {})
            elif self.path == "/state":
                self.answer(200, {"id": log.id, "first": log.first, "committed": log.committed, "end": log.end,
                                  "version": os.environ["VERSION"], "peer": self.client_address[0]})
            else:
                self.answer(200 if self.path == "/_health" else 404, {"version": os.environ["VERSION"]})

        def do_POST(self):
            log.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
            self.answer(200, {})

        def handle(self):
            try:
                super().handle()
            except ConnectionError:
                pass

        def log_message(self, *_):
            pass

    server = ThreadingHTTPServer(("0.0.0.0", 8000), Handler)
    worker = threading.Thread(target=ingest, args=(log, state))
    worker.start()

    def stop(*_):
        state["stop"].set()
        threading.Thread(target=server.shutdown).start()

    signal.signal(signal.SIGTERM, stop)
    server.serve_forever()
    worker.join()


def reset(copy):
    """Moves ingestion back to the position in a copy of the log."""
    log, old = Log(make_id=False), Log(copy, make_id=False)
    if not log.first <= old.committed <= log.end:
        sys.exit(f"the log has {log.first}..{log.end}, the backup needs it from {old.committed}")
    log.position(old.committed, None)


match sys.argv[1:]:
    case ["serve"]:
        serve()
    case ["health"]:
        connection = http.client.HTTPConnection("127.0.0.1", 8000, timeout=3)
        connection.request("GET", "/_health")
        sys.exit(0 if connection.getresponse().status == 200 else 1)
    case ["log", "reset", "--to-copy", copy]:
        reset(copy)
    case _:
        sys.exit("unknown command")
