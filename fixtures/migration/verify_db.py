"""Loads the SQL fixtures into a real Postgres and ClickHouse and checks what a migration should read from them.

Run it inside the `rewrite` WSL distro as user `dev` (see README.md). Needs only Python and Docker. It starts two
containers of its own, without volumes, and removes them at the end. Nothing else is touched.

`--old-rules` reads with the rules of an earlier version of the documents, which lost, doubled or restored data. It
must fail: that shows that the checks see the difference.
"""

import json
import os
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

HERE = Path(__file__).parent
PG_IMAGE = os.environ.get("PG_IMAGE", "postgres:15.12")
CH_IMAGE = os.environ.get("CH_IMAGE", "clickhouse/clickhouse-server:26.3")
PG, CH, PG_PORT, CH_PORT = "migration-fixtures-pg", "migration-fixtures-ch", 21050, 21051
OLD = "--old-rules" in sys.argv
MARKER = "fixture-1"  # the value of $mirrored_by on events that we forwarded
CUT_OFF = "2026-04-02 12:00:00"
failed = passed = 0


def check(name, got, want):
    global failed, passed
    if json.dumps(got, sort_keys=True) == json.dumps(want, sort_keys=True):
        passed += 1
    else:
        failed += 1
        print(f"FAIL {name}\n  got  {got}\n  want {want}")


def run(*args, data=None):
    done = subprocess.run(args, input=data, capture_output=True)
    if done.returncode:
        raise SystemExit(f"{' '.join(args[:6])}\n{done.stderr.decode()[:600]}")
    return done.stdout.decode()


def pg(sql):
    """Rows as lists, read as a migration would: a read-only transaction."""
    full = f"BEGIN READ ONLY; SELECT coalesce(json_agg(to_json(r)), '[]') FROM ({sql}) r; COMMIT;"
    text = run("docker", "exec", "-i", PG, "psql", "-U", "posthog", "-qAtX", "-v", "ON_ERROR_STOP=1", data=full.encode())
    return [list(row.values()) for row in json.loads(text)]


def ch(sql, **params):
    options = {"readonly": 2, "output_format_json_quote_64bit_integers": 1, **{f"param_{k}": v for k, v in params.items()}}
    return [json.loads(line) for line in send(f"{sql} FORMAT JSONCompactEachRow", **options).split("\n") if line]


def send(sql, **options):
    """Writes too. Only for our side, and to play the source that goes on while we read."""
    query = urllib.parse.urlencode({"database": "posthog", **options})
    request = urllib.request.Request(f"http://127.0.0.1:{CH_PORT}/?{query}", sql.encode())
    request.add_header("X-ClickHouse-User", "posthog")
    request.add_header("X-ClickHouse-Key", "fixtures")
    try:
        with urllib.request.urlopen(request) as answer:
            return answer.read().decode()
    except urllib.error.HTTPError as error:
        raise SystemExit(error.read().decode()[:2000]) from None


def start():
    common = ["docker", "run", "-d", "--rm", "--label", "job=rewrite", "--cpus", "2"]
    run(*common, "--name", PG, "--memory", "512m", "-p", f"127.0.0.1:{PG_PORT}:5432", "--tmpfs", "/var/lib/postgresql/data",
        "-e", "POSTGRES_USER=posthog", "-e", "POSTGRES_PASSWORD=fixtures", PG_IMAGE)
    run(*common, "--name", CH, "--memory", "3g", "-p", f"127.0.0.1:{CH_PORT}:8123", "--tmpfs", "/var/lib/clickhouse",
        "-e", "CLICKHOUSE_DB=posthog", "-e", "CLICKHOUSE_USER=posthog", "-e", "CLICKHOUSE_PASSWORD=fixtures", CH_IMAGE)
    ready_pg = ["docker", "exec", PG, "psql", "-h", "127.0.0.1", "-U", "posthog", "-c", "select 1"]
    ready_ch = ["docker", "exec", CH, "clickhouse-client", "-u", "posthog", "--password", "fixtures", "-d", "posthog", "-q", "select 1"]
    for command in (ready_pg, ready_ch):
        for _ in range(120):
            if subprocess.run(command, capture_output=True, env={**os.environ}).returncode == 0:
                break
            time.sleep(0.5)
        else:
            raise SystemExit("database did not start: " + command[2])
    for name in ("schema", "data"):
        run("docker", "exec", "-i", PG, "psql", "-U", "posthog", "-qX", "-v", "ON_ERROR_STOP=1", data=(HERE / f"postgres/{name}.sql").read_bytes())
        run("docker", "exec", "-i", CH, "clickhouse-client", "-u", "posthog", "--password", "fixtures", "-d", "posthog", "--multiquery",
            data=(HERE / f"clickhouse/{name}.sql").read_bytes())
    run("docker", "exec", "-i", CH, "clickhouse-client", "-u", "posthog", "--password", "fixtures", "--multiquery", data=(HERE / "clickhouse/target.sql").read_bytes())


