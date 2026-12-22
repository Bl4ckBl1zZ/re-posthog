"""Encodes a few made-up recordings in every PostHog storage format, plus expected.json. Same output on every run.

v2 follows the code at the reference commit. v1, LTS and ClickHouse chunks follow earlier releases and are
UNVERIFIED (docs/compat/migration/05-recordings.md).
"""

import base64
import gzip
import json
import shutil
import sys
from pathlib import Path

import cramjam

T0 = 1_760_000_000_000  # 2025-10-09T08:53:20Z
CV = "2024-10"


def dumps(value) -> str:
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def gz(raw: bytes) -> bytes:
    return gzip.compress(raw, mtime=0)


def packed(value, how: str) -> str:
    raw = dumps(value).encode()
    return (gz(raw) if how == "gzip" else bytes(cramjam.zstd.compress(raw))).decode("latin-1")


NODE = {"node": {"type": 0, "childNodes": [{"type": 2, "tagName": "p", "attributes": {}, "id": 2,
        "childNodes": [{"type": 3, "textContent": "Grüße 🦔\nline two", "id": 3}]}], "id": 1}, "initialOffset": {"top": 0, "left": 0}}
ADDS = [{"parentId": 2, "nextId": None, "node": {"type": 3, "textContent": "added", "id": 4}}]


def meta(t, href):
    return {"type": 4, "data": {"href": href, "width": 1280, "height": 720}, "timestamp": t}


def full(t):
    return {"type": 2, "data": NODE, "timestamp": t}


def mutation(t):
    return {"type": 3, "data": {"source": 0, "adds": ADDS, "removes": [], "texts": [], "attributes": []}, "timestamp": t}


def click(t):
    return {"type": 3, "data": {"source": 2, "type": 2, "id": 2, "x": 10, "y": 20}, "timestamp": t}


def full_cv(t):
    return {"type": 2, "data": packed(NODE, "gzip"), "timestamp": t, "cv": CV}


def mutation_cv(t):
    data = {"source": 0, "adds": packed(ADDS, "zstd"), "removes": [], "texts": [], "attributes": []}
    return {"type": 3, "data": data, "timestamp": t, "cv": CV}


# (window, event as the browser sent it, the same event decoded)
SESSION_A = [
    [("win-1", meta(T0, "https://example.test/a"), None), ("win-1", full_cv(T0 + 10), full(T0 + 10)), ("win-1", click(T0 + 500), None)],
    [("win-2", meta(T0 + 60_000, "https://example.test/b"), None), ("win-1", mutation_cv(T0 + 60_100), mutation(T0 + 60_100)),
     ("win-2", full(T0 + 60_200), None)],
    [("win-1", click(T0 + 120_000), None)],
]
SESSION_B = [[("win-9", meta(T0 + 5, "https://example.test/other"), None), ("win-9", full(T0 + 6), None)]]


def block(lines) -> bytes:
    return bytes(cramjam.snappy.compress_raw("".join(dumps([w, e]) + "\n" for w, e, _ in lines).encode()))


def expected(blocks):
    windows: dict = {}
    for lines in blocks:
        for window, event, decoded in lines:
            windows.setdefault(window, []).append(decoded or event)
    return {w: sorted(events, key=lambda e: e["timestamp"]) for w, events in sorted(windows.items())}


