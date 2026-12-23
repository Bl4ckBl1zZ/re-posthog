"""Is the migration source still complete after a restart? Checks the API and
ClickHouse, not the direct Postgres and S3 addresses. Run it as:

    migration-source run -- python3 -I tests/reference/check_source.py
"""

import json
import os
import pathlib
import sys
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "differential"))

from collect import Side, load

path = pathlib.Path(os.environ["REFERENCE_CREDENTIALS"])
credentials = json.loads(path.read_text())
expected = load(path.with_suffix(".expected.json"))
side = Side(credentials)

events = side.rows("SELECT count(DISTINCT toString(properties.n)) FROM events WHERE properties.run = 'r~'")[0][0]
recorded = dict(side.rows("SELECT session_id, sum(event_count) FROM raw_session_replay_events GROUP BY session_id LIMIT 10000"))
session = min(recorded)
sources = side.api("GET", f"/session_recordings/{session}/snapshots/?blob_v2=true")["sources"]
last = len(sources) - 1
request = urllib.request.Request(
    f"{side.project}/session_recordings/{session}/snapshots/?blob_v2=true&source=blob_v2&start_blob_key=0&end_blob_key={last}",
    headers={"Authorization": f"Bearer {side.key}"})
with urllib.request.urlopen(request) as response:
    items = sum(1 for line in response.read().splitlines() if line.strip())
with urllib.request.urlopen(f"{credentials['clickhouse_url']}/?query=SELECT+count()+FROM+posthog.events") as response:
    rows = int(response.read())
with urllib.request.urlopen(credentials["base_url"] + "/_health") as response:
    healthy = response.status == 200

checks = {
    "events": (events, expected["meta"]["events"]),
    "recordings": (len(recorded), len(expected["recordings"])),
    "recording items in the index": (sum(recorded.values()), sum(expected["recordings"].values())),
    "items played back of one recording": (items, expected["recordings"][session]),
    "ClickHouse has at least the events": (rows >= events, True),
    "health": (healthy, True),
}
for name, (found, wanted) in checks.items():
    print(f"{'ok ' if found == wanted else 'BAD'} {name}: {found}, expected {wanted}")
sys.exit(any(found != wanted for found, wanted in checks.values()))
