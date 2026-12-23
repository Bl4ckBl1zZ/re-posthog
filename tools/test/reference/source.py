"""Fill a reference PostHog for migration rehearsals: events, persons, groups,
cohorts, flags, insights, dashboards, annotations and recordings.
Run through tools/test/reference/migration-source.

What must come out of a migration is written next to the credentials, in
<set>.expected.json: the same answers the differential runner compares.
"""

import argparse
import gzip
import json
import os
import pathlib
import random
import sys
import time
import uuid

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[3] / "tests" / "differential"))

import check
import definitions
from collect import SECTIONS, Run, Side, save
from compare import errors


def recording(rng, number, now_ms):
    """Requests of one session, as posthog-js sends them: one per window and part."""
    start = now_ms - rng.randrange(3_600_000, 5 * 86_400_000)
    session = str(uuid.UUID(bytes=start.to_bytes(6, "big") + b"\x70" + rng.randbytes(1) + b"\x80" + rng.randbytes(7)))
    text = rng.choice(["Hello", "Grüße 🦔", "山田太郎"])

    def packed(value):
        return gzip.compress(json.dumps(value, ensure_ascii=False).encode(), mtime=0).decode("latin-1")

    for window in range(1 + number % 2):
        window_id = str(uuid.UUID(bytes=start.to_bytes(6, "big") + b"\x70" + rng.randbytes(1) + b"\x80" + rng.randbytes(7)))
        page = {"node": {"type": 0, "id": 1, "childNodes": [
            {"type": 1, "id": 2, "name": "html", "publicId": "", "systemId": ""},
            {"type": 2, "id": 3, "tagName": "html", "attributes": {}, "childNodes": [
                {"type": 2, "id": 4, "tagName": "head", "attributes": {}, "childNodes": []},
                {"type": 2, "id": 5, "tagName": "body", "attributes": {}, "childNodes": [
                    {"type": 2, "id": 6, "tagName": "h1", "attributes": {}, "childNodes": [{"type": 3, "id": 7, "textContent": text}]}]}]}]},
            "initialOffset": {"top": 0, "left": 0}}
        at = start + window * 60_000
        items = [{"type": 4, "timestamp": at, "data": {"href": "https://shop.example.com/", "width": 1280, "height": 720}},
                 {"type": 2, "timestamp": at + 1, "data": packed(page), "cv": "2024-10"} if number % 3 == 0
                 else {"type": 2, "timestamp": at + 1, "data": page}]
        for step in range(rng.randrange(20, 200)):
            at += rng.randrange(50, 2000)
            items.append(rng.choice([
                {"type": 3, "timestamp": at, "data": {"source": 1, "positions": [{"x": step, "y": step, "id": 6, "timeOffset": 0}]}},
                {"type": 3, "timestamp": at, "data": {"source": 2, "type": 2, "id": 6, "x": 5, "y": 5}},
                {"type": 6, "timestamp": at, "data": {"plugin": "rrweb/console@1", "payload": {
                    "level": rng.choice(["info", "warn", "error"]), "trace": [], "payload": [f'"step {step}"']}}},
            ]))
        half = len(items) // 2
        for part in (items[:half], items[half:]):
            yield session, {"event": "$snapshot", "uuid": str(uuid.UUID(bytes=rng.randbytes(16), version=4)), "properties": {
                "distinct_id": f"r~user-{number}", "$session_id": session, "$window_id": window_id,
                "$snapshot_source": "web", "$snapshot_bytes": len(json.dumps(part)), "$snapshot_data": part, "$lib": "web"}}


def refuse_incomplete(answers, args):
    """What is expected of a migration must not itself be a failure."""
    found = [f"{path}: {text}" for path, text in errors(answers)]
    found += map(str, check.problems(answers, check.Expected(args.seed, args.events, "r~"), SECTIONS, "source"))
    if found:
        raise SystemExit("the source is not complete, nothing is saved:\n" + "\n".join(found[:20]))