KEY = "(event, cityHash64(distinct_id), cityHash64(uuid))"


COLUMNS = """event, cityHash64(distinct_id), cityHash64(uuid), toUnixTimestamp(_timestamp), toString(uuid), distinct_id, toString(person_id), properties,
    toString(timestamp), elements_chain, toUnixTimestamp64Micro(timestamp), toUnixTimestamp64Micro(inserted_at), JSONExtractString(properties, '$mirrored_by')"""
UUID, DISTINCT_ID, PERSON, PROPERTIES, TIMESTAMP, ELEMENTS, TIMESTAMP_US, INSERTED_US, MIRRORED_BY = range(4, 13)


def days_of(team, since=None):
    if OLD:  # calendar days of the partitions
        return sorted({day for (day,) in ch("SELECT DISTINCT toDate(substring(toString(timestamp), 1, 10)) FROM sharded_events WHERE team_id = {team:Int64}", team=team)})
    # The same expression as in the sorting key, which wraps outside 1970 to 2149. Text or a calendar would miss those rows.
    changed = "AND coalesce(inserted_at, _timestamp) >= {since:DateTime64(6, 'UTC')}" if since else ""
    return [day for (day,) in ch(f"SELECT DISTINCT toDate(timestamp) FROM sharded_events WHERE team_id = {{team:Int64}} {changed} ORDER BY 1", team=team, since=since or 0)]


def stream(team, page, days=None, extra=""):
    """All events of a team in pages, by the sort key, keeping the newest version of each key. No FINAL."""
    for day in days_of(team) if days is None else days:
        cursor, held = ("", 0, 0), None
        while True:
            where = f"FROM sharded_events WHERE team_id = {{team:Int64}} AND toDate(timestamp) = {{day:Date}} {extra}"
            rows = ch(
                f"""SELECT {COLUMNS} {where}
                AND event >= {{e:String}} AND (event > {{e:String}} OR cityHash64(distinct_id) >= {{h1:UInt64}}) -- for the index
                AND {KEY} > ({{e:String}}, {{h1:UInt64}}, {{h2:UInt64}})
                ORDER BY team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid) LIMIT {{page:UInt32}}""",
                team=team, day=day, e=cursor[0], h1=cursor[1], h2=cursor[2], page=page)
            full = len(rows) == page
            keys = [tuple(r[:3]) for r in rows]
            if full and keys[0] != keys[-1]:
                # The last key can go on in the next page: leave it for that page.
                rows = [r for r, k in zip(rows, keys) if k != keys[-1]]
            elif full:
                if OLD:
                    raise RuntimeError("page is smaller than one group of duplicates")
                # The page holds one key only: ask for its newest version and go on behind it.
                rows = ch(f"SELECT {COLUMNS} {where} AND {KEY} = ({{e:String}}, {{h1:UInt64}}, {{h2:UInt64}}) ORDER BY _timestamp DESC LIMIT 1",
                          team=team, day=day, e=keys[0][0], h1=keys[0][1], h2=keys[0][2])
            for row in rows:
                if held and held[:3] == row[:3]:
                    held = max(held, row, key=lambda r: r[3])
                else:
                    if held:
                        yield day, held
                    held = row
            if not full:
                break
            cursor = tuple(rows[-1][:3])
        if held:
            yield day, held


