"""Send the traffic to one base URL, wait until it is processed, and read back
everything that is compared, through public API only. The result is plain JSON
without ids and times that differ between two correct runs.
"""

import collections
import concurrent.futures
import copy
import datetime
import functools
import gzip
import json
import threading
import time
import urllib.error
import urllib.request

import definitions
from traffic import Barrier, Traffic, iso

SECTIONS = ("events", "persons", "groups", "flags", "queries", "insights", "dashboards")
FULL = 20_000     # events up to this number are compared one by one
SAMPLE = 50_000   # and about so many of the rest
PAGE = 50_000     # most rows PostHog returns
LONG_AFTER = "2026-12-05"  # later times were made by the server's clock


class Side:
    """One installation, reached through its base URL."""

    def __init__(self, credentials, base_url=None):
        self.base = (base_url or credentials["base_url"]).rstrip("/")
        self.token, self.key = credentials["token"], credentials["api_key"]
        self.project = f"{self.base}/api/projects/{credentials['project_id']}"

    def call(self, method, url, body=None, headers=None, tries=5):
        if body is not None and not isinstance(body, bytes):
            body = json.dumps(body, ensure_ascii=False).encode()
        for attempt in range(tries):
            request = urllib.request.Request(url, data=body, method=method, headers={
                "Content-Type": "application/json", **(headers or {})})
            try:
                with urllib.request.urlopen(request, timeout=180) as response:
                    return json.loads(response.read() or b"null")
            except urllib.error.HTTPError as error:
                text = error.read()[:500].decode(errors="replace")
                if error.code < 500 or attempt == tries - 1:
                    raise RuntimeError(f"{method} {url.removeprefix(self.base)}: {error.code} {text}") from None
            except (urllib.error.URLError, ConnectionError, TimeoutError) as error:
                if attempt == tries - 1:
                    raise RuntimeError(f"{method} {url.removeprefix(self.base)}: {error}") from None
            time.sleep(2**attempt)

    def api(self, method, path, body=None):
        return self.call(method, self.project + path, body, {"Authorization": f"Bearer {self.key}"})

    def query(self, query):
        return self.api("POST", "/query/", {"query": query, "refresh": "force_blocking"})

    def rows(self, sql):
        return self.query({"kind": "HogQLQuery", "query": sql})["results"]


def attempt(ask):
    """An answer, or the error in its place. compare.py never accepts an error."""
    try:
        return ask()
    except Exception as error:  # whatever one side cannot do
        return {"error": f"{type(error).__name__}: {error}"}


