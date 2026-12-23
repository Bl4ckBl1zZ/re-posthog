"""Whom does a cohort of PostHog have whose criterion is the number 1e400? Postgres keeps
it with all 401 digits, a 64-bit float cannot.
    python3 -I tests/reference/ask_numbers.py send           needs ingestion
    python3 -I tests/reference/ask_numbers.py ask OUTPUT     needs the worker
Its persons stay, with a property that nothing else has. Its cohorts are emptied and marked
as deleted, so that the next move does not find the number.
"""
import json
import os
import pathlib
import subprocess
import sys
import time
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "differential"))

from collect import OPENER, Side, attempt

KEY = "score_of_numbers"
PERSONS = {"five": 5, "large": 1.7e308, "none": None}
OPERATORS = ("lt", "gt", "exact")
HUGE = 10**400


def wait(ready, what, seconds=180):
    deadline = time.monotonic() + seconds
    while not (found := ready()):
        if time.monotonic() > deadline:
            raise SystemExit(f"{what}: not in {seconds} s")
        time.sleep(2)
    return found


def send(side):
    side.call("POST", f"{side.base}/batch/", {"api_key": side.token, "batch": [
        {"event": "numbers", "distinct_id": f"numbers-{name}", "properties": {"$set": {"numbers": name, **({} if value is None else {KEY: value})}}}
        for name, value in PERSONS.items()]})
    # Without the web app, which does not run together with ingestion.
    sql = "SELECT uniqExact(id) FROM posthog.person WHERE JSONExtractString(properties, 'numbers') IN ('five', 'large', 'none')"

    def stored():
        with OPENER.open(urllib.request.Request(side.clickhouse, data=sql.encode()), timeout=60) as response:
            return int(response.read()) >= len(PERSONS)
    wait(stored, "the persons")


def members(side, operator):
    leaf = {"key": KEY, "type": "person", "operator": operator, "value": [HUGE] if operator == "exact" else HUGE}
    group = {"type": "OR", "values": [{"type": "AND", "values": [leaf]}]}
    made = side.api("POST", "/cohorts/", {"name": f"numbers {operator}", "filters": {"properties": group}})["id"]

    def state():
        found = side.api("GET", f"/cohorts/{made}/")
        return found if not found["is_calculating"] and (found["last_calculation"] or found.get("errors_calculating")) else None
    try:
        found = wait(state, f"the cohort {operator}")
        kept = found["filters"]["properties"]["values"][0]["values"][0]["value"]
        return {"count": found["count"], "errors": found.get("errors_calculating"), "message": found.get("last_error_message"), "digits kept": len(str(kept)),
                "members": attempt(lambda: side.rows(f"SELECT properties.numbers FROM persons WHERE id IN COHORT {made} ORDER BY 1 LIMIT 10"))}
    finally:
        database = subprocess.run(["docker", "ps", "--filter", "label=job=rewrite", "--filter", "label=reference", "--filter", "label=com.docker.compose.service=db",
                                   "--format", "{{.Names}}"], capture_output=True, text=True, check=True).stdout.split()[0]
        subprocess.run(["docker", "exec", database, "psql", "-U", "posthog", "-d", "posthog", "-v", "ON_ERROR_STOP=1", "-c",
                        f"UPDATE posthog_cohort SET deleted = true, filters = '{{}}' WHERE id = {int(made)}"], check=True)


def main(what, output=None):
    side = Side(json.loads(pathlib.Path(os.environ["REFERENCE_CREDENTIALS"]).read_text()))
    if what == "send":
        return send(side)
    types = attempt(lambda: [(one["name"], one["property_type"]) for one in side.api("GET", f"/property_definitions/?type=person&search={KEY}")["results"]])
    print(side.rows(f"SELECT properties.numbers, properties.{KEY} FROM persons WHERE properties.numbers IS NOT NULL ORDER BY 1"))
    answers = {"type": types, **{operator: attempt(lambda operator=operator: members(side, operator)) for operator in OPERATORS}}
    pathlib.Path(output).write_text(json.dumps(answers, ensure_ascii=False, indent=1))
    print(json.dumps(answers, ensure_ascii=False))
    return int(any("error" in answers[operator] for operator in OPERATORS))


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