def skip_rule(team):
    """A function that says why an event is not copied, or None. Reads the open deletes once."""
    micros = "(extract(epoch FROM created_at) * 1000000)::bigint"
    open_deletes = pg(f"SELECT deletion_type, key, {micros} FROM posthog_asyncdeletion WHERE team_id = {team} AND delete_verified_at IS NULL")
    gone = any(kind == 0 for kind, _, _ in open_deletes)
    if OLD:
        old = {key for kind, key, _ in open_deletes if kind == 1}
        return lambda row: "team" if gone else "person" if row[PERSON] in old else None
    events = {key for kind, key, _ in open_deletes if kind == 5}
    adhoc = {uuid: int(at) for uuid, at in ch(
        """SELECT toString(uuid), toUnixTimestamp64Micro(argMax(created_at, deleted_at)) FROM adhoc_events_deletion
        WHERE team_id = {team:Int64} GROUP BY uuid HAVING max(is_deleted) = 0""", team=team)}
    persons = []
    for kind, key, at in open_deletes:
        if kind == 1:
            merged = {d for (d,) in ch(
                """SELECT distinct_id FROM person_distinct_id_overrides WHERE team_id = {team:Int64} AND _timestamp <= fromUnixTimestamp64Micro({at:Int64})
                GROUP BY distinct_id HAVING argMax(person_id, version) = {key:UUID} AND argMax(is_deleted, version) = 0""", team=team, at=at, key=key)}
            persons.append((key, at, merged))

    def reason(row):
        def seen_before(at):
            return row[INSERTED_US] is None or int(row[INSERTED_US]) <= at

        if gone:
            return "team"
        if row[UUID] in events or (row[UUID] in adhoc and seen_before(adhoc[row[UUID]])):
            return "event"
        for key, at, merged in persons:
            if (row[PERSON] == key or row[DISTINCT_ID] in merged) and int(row[TIMESTAMP_US]) <= at and seen_before(at):
                return "person"
        return None

    return reason


def load_overrides(team):
    """Into the table of our side, which keeps the highest version by itself."""
    rows = ch("""SELECT team_id, distinct_id, toString(argMax(person_id, version)), toString(max(version)), argMax(is_deleted, version)
        FROM person_distinct_id_overrides WHERE team_id = {team:Int64} GROUP BY team_id, distinct_id""", team=team)
    if rows:
        send("INSERT INTO target.person_overrides (team_id, distinct_id, person_id, version, is_deleted) FORMAT JSONCompactEachRow " + "\n".join(map(json.dumps, rows)))


def now():
    return ch("SELECT toString(now64(6, 'UTC'))")[0][0]


def copy(team, number, days=None, page=3, during=None):
    """One pass. Returns the watermark for the next pass, and the marked events that our side does not have."""
    started = now()  # the clock of the source, before the first page
    reason, lost, batches = skip_rule(team), [], {}
    until = f"AND inserted_at <= '{CUT_OFF}'" if OLD and team == 2 else ""
    for day, row in stream(team, page, days, until):
        if during and day not in batches and batches:
            during()  # the source goes on while we read
            during = None
        batches.setdefault(day, [])
        if reason(row):
            continue
        if row[MIRRORED_BY] == MARKER and not OLD:
            # We sent this one. Its key can differ from ours, but not its uuid and day.
            if not ch("SELECT 1 FROM target.events WHERE team_id = {t:Int64} AND toDate(timestamp) = {d:Date} AND uuid = {u:UUID} AND version > 0 LIMIT 1", t=team, d=day, u=row[UUID]):
                lost.append(row[UUID][-3:])
            continue
        batches[day].append([team, row[UUID], row[0], row[DISTINCT_ID], row[TIMESTAMP], row[PROPERTIES], row[PERSON], 0])
    for day, rows in batches.items():
        if rows:
            insert(rows, f"{team}/{day}/{number}")
    return (now() if OLD else started), lost


def insert(rows, token):
    send("INSERT INTO target.events (team_id, uuid, event, distinct_id, timestamp, properties, person_id, version) FORMAT JSONCompactEachRow " + "\n".join(map(json.dumps, rows)), insert_deduplication_token=token)