class Run:
    def __init__(self, side, seed, events, ns, sections=SECTIONS, users=200, patience=25, log=print):
        self.side, self.ns, self.sections = side, ns, sections
        self.traffic = Traffic(seed, events, ns)
        self.users, self.patience, self.log = users, patience, log
        self.missing = 0    # events given up on
        self.sent_at = {}   # event number -> wall clock, for the events made relative to it
        self.lock = threading.Lock()

    def run(self):
        if "flags" in self.sections:
            attempt(lambda: self.flag_cohort)   # an error shows up in the section
        self.send()
        self.settle()
        answers = {"meta": {
            "seed": self.traffic.seed, "events": self.traffic.events, "namespace": self.ns,
            "sections": list(self.sections)}}
        people = attempt(self.people)
        if people.keys() == {"error"}:
            answers["meta"]["error"] = people["error"]
            people = {}
        for section in self.sections:
            began = time.monotonic()
            answers[section] = attempt({
                "events": lambda: self.events(people),
                "persons": lambda: self.persons(people),
                "groups": self.groups,
                "flags": self.flags,
                "queries": lambda: self.queries(self.cohort_ids),
                "insights": self.insights,
                "dashboards": self.dashboards,
            }[section])
            if answers[section].keys() == {"error"}:
                self.log(f"  {section}: {answers[section]['error']}")
                continue
            self.log(f"  {section}: {len(answers[section])} compared, {time.monotonic() - began:.1f} s")
        return self.without_namespace(answers)

    # Sending

    def send(self):
        began = time.monotonic()
        with concurrent.futures.ThreadPoolExecutor(8) as pool:
            last = {}
            for item in self.traffic.requests():
                if isinstance(item, Barrier):
                    for future in last.values():
                        future.result()
                    last = {}
                    self.wait()
                else:
                    before = last.get(item.stream)
                    last[item.stream] = pool.submit(self.post, item, before)
        self.log(f"  sent {self.traffic.n} events and waited in {time.monotonic() - began:.1f} s")

    def post(self, batch, before):
        if before:
            before.result()
        body = {"api_key": self.side.token, "batch": batch.events}
        now = int(time.time() * 1000)
        if batch.clock_error is not None:
            device = now + batch.clock_error * 1000
            body["sent_at"] = iso(device)
            body["batch"] = copy.deepcopy(batch.events)
            for event in body["batch"]:
                event["timestamp"] = iso(device - event.pop("age_ms"))
        if batch.events[0]["event"] in ("wrong clock", "far future"):
            with self.lock:
                self.sent_at.update({event["properties"]["n"]: now for event in batch.events})
        data = json.dumps(body, ensure_ascii=False, separators=(",", ":")).encode()
        headers = {}
        if batch.gzip:
            data = gzip.compress(data, 1)
            headers["Content-Encoding"] = "gzip"
        self.side.call("POST", self.side.base + batch.path, data, headers)

    def count(self):
        return self.side.rows(f"SELECT count(DISTINCT toString(properties.n)) FROM events WHERE properties.run = '{self.ns}'")[0][0]

    def wait(self):
        """Until every event sent so far can be queried, or none has arrived for a
        while. Then events are missing, and the comparison says which."""
        seen, since = -1, time.monotonic()
        while True:
            count = self.count()
            if count >= self.traffic.n - self.missing:
                return
            if count != seen:
                seen, since = count, time.monotonic()
            elif time.monotonic() - since > self.patience:
                self.log(f"  only {count} of {self.traffic.n} events arrived, going on")
                self.missing = self.traffic.n - count
                return
            time.sleep(0.5)

    def settle(self):
        """Persons and groups are written behind the events."""
        same, last = 0, None
        while same < 4:
            state = [attempt(lambda sql=sql: self.side.rows(sql)) for sql in (
                f"SELECT count(), max(created_at), sum(cityHash64(toString(properties))) FROM persons WHERE properties.run = '{self.ns}'",
                "SELECT count(), sum(cityHash64(concat(toString(person_id), distinct_id))) FROM person_distinct_ids"
                f" WHERE startsWith(distinct_id, '{self.ns}')",
                f"SELECT count(), sum(cityHash64(toString(properties))) FROM groups WHERE startsWith(key, '{self.ns}')",
                f"SELECT count(), sum(cityHash64(toString(person_id))) FROM events WHERE properties.run = '{self.ns}'")]
            same = same + 1 if state == last else 0
            last = state
            time.sleep(2)

    # Reading

    def pages(self, sql, start=""):
        """Keyset pages over the first column, a string."""
        after = start
        while True:
            rows = self.side.rows(sql.format(after=after.replace("\\", "\\\\").replace("'", "\\'")) + f" LIMIT {PAGE}")
            yield from rows
            if len(rows) < PAGE:
                return
            after = rows[-1][0]

    def people(self):
        """distinct id -> person id"""
        sql = (f"SELECT distinct_id, toString(person_id) FROM person_distinct_ids WHERE startsWith(distinct_id, '{self.ns}')"
               " AND distinct_id > '{after}' ORDER BY distinct_id")
        return dict(self.pages(sql))

    def moment(self, value, number=None):
        """A time made by the server's clock becomes seconds after sending."""
        text = str(value).replace(" ", "T")
        parsed = datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))
        if parsed.tzinfo is None:
            parsed = parsed.replace(tzinfo=datetime.UTC)
        if parsed.year < 2100 and parsed.date().isoformat() < LONG_AFTER:
            return parsed.astimezone(datetime.UTC).isoformat(timespec="milliseconds")
        sent = self.sent_at.get(number)
        return {"after_sending": round(parsed.timestamp() - sent / 1000, 1)} if sent else "server time"

    def events(self, people):
        names = {}
        for distinct_id, person_id in sorted(people.items(), reverse=True):
            names[person_id] = distinct_id
        total = self.traffic.n
        step = max(1, total // SAMPLE)
        result = {}
        self.extra_rows = 0
        columns = "uuid, event, distinct_id, toString(timestamp), properties, elements_chain, toString(person_id), toString($group_0), toString($group_1)"
        number = "toInt(toString(properties.n))"
        ranges = [(low, min(low + 5000, FULL, total), "") for low in range(0, min(FULL, total), 5000)]
        width = 5000 * step
        ranges += [(low, min(low + width, total), f" AND {number} % {step} = 0") for low in range(FULL, total, width)]
        for low, high, sample in ranges:
            for row in self.side.rows(
                    f"SELECT {number}, {columns} FROM events WHERE properties.run = '{self.ns}'"
                    f" AND {number} >= {low} AND {number} < {high}{sample} LIMIT {PAGE}"):
                n, uuid, name, distinct_id, timestamp, properties, elements, person_id, *groups = row
                properties = json.loads(properties) if isinstance(properties, str) else properties
                for key in ("$session_id", "$window_id"):
                    if key in properties:
                        properties[key] = str(properties[key])[:13]   # the time; the rest depends on the namespace
                if not str(properties.get("$ip", "203.0.113.")).startswith("203.0.113."):
                    properties["$ip"] = "address of the sender"
                if "$sent_at" in properties:
                    properties["$sent_at"] = self.moment(properties["$sent_at"], n)
                key = f"{n} {name}"
                stored = {
                    "distinct_id": distinct_id, "timestamp": self.moment(timestamp, n), "properties": properties,
                    "elements": elements, "person": names.get(person_id, "none"), "groups": groups}
                if str(uuid) != self.uuid_of(n):
                    key += " with another uuid"
                if key in result:
                    # Same key twice: a retry not merged yet. Another content is a difference.
                    if result[key] == stored:
                        self.extra_rows += 1
                        continue
                    key += " again"
                result[key] = stored
        if self.extra_rows:
            self.log(f"  {self.extra_rows} rows are stored twice with the same key")
        if total > FULL:
            result.update(self.totals())
        return result

    def uuid_of(self, number):
        import uuid

        return str(uuid.UUID(bytes=self.traffic.digest(f"event:{number}"), version=4))

    def totals(self):
        """For the events that are not read one by one: sums per 10,000."""
        rows = self.side.rows(
            "SELECT intDiv(toInt(toString(properties.n)), 10000) AS part, event, count(DISTINCT uuid), count(DISTINCT distinct_id),"
            " count(DISTINCT person_id), sum(toUnixTimestamp(timestamp)), sum(toFloat(properties.price)), sum(toFloat(properties.amount))"
            f" FROM events WHERE properties.run = '{self.ns}' AND event IN ('$pageview', '$autocapture', 'item viewed', 'purchase')"
            f" GROUP BY part, event ORDER BY part, event LIMIT {PAGE}")
        names = ("events", "distinct_ids", "persons", "time_sum", "price_sum", "amount_sum")
        return {f"part {part} {event}": dict(zip(names, values)) for part, event, *values in rows}

    def persons(self, people):
        ids = collections.defaultdict(list)
        for distinct_id, person_id in people.items():
            ids[person_id].append(distinct_id)
        uuids = {}
        if self.traffic.n <= 100_000:
            uuids = {self.uuid_of(n): f"uuid of event {n}" for n in range(self.traffic.n)}
        result = {}
        sql = "SELECT toString(id) AS key, properties, created_at, is_identified FROM persons WHERE key > '{after}' ORDER BY key"
        for person_id, properties, created_at, identified in self.pages(sql):
            if person_id not in ids:
                continue
            properties = json.loads(properties) if isinstance(properties, str) else properties
            result[min(ids[person_id])] = {
                "distinct_ids": sorted(ids[person_id]),
                "properties": {key: uuids.get(value, value) if isinstance(value, str) else value for key, value in properties.items()},
                "created_at": self.moment(created_at), "identified": bool(identified)}
        for person_id in ids.keys() - {people[name] for name in result}:
            result[min(ids[person_id])] = {"distinct_ids": sorted(ids[person_id]), "missing": True}
        return result

    def groups(self):
        rows = self.side.rows(f"SELECT index, key, properties FROM groups WHERE startsWith(key, '{self.ns}') ORDER BY index, key LIMIT {PAGE}")
        return {f"{index} {key}": json.loads(properties) if isinstance(properties, str) else properties for index, key, properties in rows}

    @functools.cached_property
    def cohort_ids(self):
        ids = {}
        for name, filters in definitions.cohorts(self.ns).items():
            ids[name] = self.side.api("POST", "/cohorts/", {"name": f"{self.ns}{name}", "filters": filters})["id"]
        deadline = time.monotonic() + 300
        for name, number in ids.items():
            while True:
                cohort = self.side.api("GET", f"/cohorts/{number}/")
                if cohort["last_calculation"] and not cohort["is_calculating"]:
                    break
                if time.monotonic() > deadline:
                    raise RuntimeError(f"cohort {name} was not calculated in 5 minutes: {cohort.get('last_error_message')}")
                time.sleep(1)
        return ids

    @functools.cached_property
    def flag_cohort(self):
        """Flags that use a cohort fail while the flag service still caches a list
        of cohorts without it, 5 minutes in PostHog. So this one is made first."""
        filters = definitions.cohorts(self.ns)["payers"]
        return self.side.api("POST", "/cohorts/", {"name": f"{self.ns}for flags", "filters": filters})["id"]

    def flags(self):
        prefix = f"{self.ns[0]}_"
        wanted = definitions.flags(self.ns, self.flag_cohort)
        for name, filters in wanted.items():
            self.side.api("POST", "/feature_flags/", {"key": prefix + name, "name": name, "active": True, "filters": filters})

        def ask(distinct_id, company):
            answer = self.side.call("POST", f"{self.side.base}/flags/?v=2", {
                "token": self.side.token, "distinct_id": distinct_id, "groups": {"company": company}})
            if answer.get("errorsWhileComputingFlags"):
                raise RuntimeError(f"errorsWhileComputingFlags for {distinct_id}")
            return {key.removeprefix(prefix): [flag["enabled"], flag.get("variant"), flag["metadata"].get("payload"), flag["reason"]["code"]]
                    for key, flag in answer["flags"].items() if key.startswith(prefix)}

        users = self.traffic.users[:: max(1, len(self.traffic.users) // self.users)]
        # New definitions reach the flag service through a cache.
        # It answers with errors while it does not know the cohort, see flag_cohort.
        deadline = time.monotonic() + 330
        while True:
            first = attempt(lambda: ask(users[0].id, users[0].company))
            if len(first) == len(wanted):
                break
            if time.monotonic() > deadline:
                raise RuntimeError(f"the flag service does not know the new flags: {first.get('error', len(first))}")
            time.sleep(2)
        asked = [(name, user.company) for user in users for name in (user.id, user.anon)] + [(f"{self.ns}stranger", "nowhere")]
        with concurrent.futures.ThreadPoolExecutor(8) as pool:
            return dict(zip([name for name, _ in asked], pool.map(lambda pair: ask(*pair), asked)))

    def queries(self, cohort_ids):
        return {name: attempt(lambda sql=sql: self.side.rows(sql)) for name, sql in definitions.hogql(self.ns, cohort_ids).items()}

    def insights(self):
        return {name: attempt(lambda query=query: tidy(query["kind"], self.side.query(query)["results"])) for name, query in definitions.insights(self.ns).items()}

    def dashboards(self):
        dashboard = self.side.api("POST", "/dashboards/", {"name": f"{self.ns}Übersicht", "description": "a\nb"})["id"]
        result = {}
        for name, query in definitions.insights(self.ns).items():
            saved = self.side.api("POST", "/insights/", {
                "name": f"{self.ns}{name}", "query": {"kind": "InsightVizNode", "source": query}, "dashboards": [dashboard], "saved": True})
            read = self.side.api("GET", f"/insights/{saved['id']}/")
            result[f"insight {name}"] = {"name": read["name"], "query": read["query"], "on_dashboard": dashboard in read["dashboards"]}
        read = self.side.api("GET", f"/dashboards/{dashboard}/")
        result["dashboard"] = {"name": read["name"], "description": read["description"],
                               "tiles": sorted(tile["insight"]["name"] for tile in read["tiles"])}
        return result

    def without_namespace(self, answers):
        text = json.dumps({**answers, "meta": None}, ensure_ascii=False)
        return {**json.loads(text.replace(self.ns, "")), "meta": answers["meta"]}


def tidy(kind, results):
    """The numbers of an insight, without links, ids and labels for the interface."""
    def pick(row, *names):
        return {name: row.get(name) for name in names}

    if kind == "TrendsQuery":
        rows = [pick(row, "label", "count", "data", "days", "breakdown_value") for row in results]
        return sorted(rows, key=lambda row: str((row["label"], row["breakdown_value"])))
    if kind == "FunnelsQuery":
        return [pick(row, "order", "name", "count", "average_conversion_time", "median_conversion_time") for row in results]
    if kind == "RetentionQuery":
        return [{"date": row["date"], "counts": [value["count"] for value in row["values"]]} for row in results]
    if kind == "PathsQuery":
        return sorted((pick(row, "source", "target", "value", "average_conversion_time") for row in results),
                      key=lambda row: (row["source"], row["target"]))
    raise ValueError(kind)


def save(answers, path):
    text = json.dumps(answers, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
    if str(path).endswith(".gz"):
        text = gzip.compress(text, 9, mtime=0)
    with open(path, "wb") as file:
        file.write(text)


def load(path):
    with open(path, "rb") as file:
        data = file.read()
    if data[:2] == b"\x1f\x8b":
        data = gzip.decompress(data)
    return json.loads(data)