def only_definitions(side, ns):
    """Flags, saved insights, a dashboard and an annotation for persons that are there
    already. What an earlier run made is found by its name and stays as it is."""
    def missing(path, field, wanted):
        listed = side.api("GET", f"{path}?limit=1000")
        if listed.get("next"):
            raise SystemExit(f"{path} has more than one page")
        there = {item[field]: item["id"] for item in listed["results"]}
        for name, body in wanted.items():
            if name not in there:
                there[name] = side.api("POST", path, {field: name, **body})["id"]
        return there

    cohort = missing("/cohorts/", "name", {f"{ns}for flags": {"filters": definitions.cohorts(ns)["payers"]}})[f"{ns}for flags"]
    flags = {f"{ns[0]}_{name}": {"name": name, "active": True, "filters": filters}
             for name, filters in definitions.flags(ns, cohort).items()}
    # It must not be on after a migration.
    flags[f"{ns[0]}_switched-off"] = {"name": "switched off", "active": False, "filters": definitions.flags(ns, cohort)["everyone"]}
    missing("/feature_flags/", "key", flags)
    board = missing("/dashboards/", "name", {f"{ns}Übersicht": {"description": "a\nb"}})[f"{ns}Übersicht"]
    # Two that need the members of a cohort, which a migration must bring too.
    trend = definitions.insights(ns)["trends weekly users"]
    of_cohort = {"key": "id", "type": "cohort", "value": cohort, "operator": "in"}
    queries = {**definitions.insights(ns), "in a cohort": {**trend, "properties": [*trend["properties"], of_cohort]},
               "by cohort": {**trend, "breakdownFilter": {"breakdown_type": "cohort", "breakdown": [cohort, "all"]}}}
    insights = {f"{ns}{name}": {"query": {"kind": "InsightVizNode", "source": query}, "dashboards": [board], "saved": True}
                for name, query in queries.items()}
    missing("/insights/", "name", insights)
    missing("/annotations/", "content", {"Release — v1 🚀": {"date_marker": "2026-11-10T12:00:00Z", "scope": "project"}})
    # The worker that calculates it may be stopped after this.
    deadline = time.monotonic() + 300
    while True:
        state = side.api("GET", f"/cohorts/{cohort}/")
        if state["last_calculation"] and not state["is_calculating"]:
            break
        if time.monotonic() > deadline:
            raise SystemExit(f"the cohort was not calculated in 5 minutes: {state.get('last_error_message')}")
        time.sleep(1)
    print(f"{len(flags)} flags and {len(insights)} insights are there")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--events", type=int, default=20_000)
    parser.add_argument("--recordings", type=int, default=60)
    parser.add_argument("--only-recordings", type=int, help="add this many recordings to a PostHog that has other data")
    parser.add_argument("--only-definitions", nargs="?", const="u~", metavar="NAMESPACE",
                        help="add flags, insights, a dashboard and an annotation for the persons of a namespace, u~ if none is named")
    parser.add_argument("--seed", type=int, default=1)
    args = parser.parse_args()
    path = pathlib.Path(os.environ["REFERENCE_CREDENTIALS"])
    side = Side(json.loads(path.read_text()))

    if args.only_definitions:
        return only_definitions(side, args.only_definitions)
    if args.only_recordings is None:
        answers = Run(side, args.seed, args.events, "r~").run()
        refuse_incomplete(answers, args)
        side.api("POST", "/annotations/", {"content": "Release — v1 🚀", "date_marker": "2026-11-10T12:00:00Z", "scope": "project"})
    else:
        answers, args.recordings = None, args.only_recordings

    rng = random.Random(f"{args.seed}:recordings")
    now = int(time.time() * 1000)
    sessions = {}
    for number in range(args.recordings):
        for session, event in recording(rng, number, now):
            event["properties"]["token"] = side.token
            side.call("POST", f"{side.base}/s/", [event])
            sessions[session] = sessions.get(session, 0) + len(event["properties"]["$snapshot_data"])
    # Blocks are written to object storage in intervals, the index row after them.
    deadline = time.monotonic() + 240
    while True:
        # There can be others.
        ours = ", ".join(f"'{session}'" for session in sessions)
        stored = side.rows(f"SELECT count(DISTINCT session_id), sum(event_count) FROM raw_session_replay_events WHERE session_id IN ({ours})")[0]
        if stored[0] >= len(sessions) and (stored[1] or 0) >= sum(sessions.values()):
            break
        if time.monotonic() > deadline:
            raise SystemExit(f"only {stored} of {len(sessions)} recordings with {sum(sessions.values())} items were stored")
        time.sleep(2)
    session = min(sessions)
    listed = side.api("GET", f"/session_recordings/{session}/snapshots/?blob_v2=true")["sources"]
    if not listed:
        raise SystemExit("PostHog lists no blocks for a recording")
    if answers is None:
        print(f"{len(sessions)} recordings with {sum(sessions.values())} items")
        return
    answers["recordings"] = sessions
    save(answers, path.with_suffix(".expected.json"))
    print(f"{answers['meta']['events']} events, {len(answers['persons'])} persons, {len(sessions)} recordings with {sum(sessions.values())} items")


if __name__ == "__main__":
    main()