def checks():
    vectors = json.loads((HERE / "secrets/vectors.json").read_text(encoding="utf-8"))
    alice, alice_two, anon = (p["uuid"] for p in vectors["person_uuids"][:3])

    # What `check` finds in the schema
    check("unknown Postgres column of a fork", pg("""SELECT count(fork_only_setting) FROM posthog_team"""), [[1]])
    check("materialised columns found by comment", ch("SELECT name FROM system.columns WHERE database = 'posthog' AND table = 'sharded_events' AND comment LIKE 'column_materializer::%' ORDER BY name"), [["$session_id"], ["mat_plan"]])
    check("sorting key as printed", ch("SELECT sorting_key FROM system.tables WHERE database = 'posthog' AND name = 'sharded_events'"),
          [["team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid)"]])

    # Identity
    check("e-mails that differ by case", pg("SELECT lower(email) e, count(*) FROM posthog_user GROUP BY 1 HAVING count(*) > 1"), [["member@example.test", 2]])
    stored = {p["hash"] for p in vectors["passwords"]}
    check("passwords are tested vectors", [h for (h,) in pg("SELECT password FROM posthog_user") if h not in stored], [])
    stored = {k["stored"] for k in vectors["api_keys"]}
    check("API keys are tested vectors", [h for (h,) in pg("SELECT secure_value FROM posthog_personalapikey UNION ALL SELECT secure_value FROM posthog_projectsecretapikey") if h not in stored], [])
    check("projects with several environments", pg("SELECT project_id, count(*) FROM posthog_team GROUP BY 1 HAVING count(*) > 1"), [[1, 2]])

    # Persons
    check("live persons", pg("SELECT id FROM posthog_person WHERE team_id = 1 AND NOT is_deleted ORDER BY id"), [[1], [2], [4], [5]])
    check("persons, second page by cursor", pg("SELECT id FROM posthog_person WHERE (team_id, id) > (1, 2) ORDER BY team_id, id LIMIT 2"), [[3], [4]])
    check("uuid used twice", pg("SELECT uuid::text FROM posthog_person GROUP BY team_id, uuid HAVING count(*) > 1"), [["00000000-0000-4000-8000-000000000404"]])
    check("distinct ids without person", pg("SELECT d.distinct_id FROM posthog_persondistinctid d LEFT JOIN posthog_person p ON p.id = d.person_id AND p.team_id = d.team_id WHERE p.id IS NULL"), [["no-person"]])

    # Static cohort: the union of both databases
    in_ch = {p for (p,) in ch("SELECT DISTINCT toString(person_id) FROM person_static_cohort WHERE team_id = 1 AND cohort_id = 3")}
    in_pg = {p for (p,) in pg("SELECT p.uuid::text FROM posthog_cohortpeople c JOIN posthog_person p ON p.id = c.person_id WHERE c.cohort_id = 3")}
    check("static cohort", [len(in_ch), len(in_pg), len(in_ch | in_pg)], [2, 2, 3])
    version = pg("SELECT version FROM posthog_cohort WHERE id = 1")[0][0]
    check("dynamic cohort, current version", ch(f"SELECT toString(person_id) FROM cohortpeople WHERE team_id = 1 AND cohort_id = 1 AND version = {version} GROUP BY person_id HAVING sum(sign) > 0"), [[alice]])

    # Content
    check("insights by form", pg("""SELECT CASE WHEN query->>'kind' IS NOT NULL THEN 'query' ELSE 'filters only' END f, count(*) FROM posthog_dashboarditem WHERE saved GROUP BY 1 ORDER BY 1"""), [["filters only", 2], ["query", 6]])
    check("live tiles", pg("SELECT id FROM posthog_dashboardtile WHERE deleted IS NOT TRUE ORDER BY id"), [[1], [2], [3], [5], [6]])
    check("insight on a dashboard without tile", pg("SELECT i.id FROM posthog_dashboarditem i WHERE i.dashboard_id IS NOT NULL AND NOT EXISTS (SELECT FROM posthog_dashboardtile t WHERE t.insight_id = i.id AND t.dashboard_id = i.dashboard_id)"), [[4]])
    check("flags without groups", pg("SELECT key FROM posthog_featureflag WHERE NOT deleted AND NOT filters ? 'groups' ORDER BY key"), [["format-two"], ["oldest"]])
    check("group index absent and null are told apart", pg("SELECT g ? 'aggregation_group_type_index' a FROM posthog_featureflag, jsonb_array_elements(filters->'groups') WITH ORDINALITY x(g, n) WHERE key = 'groups' ORDER BY n"), [[False], [True]])
    payload = pg("SELECT filters->'payloads'->>'true' FROM posthog_featureflag WHERE has_encrypted_payloads")[0][0]
    check("encrypted payload is a tested vector", payload in [p["stored"] for p in vectors["flag_payloads"]], True)

    # Events
    overrides = dict(ch("SELECT distinct_id, toString(argMax(person_id, version)) FROM person_distinct_id_overrides WHERE team_id = 1 GROUP BY distinct_id HAVING argMax(is_deleted, version) = 0"))
    check("overrides", overrides, {"anon-1": alice, "erased-anon": "00000000-0000-4000-8000-000000000403", "merged-later": "00000000-0000-4000-8000-000000000403"})
    check("raw rows of team 1", ch("SELECT toUInt32(count()) FROM sharded_events WHERE team_id = 1"), [[30]])
    results = {}
    for page in (1, 2, 3, 4, 1000):  # e01 is stored twice: more than a page of 1, and all of a page of 2
        try:
            rows = list(stream(1, page))
        except RuntimeError as error:
            check(f"events by stream, page {page}", str(error), 29)
            continue
        results[page] = rows
        check(f"events by stream, page {page}", len(rows), 29)
        check(f"no key twice, page {page}", len({(d, *r[:3]) for d, r in rows}), len(rows))
    check("the page size changes nothing", [page for page, rows in results.items() if rows != results[1000]], [])
    rows = results[3]
    by_uuid = {r[4][-3:]: r for _, r in rows}
    check("newest version wins", json.loads(by_uuid["e01"][7])["plan"], "pro")
    check("one uuid, three events", sum(r[4].endswith("e03") for _, r in rows), 3)
    check("days outside the range of Date", [[d, by_uuid[u][TIMESTAMP][:10]] for u in ("e18", "e19") for d, r in rows if r[UUID].endswith(u)], [["2129-11-05", "1950-06-01"], ["2020-07-27", "2200-01-01"]])

    # Open deletes. Kept: e09 and e22 (the person came back), e24 (merged after the delete), e27 (taken back), e28 (arrived after the request)
    reason = skip_rule(1)
    skipped = sorted([r[UUID][-3:], reason(r)] for _, r in rows if reason(r))
    check("deleted persons, up to the time of the delete", [u for u, why in skipped if why == "person"], ["e20", "e21", "e23"])
    check("deleted single events", [u for u, why in skipped if why == "event"], ["e25", "e26", "e29"])
    whole_team = skip_rule(3)
    check("deleted team", [whole_team(r) for _, r in stream(3, 3)], ["team"])
    kept = [(d, r) for d, r in rows if not reason(r)]
    check("persons before and after overrides", [len({r[6] for _, r in kept}), len({overrides.get(r[5], r[6]) for _, r in kept})], [6, 4])
    check("anon-1 now belongs to alice", [by_uuid["e02"][6], overrides[by_uuid["e02"][5]]], [anon, alice])
    raw = by_uuid["e06"][7]
    check("properties are kept as text", ["a\\u0000b" in raw, "\\ud83d" in raw, "9007199254740993" in raw, raw.count('"twice"')], [True, True, True, 2])
    check("elements chain", by_uuid["e12"][9], 'a.btn.md:flex:attr__data-id="7"href="/x;y"nth-child="1"nth-of-type="1"text="Sign \\"up\\": now;\\\\";div:nth-child="2"nth-of-type="2"')
    check("late rows found by inserted_at", ch("SELECT toDate(timestamp), toUInt32(count()) FROM sharded_events WHERE team_id = 1 AND inserted_at >= '2026-03-10 00:00:00' GROUP BY 1"), [["2026-03-01", 1]])
    counted = ch("""SELECT day, event, toUInt32(count()), toString(sum(cityHash64(uuid))) FROM (SELECT toDate(timestamp) AS day, event, distinct_id, uuid
        FROM sharded_events WHERE team_id = 1 GROUP BY day, event, distinct_id, uuid) GROUP BY day, event ORDER BY day, event""")
    streamed = {}
    for day, row in rows:
        n, total = streamed.get((day, row[0]), (0, 0))
        streamed[day, row[0]] = (n + 1, (total + int(row[2])) % 2**64)
    check("count query equals the stream", [r for r in counted], [[d, e, n, str(s)] for (d, e), (n, s) in sorted(streamed.items(), key=lambda x: (x[0][0], x[0][1].encode()))])
    check("bad dates have their own partitions", ch("SELECT DISTINCT partition FROM system.parts WHERE database = 'posthog' AND table = 'sharded_events' AND active ORDER BY partition"), [["195006"], ["197001"], ["202512"], ["202603"], ["202604"], ["202605"], ["203506"], ["220001"]])

    # AI content goes back into the event
    ai = ch("SELECT e.properties, a.input, a.output, a.output_choices FROM sharded_events e JOIN sharded_ai_events a ON a.team_id = e.team_id AND a.uuid = e.uuid WHERE e.event = '$ai_generation'")[0]
    whole = {**json.loads(ai[0]), **{k: json.loads(v) for k, v in zip(("$ai_input", "$ai_output", "$ai_output_choices"), ai[1:]) if v is not None}}
    check("AI event rebuilt", [whole["$ai_input"][0]["content"], "$ai_output" in whole, whole["$ai_output_choices"]], ["Hëllo", False, "plain text"])

    # Recording index
    index = ch("""SELECT session_id, arrayMap(x -> x.2, arraySort(x -> x.1, arrayZip(groupArrayArray(block_first_timestamps), groupArrayArray(block_urls)))), max(is_deleted)
        FROM sharded_session_replay_events WHERE team_id = 1 GROUP BY session_id ORDER BY session_id""")
    want = {}
    for row in json.loads((HERE / "recordings/expected.json").read_text(encoding="utf-8"))["index"]:
        want.setdefault(row["session_id"], []).extend(zip(row["block_first_timestamps"], row["block_urls"]))
    check("recording blocks in order", {s: urls for s, urls, gone in index if not gone}, {s: [u for _, u in sorted(b)] for s, b in want.items()})
    check("deleted recording", [s for s, _, gone in index if gone], ["session-erased"])
    check("sessions of a day without the deleted one", sessions_of("2025-10-09"), [[s, "alice"] for s in ("session-a", "session-b", "session-lost", "session-v1")])

    mirror()
    while_the_source_goes_on()