def main(root: Path):
    for name in ("stores", "legacy"):
        shutil.rmtree(root / name, ignore_errors=True)

    def put(store: str, key: str, data: bytes):
        path = root / "stores" / store / "posthog" / key
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)

    def url(key, start, data):
        return f"s3://posthog/{key}?range=bytes={start}-{start + len(data) - 1}"

    old_key = f"session_recordings/30d/{T0 + 9_000}-00000000000000aa"
    mid_key = f"session_recordings/30d/{T0 + 69_000}-00000000000000bb"
    new_key = f"session_recordings/30d/{T0 + 129_000}-00000000000000cc"
    a1, a2, a3 = (block(b) for b in SESSION_A)
    b1 = block(SESSION_B[0])
    # Before the switch: one object with blocks of two sessions, only in MinIO.
    put("minio", old_key, b1 + a1)
    # During the switch: whole in MinIO, cut short in SeaweedFS by a copy that failed.
    put("minio", mid_key, a2)
    put("seaweedfs", mid_key, a2[: len(a2) // 2])
    # After the switch: only in SeaweedFS.
    put("seaweedfs", new_key, a3)

    def row(session, lines, u):
        times = [e["timestamp"] for _, e, _ in lines]
        return {"team_id": 1, "session_id": session, "block_first_timestamps": [min(times)], "block_last_timestamps": [max(times)], "block_urls": [u]}

    index = [  # one row per flush, in the order of a table that was not merged: the last one first
        row("session-a", SESSION_A[2], url(new_key, 0, a3)),
        row("session-a", SESSION_A[0], url(old_key, len(b1), a1)),
        row("session-b", SESSION_B[0], url(old_key, 0, b1)),
        row("session-a", SESSION_A[1], url(mid_key, 0, a2)),
        {"team_id": 1, "session_id": "session-lost", "block_first_timestamps": [T0], "block_last_timestamps": [T0],
         "block_urls": [f"s3://posthog/session_recordings/30d/{T0}-00000000000000dd?range=bytes=0-99"]},
        {"team_id": 1, "session_id": "session-v1", "block_first_timestamps": [], "block_last_timestamps": [], "block_urls": []},
    ]

    # v1: gzip JSON lines, one file per chunk. The second file repeats the last event of the first one.
    def v1(lines):
        out = []
        for window, event, _ in lines:
            out.append(dumps({"window_id": window, "data": [event]}))
        return gz(("\n".join(out) + "\n").encode())

    base = "session_recordings/team_id/1/session_id/session-v1/data"
    put("minio", f"{base}/{T0}-{T0 + 500}", v1(SESSION_A[0]))
    put("minio", f"{base}/{T0 + 500}-{T0 + 60_200}", v1([SESSION_A[0][2], *SESSION_A[1]]))

    legacy = root / "legacy"
    legacy.mkdir(parents=True)
    by_window: dict = {}
    for lines in SESSION_A[:2]:
        for window, event, _ in lines:
            by_window.setdefault(window, []).append(event)
    lts = {"version": "2022-12-22", "distinct_id": "alice", "snapshot_data_by_window_id": by_window}
    (legacy / "lts-2022-12-22.json.gz").write_bytes(gz(dumps(lts).encode()))

    # ClickHouse: the event list as UTF-16, gzip, base64, cut into three rows.
    events = [e for w, e, _ in SESSION_B[0]]
    data = base64.b64encode(gz(json.dumps(events).encode("utf-16", "surrogatepass"))).decode()
    third = len(data) // 3 + 1
    rows = [{"session_id": "session-ch", "window_id": "win-9", "snapshot_data": dumps({
        "chunk_id": "chunk-1", "chunk_index": i, "chunk_count": 3, "data": data[i * third:(i + 1) * third],
        "compression": "gzip-base64", "has_full_snapshot": True})} for i in (2, 0, 1)]
    (legacy / "session_recording_events.jsonl").write_bytes(("\n".join(dumps(r) for r in rows) + "\n").encode())

    result = {
        "note": "Synthetic. Stores are searched in this order: seaweedfs, minio.",
        "index": index,
        "sessions": {"session-a": expected(SESSION_A), "session-b": expected(SESSION_B), "session-lost": None,
                     "session-v1": expected(SESSION_A[:2]), "lts": expected(SESSION_A[:2]), "session-ch": expected(SESSION_B)},
    }
    (root / "expected.json").write_text(json.dumps(result, indent=1, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main(Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).parent)
