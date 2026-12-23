"""Whether errors stay in their issues when a team moves. The same exceptions are sent to
the old server before the move and to the new one after it. Each must land in the issue
that was moved, with and without a source map.

    python3 -I moved_issues.py before OLD.json FILE
    python3 -I moved_issues.py after NEW.json FILE

OLD.json and NEW.json are credentials as for diff.py, FILE keeps the issues in between.
Exit code 1: an exception went to another issue, or did not arrive.
"""

import hashlib
import json
import pathlib
import random
import sys
import time
import urllib.request
import uuid

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))   # python3 -I leaves it out

from collect import OPENER, Side
from full import errors, frame, thrown

PATIENCE = 180
CHUNK = "5b1c7a52-3c0e-4c64-9d0f-6d6f76656431"
SCRIPT = "function vendor(){} function app(){}"
MAP = json.dumps({"version": 3, "file": "bundle.js", "sources": ["vendor.js", "src/app.js"],
                  "sourcesContent": ["export function vendor() {}", "export function app() {}"], "names": [], "mappings": "AAAA,UCAA"})


def packed(script, source_map):
    """The file that posthog-cli uploads. Its zstd frame has one block that is not compressed."""
    plain = b"".join(len(part).to_bytes(8, "little") + part for part in (script.encode(), source_map.encode()))
    block = ((len(plain) << 3) | 1).to_bytes(3, "little") + plain
    zstd = b"\x28\xb5\x2f\xfd\xa0" + len(plain).to_bytes(4, "little") + block
    return b"posthog_error_tracking" + (2).to_bytes(4, "little") + (2).to_bytes(4, "little") + b"\x01" + zstd


def upload(side):
    data = packed(SCRIPT, MAP)
    digest = hashlib.sha512(data).hexdigest()
    uploads = {"symbol_sets": [{"chunk_id": CHUNK, "release_id": None, "content_hash": digest, "content_length": len(data)}], "force": False, "skip_on_conflict": False}
    started = side.api("POST", "/error_tracking/symbol_sets/bulk_start_upload", uploads)["id_map"].get(CHUNK)
    if not started:
        return   # it is there already
    put = urllib.request.Request(started["presigned_put_url"], data=data, method="PUT", headers={"Content-Type": "application/octet-stream"})
    OPENER.open(put, timeout=60).close()
    side.api("POST", "/error_tracking/symbol_sets/bulk_finish_upload", {"content_hashes": {started["symbol_set_id"]: digest}})


def kinds():
    """Those of full.py, one with an uploaded source map, and one whose map is not there."""
    # In files of their own: PostHog remembers a frame by its file and place, whatever its chunk is.
    def mapped(chunk, file):
        place = frame("web:javascript", f"https://shop.example.invalid/static/{file}.js", "t", 1, colno=11, chunk_id=chunk)
        return lambda rng: ({}, [thrown("MapError", f"value {rng.randrange(99)}", place)])
    return {**errors(), "with its map": mapped(CHUNK, "bundle-1a2b3c4d"), "without its map": mapped("00000000-0000-4000-8000-000000000000", "other-5e6f7a8b")}


def batch(when):
    """What changes between two exceptions of one issue is another one each time."""
    run, events = str(uuid.uuid4()), []
    for name, make in kinds().items():
        # Only here the words count, because it has no stack.
        more, thrown_ones = make(random.Random(1 if name == "no stack, words" else f"{when} {name}"))
        events.append({"event": "$exception", "uuid": str(uuid.uuid4()), "distinct_id": "moved-issues", "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                       "properties": {"$lib": "web", **more, "$exception_list": thrown_ones, "$exception_level": "error", "kind of error": name, "sent by": run}})
    return run, events


def send(side, when):
    """Kind: [issue, fingerprint]."""
    run, events = batch(when)
    # One by one: the first exception of an issue makes it.
    for event in events:
        side.call("POST", f"{side.base}/batch/", {"api_key": side.token, "batch": [event]})
    sql = ("SELECT properties.`kind of error`, toString(properties.$exception_issue_id), properties.$exception_fingerprint FROM events"
           f" WHERE event = '$exception' AND properties.`sent by` = '{run}' AND timestamp > now() - INTERVAL 1 DAY")
    end, found = time.monotonic() + PATIENCE, {}
    while time.monotonic() < end and len(found) < len(events):
        time.sleep(2)
        found = {name: [issue, fingerprint] for name, issue, fingerprint in side.rows(sql) if issue}
    return found


def problems(before, after):
    for name in kinds():
        old, new = before.get(name), after.get(name)
        if not old or not new:
            yield f"{name}: {'nothing arrived at the old server' if not old else 'nothing arrived at the new server'}"
        elif old[0] != new[0]:
            yield f"{name}: issue {old[0]} before, {new[0]} after (fingerprints {old[1][:16]} and {new[1][:16]})"


def main(when, credentials, file):
    side, file = Side(json.loads(pathlib.Path(credentials).read_text(encoding="utf-8"))), pathlib.Path(file)
    if when == "before":
        upload(side)
        found = send(side, when)
        file.write_text(json.dumps(found), encoding="utf-8")
        wrong = [f"{name}: nothing arrived" for name in kinds() if name not in found]
        print(f"MOVED ISSUES before: {len(found)} of {len(kinds())} exceptions have an issue")
    else:
        found = send(side, when)
        wrong = list(problems(json.loads(file.read_text(encoding="utf-8")), found))
        print(f"MOVED ISSUES after: {len(kinds()) - len(wrong)} of {len(kinds())} exceptions went to the moved issue")
    print(*wrong, sep="\n")
    return 1 if wrong else 0


if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in ("before", "after"):
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