def sessions_of(day):
    table = "FROM sharded_session_replay_events WHERE team_id = 1"
    if OLD:
        return ch(f"""SELECT session_id, any(distinct_id) {table} AND min_first_timestamp >= {{d:Date}} - 1 AND min_first_timestamp < {{d:Date}} + 2
            GROUP BY session_id HAVING toDate(min(min_first_timestamp)) = {{d:Date}} AND max(is_deleted) = 0 ORDER BY session_id""", d=day)
    deleted = {s for (s,) in ch(f"SELECT session_id {table} GROUP BY session_id HAVING max(is_deleted) = 1")}
    return [row for row in ch(f"""SELECT session_id, anyIf(distinct_id, distinct_id != '') {table} AND min_first_timestamp >= {{d:Date}} - 1
        AND session_id IN (SELECT session_id {table} AND toDate(min_first_timestamp) = {{d:Date}})
        GROUP BY session_id HAVING toDate(min(min_first_timestamp)) = {{d:Date}} ORDER BY session_id""", d=day) if row[0] not in deleted]


def mirror():
    """Team 2: history meets events that came to our side and were forwarded."""
    for number in (1, 2):  # the second time must change nothing
        _, lost = copy(2, number)
        found = ch("""SELECT substring(toString(uuid), 34) u, toUInt32(count()), toUInt32(countIf(version > 0)) FROM target.events FINAL WHERE team_id = 2 GROUP BY u ORDER BY u""")
        got = {u: [n, live] for u, n, live in found}
        check(f"marked events are not doubled, pass {number}", {u: got.get(u) for u in ("f01", "f02", "f03", "f04")}, {u: [1, 1] for u in ("f01", "f02", "f03", "f04")})
        check(f"marked events without our row are reported, pass {number}", [lost, got.get("f05")], [["f05"], None])
        check(f"events that waited in the old queue, pass {number}", [got.get("f07"), got.get("f08")], [[1, 0], [1, 0]])
        check(f"direct events, also with a marker that is not ours, pass {number}", [got.get("e15"), got.get("f06"), got.get("f09")], [[1, 0]] * 3)
        check(f"known limit: one event on both sides of midnight, pass {number}", got.get("f10"), [2, 1])
    check("the live row wins", ch("SELECT properties FROM target.events FINAL WHERE uuid = '00000000-0000-7000-8000-000000000f01'"), [['{"live":true}']])
    check("midnight pairs can be listed", ch("""SELECT substring(toString(c.uuid), 34) FROM (SELECT * FROM target.events FINAL WHERE version = 0) c JOIN (SELECT * FROM target.events FINAL WHERE version > 0) l
        ON l.team_id = c.team_id AND l.uuid = c.uuid AND l.event = c.event AND l.distinct_id = c.distinct_id WHERE abs(toDate(l.timestamp) - toDate(c.timestamp)) = 1"""), [["f10"]])
    unit = "toUnixTimestamp64Micro" if OLD else "toUnixTimestamp64Milli"
    check("times agree", ch(f"""SELECT substring(toString(s.uuid), 34) FROM sharded_events s JOIN target.events l ON l.team_id = s.team_id AND l.uuid = s.uuid
        WHERE s.team_id = 2 AND l.version > 0 AND JSONExtractString(s.properties, '$mirrored_by') = '{MARKER}' AND {unit}(s.timestamp) != {unit}(l.timestamp)"""), [])


