"""Runs posthog-python's own local evaluator over the flag fixtures and lists where it differs from the server.

    python compare_sdk.py        (needs `pip install posthog==8.20.1`)

A difference is not an error in a fixture: the server is the reference. SDKs that evaluate locally give the other answer.
"""
import json, logging, pathlib, sys, warnings
from datetime import datetime, timezone
from unittest import mock

import posthog.feature_flags as ff
from posthog import Posthog

warnings.simplefilter("ignore")
logging.disable(logging.CRITICAL)
sys.stdout.reconfigure(encoding="utf-8")
ROOT = pathlib.Path(__file__).resolve().parent.parent / "flags"


class Frozen(datetime):
    @classmethod
    def now(cls, tz=None):
        return cls(2025, 7, 1, 12, tzinfo=timezone.utc).astimezone(tz) if tz else cls(2025, 7, 1, 12)


def load(kind):
    return [json.loads(p.read_text(encoding="utf-8")) for p in sorted((ROOT / kind).glob("*.json"))]


def match(case):
    try:
        return ff.match_property(case["input"]["filter"], case["input"]["properties"])
    except ff.InconclusiveMatchError as e:
        return "undecided"
    except Exception as e:
        return type(e).__name__


def evaluate(case):
    i, r = case["input"], case["input"]["request"]
    ph = Posthog("phc_fixture_project_token", host="http://127.0.0.1:9", personal_api_key="phs_fixture", enable_local_evaluation=False, send=False)
    names = {str(v): k for k, v in i.get("group_type_mapping", {}).items()}
    by_id = {str(f["id"]): f["key"] for f in i["flags"]}
    flags = json.loads(json.dumps(i["flags"]))
    for f in flags:  # what GET /flags/definitions does: ids become keys, plus the evaluation order
        for g in f["filters"].get("groups", []):
            for p in g["properties"]:
                if p.get("type") == "flag":
                    p["key"] = by_id.get(p["key"], p["key"])
                    p["dependency_chain"] = [p["key"]] if p["key"] in by_id.values() else []
    ph.feature_flags = flags
    ph.group_type_mapping = names
    ph.cohorts = {str(c["id"]): c["filters"]["properties"] for c in i.get("cohorts", []) if not c["is_static"]}
    out = {}
    for f in i["flags"]:
        try:
            out[f["key"]] = ph.get_feature_flag(f["key"], r["distinct_id"], groups={k: v for k, v in r["groups"].items()}, person_properties=r["person_properties"],
                group_properties=r["group_properties"], only_evaluate_locally=True, send_feature_flag_events=False, **({"device_id": r["$device_id"]} if "$device_id" in r else {}))
        except Exception as e:
            out[f["key"]] = type(e).__name__
    return out


same = 0
with mock.patch.object(ff.datetime, "datetime", Frozen) if hasattr(ff.datetime, "datetime") else mock.patch.object(ff, "datetime", Frozen):
    for c in load("match"):
        got, want = match(c), c["expected"].get("match", "error")
        if got == want:
            same += 1
        else:
            i = c["input"]
            print(f"match    {i['filter'].get('operator', 'default')} {json.dumps(i['filter']['value'], ensure_ascii=False)} on {json.dumps(i['properties'].get('p', 'MISSING'), ensure_ascii=False)}: server {want}, SDK {got}")
    for c in load("evaluate"):
        v2 = c["expected"].get("v2")
        if not v2:
            continue
        got = evaluate(c)
        want = {k: (f["variant"] or f["enabled"]) for k, f in v2["flags"].items()}
        if {k: v for k, v in got.items() if k in want} == want:
            same += 1
        else:
            print(f"evaluate {c['name']}: server {want}, SDK {got}")
print(f"{same} fixtures give the same answer")