def while_the_source_goes_on():
    """Team 4: rows arrive and persons are merged between two pages."""
    dave, erin, erin_two, frank = (f"00000000-0000-4000-8000-000000000{n}" for n in (431, 441, 443, 442))

    def event(name, distinct_id, person, day):
        send(f"""INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, person_id, _timestamp)
            VALUES ('00000000-0000-7000-8000-000000000{name}', '$pageview', '{{}}', '{day} 09:00:00', 4, '{distinct_id}', '{person}', now())""")

    def during():
        event("a04", "dave", dave, "2026-05-01")  # on a day that was read already
        event("a05", "frank", "00000000-0000-4000-8000-000000000433", "2026-05-01")  # waited since before the merge
        # A squash took the override of frank away. dave and erin were merged
        send("TRUNCATE TABLE person_distinct_id_overrides")
        send(f"INSERT INTO person_distinct_id_overrides (team_id, distinct_id, person_id, is_deleted, version, _timestamp) VALUES (4, 'dave', '{erin}', 0, 1, now()), (4, 'erin', '{erin_two}', 0, 2, now())")

    load_overrides(4)
    watermark, _ = copy(4, 1, during=during)
    days = days_of(4) if OLD else days_of(4, watermark)
    if OLD:
        days = [d for (d,) in ch("SELECT DISTINCT toDate(timestamp) FROM sharded_events WHERE team_id = 4 AND inserted_at >= {w:String}", w=watermark)]
    check("days to read again", days, ["2026-05-01"])
    copy(4, 2, days=days)
    if not OLD:
        load_overrides(4)
    got = ch("""SELECT substring(toString(uuid), 34) u, toString(if(o.distinct_id != '', o.person_id, e.person_id)) FROM (SELECT * FROM target.events FINAL WHERE team_id = 4) e
        LEFT JOIN (SELECT * FROM target.person_overrides FINAL WHERE is_deleted = 0) o ON o.team_id = e.team_id AND o.distinct_id = e.distinct_id ORDER BY u""")
    persons = dict(got)
    check("rows that landed behind the cursor", [u for u in ("a04", "a05") if u not in persons], [])
    check("merge during the copy", [persons.get("a01"), persons.get("a02")], [erin, erin_two])
    check("override that was squashed during the copy", [persons.get("a03"), persons.get("a05")], [frank, frank])

    # Two properties of the target table that the copy must respect
    row = [4, "00000000-0000-7000-8000-000000000a01", "$pageview", "dave", "2026-05-01 10:00:00", '{"copied":"again"}', dave, 0]
    read = "SELECT properties FROM target.events FINAL WHERE uuid = '00000000-0000-7000-8000-000000000a01'"
    insert([row], "4/2026-05-01/1")
    check("a token that was used before drops the batch", ch(read), [["{}"]])
    insert([row], "4/2026-05-01/3")
    check("with a new token the later copy wins", ch(read), [['{"copied":"again"}']])


def main():
    names = run("docker", "ps", "-a", "--format", "{{.Names}}").split()
    if PG in names or CH in names:
        raise SystemExit(f"{PG} or {CH} exists already: another run, or a leftover. Remove it by hand if it is yours.")
    try:
        start()
        print("Postgres", pg("SELECT current_setting('server_version') v")[0][0], "ClickHouse", ch("SELECT version()")[0][0])
        checks()
    finally:
        if "--keep" not in sys.argv:
            subprocess.run(["docker", "rm", "-f", PG, CH], capture_output=True)
    print(f"{passed} passed, {failed} failed" + (" with the old rules" if OLD else ""))
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
