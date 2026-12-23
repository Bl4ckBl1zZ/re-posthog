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
import ipaddress
import json
import os
import pathlib
import re
import subprocess
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

import definitions
import pages
import sql_questions
from broad import BROAD, Broad
from compare import has_error
from traffic import FULL, Barrier, fingerprint, iso, sample_step, traffic_of

SECTIONS = ("events", "persons", "groups", "flags", "queries", "insights", "dashboards")
PAGE = 50_000     # most rows PostHog returns
ALL = (*SECTIONS, "more", "zone", *BROAD, "sql", *pages.SECTIONS, "logs")   # these only when named
LONG_AFTER = "2026-12-05"  # later times were made by the server's clock


class RefuseRedirects(urllib.request.HTTPRedirectHandler):
    """The API key must not go to another address."""

    def redirect_request(self, *_):
        return None


# Also without the proxies that environment variables may name.
OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}), RefuseRedirects)


def checked(url, allow_remote=None):
    """The traffic must not end up in a real installation by mistake."""
    parts = urllib.parse.urlsplit(url)
    if parts.scheme not in ("http", "https") or parts.hostname not in ("127.0.0.1", "localhost", "::1", allow_remote):
        raise ValueError(f"{url} is not on this machine. If it is a test installation: --allow-remote <its host name>")
    return url.rstrip("/")


class Side:
    """One installation, reached through its base URL."""

    def __init__(self, credentials, base_url=None, allow_remote=None):
        self.base = checked(base_url or credentials["base_url"], allow_remote)
        # Only the reference: what our app stores twice must stay visible.
        self.clickhouse = checked(credentials["clickhouse_url"]) if credentials.get("product") == "posthog" else None
        self.token, self.key = credentials["token"], credentials["api_key"]
        self.project = f"{self.base}/api/projects/{credentials['project_id']}"

    def call(self, method, url, body=None, headers=None, tries=5):
        if body is not None and not isinstance(body, bytes):
            body = json.dumps(body, ensure_ascii=False).encode()
        for attempt in range(tries):
            request = urllib.request.Request(url, data=body, method=method, headers={
                "Content-Type": "application/json", **(headers or {})})
            try:
                with OPENER.open(request, timeout=180) as response:
                    return json.loads(response.read() or b"null")
            except urllib.error.HTTPError as error:
                text = error.read()[:500].decode(errors="replace")
                if error.code < 500 or attempt == tries - 1:
                    raise RuntimeError(f"{method} {url.removeprefix(self.base)}: {error.code} {text}") from None
            except (urllib.error.URLError, ConnectionError, TimeoutError) as error:
                if attempt == tries - 1:
                    raise RuntimeError(f"{method} {url.removeprefix(self.base)}: {error}") from None
            time.sleep(2**attempt)

    def api(self, method, path, body=None, tries=5):
        return self.call(method, self.project + path, body, {"Authorization": f"Bearer {self.key}"}, tries)

    def set_team(self, **fields):
        """In our app an environment has these settings, a project does not."""
        url = self.project if self.clickhouse else self.project.replace("/projects/", "/environments/")
        answer = self.call("PATCH", url + "/", fields, {"Authorization": f"Bearer {self.key}"})
        for name, value in fields.items():
            if isinstance(value, (str, int)) and answer.get(name) != value:
                raise RuntimeError(f"{name} is {answer.get(name)}, not {value}")

    def check(self):
        """Raises when no question can be answered."""
        try:
            self.api("POST", "/query/", {"query": {"kind": "HogQLQuery", "query": "SELECT 1"}, "refresh": "force_blocking"}, tries=3)
        except RuntimeError as error:
            raise Gone(f"the server does not answer any more: {error}") from None

    def query(self, query, tries=5):
        answer = self.api("POST", "/query/", {"query": query, "refresh": "force_blocking"}, tries)
        if answer.get("error"):
            raise RuntimeError(f"answered 200 with an error: {answer['error']}")
        return answer

    def rows(self, sql):
        answer = self.query({"kind": "HogQLQuery", "query": sql})
        if answer.get("hasMore"):
            raise RuntimeError(f"the answer was cut off: {sql}")
        return answer["results"]

    def merge(self):
        """Makes the reference drop repeated rows now, not some day."""
        def ask(sql):
            with OPENER.open(urllib.request.Request(self.clickhouse, data=sql.encode()), timeout=300) as response:
                return response.read().decode().split()

        for table in ask("SELECT concat(database, '.', name) FROM system.tables WHERE database = 'posthog'"
                         " AND engine LIKE '%ReplacingMergeTree%' AND name LIKE '%events%'"):
            ask(f"OPTIMIZE TABLE {table} FINAL")


class Gone(Exception):
    """The server does not answer any more, so this says nothing about the question."""


class Parts:
    """Answers in files of their own, so that a recording that was stopped goes on
    where it was. Without a folder nothing is kept."""

    def __init__(self, folder=None):
        self.folder = pathlib.Path(folder) if folder else None
        if self.folder:
            self.folder.mkdir(parents=True, exist_ok=True)

    def get(self, name, make):
        if not self.folder:
            return make()
        path = self.folder / (re.sub(r"[^a-z0-9]+", "-", name) + ".json.gz")
        if path.exists():
            return load(path)
        made = make()   # nothing is saved when this raises
        if not has_error(made):   # else the next start asks again
            save(made, path)
        return made


def attempt(ask):
    """An answer, or the error in its place. compare.py never accepts an error."""
    try:
        return ask()
    except Gone:
        raise
    except Exception as error:  # whatever one side cannot do
        return {"error": f"{type(error).__name__}: {error}"}


def commit():
    """Of this repository. A worktree made on Windows has a path that git in the
    distro cannot follow."""
    root = pathlib.Path(__file__).resolve().parents[2]
    env, marker = dict(os.environ), root / ".git"
    if os.name == "posix" and marker.is_file():
        folder = marker.read_text().split(":", 1)[1].strip()
        env["GIT_DIR"] = re.sub(r"^([A-Za-z]):/", lambda found: f"/mnt/{found[1].lower()}/", folder)
    try:
        return subprocess.run(["git", "-c", "safe.directory=*", "rev-parse", "HEAD"], cwd=root, env=env,
                              capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return "unknown"


class Run:
    """`shared`: other namespaces may already be in the project."""

    def __init__(self, side, seed, events, ns, sections=SECTIONS, users=200, patience=25, log=print, shared=False, kind="plain",
                 parts=None, loaded=False):
        self.parts = Parts(parts)
        self.side, self.ns, self.sections, self.shared = side, ns, sections, shared
        self.traffic = traffic_of(kind, seed, events, ns)
        self.users, self.patience, self.log = users, patience, log
        self.loaded = loaded
        self.missing = 0    # events given up on
        self.sent_at = {}   # event number or distinct id -> wall clock, for events made relative to it
        self.lock = threading.Lock()

    def run(self, stage=None):
        """All answers. With a stage only what belongs to it, and no answers before `ask`:
        load sends the events, prepare makes cohorts, actions and experiments."""
        loaded = self.parts.get("load", self.load)
        self.go_on_from(loaded)
        if stage == "load":
            return None
        people, answers = loaded["people"], {"meta": loaded["meta"]}
        broad = Broad(self, people)
        shown = pages.Pages(self, broad)
        if self.parts.folder and set(self.sections) & set(BROAD):
            broad.prepare()
        if self.parts.folder and set(self.sections) & {*BROAD, *pages.SECTIONS}:
            self.side.set_team(timezone="UTC", week_start_day=0)   # a stop may have left another setting
        if stage == "prepare":
            return None
        for section in self.sections:
            began = time.monotonic()
            answers[section] = self.parts.get(f"section {section}", lambda section=section: attempt({
                "events": lambda: self.events(people),
                "persons": lambda: self.persons(people),
                "groups": self.groups,
                "flags": self.flags,
                "queries": self.all_queries,
                "insights": lambda: self.insights(definitions.insights(self.ns)),
                "more": lambda: self.insights(definitions.more_insights(self.ns)),
                "zone": self.zone,
                "dashboards": self.dashboards,
                "sql": lambda: sql_questions.answers(self),
                "logs": self.logs,
                **{name: getattr(broad, name) for name in BROAD},
                **{name: getattr(shown, name) for name in pages.SECTIONS},
            }[section]))
            if self.parts.folder and has_error(answers[section]):
                self.side.check()
            if answers[section].keys() == {"error"}:
                self.log(f"  {section}: {answers[section]['error']}")
                continue
            self.log(f"  {section}: {len(answers[section])} compared, {time.monotonic() - began:.1f} s")
        return answers

    def load(self):
        began = datetime.datetime.now(datetime.UTC).isoformat(timespec="seconds")
        if self.loaded:
            if not self.count():
                raise RuntimeError("the project has none of these events")
            self.find_sent_at()
            self.settle()
            twice = self.stored_twice()
            return {"people": self.people(), "sent_at": list(self.sent_at.items()), "missing": self.traffic.events - self.count(), "meta": {
                "run": str(uuid.uuid4()), "time": began, "commit": commit(), "from": self.side.base, "stored_twice": twice, **self.identity()}}
        self.refuse_old_events()
        if "replays" in self.sections:
            # Before the events: what takes recordings looks at the settings only now and then.
            console = {"capture_console_log_opt_in": True}
            self.side.set_team(session_recording_opt_in=True, **(console if self.side.clickhouse else {"settings": console}))
        if "flags" in self.sections:
            attempt(lambda: self.flag_cohort)   # an error shows up in the section
        self.send()
        if "replays" in self.sections:
            self.send_recordings()
        self.settle()
        twice = self.stored_twice()
        return {"people": self.people(), "sent_at": list(self.sent_at.items()), "missing": self.missing, "meta": {
            "run": str(uuid.uuid4()), "time": began, "commit": commit(), "from": self.side.base, "stored_twice": twice, **self.identity()}}

    def identity(self):
        """What a recording must have in common with its parts."""
        made = definitions.fingerprints()
        return {"seed": self.traffic.seed, "kind": self.traffic.kind, "events": self.traffic.events, "namespace": self.ns, "users": self.users,
                "sections": list(self.sections),
                "traffic": fingerprint(self.traffic.seed, self.traffic.events, self.ns, self.traffic.kind),
                "definitions": {name: made[name] for name in self.sections if name in made}}

    def go_on_from(self, loaded):
        """After a stop: the same recording, and the project it was made in."""
        for name, value in self.identity().items():
            if name == "definitions" and os.environ.get("QUESTIONS"):
                continue   # new questions to the same project, see broad.py
            if loaded["meta"][name] != value:
                raise RuntimeError(f"the parts were made with another {name}, delete them to start again")
        if self.traffic.n:
            return   # sent just now
        for _ in self.traffic.requests():   # names its sessions
            pass
        self.sent_at = {key: value for key, value in loaded["sent_at"]}
        self.missing = loaded["missing"]
        if (stored := self.count()) < self.traffic.n - self.missing:
            raise RuntimeError(f"the project has {stored} of the {self.traffic.n} events, delete the parts to start again")

    def find_sent_at(self):
        """When it was sent, from the events that say it: with a clock that is wrong by the
        seconds in their distinct id. Those of `far future` went right after them."""
        sql = f"SELECT toInt(toString(properties.n)), distinct_id, properties.$sent_at FROM events WHERE properties.run = '{self.ns}' AND event = "
        now = None
        for number, distinct_id, sent_at in self.side.rows(sql + "'wrong clock'"):
            device = datetime.datetime.fromisoformat(sent_at.replace("Z", "+00:00")).timestamp()
            now = round((device - int(distinct_id.removeprefix(f"{self.ns}clock-"))) * 1000)
            self.sent_at.update({number: now, distinct_id: now})
        for number, distinct_id, _ in self.side.rows(sql + "'far future'") if now else ():
            self.sent_at.update({number: now, distinct_id: now, f"{self.ns}clock-past": now})

    def refuse_old_events(self):
        only = f" WHERE properties.run = '{self.ns}'" if self.shared else ""
        if old := self.side.rows(f"SELECT count() FROM events{only}")[0][0]:
            raise RuntimeError(f"the project already has {old} events; the answers would be those of an earlier run")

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

    def send_recordings(self, limit=240):
        """Once: they have times shortly before now. Then waits until they can be found."""
        now, wanted = int(time.time() * 1000), 0
        for recording in self.traffic.recordings():
            for event in recording.requests(now)[1]:
                wanted += len(event["properties"]["$snapshot_data"])
                event["properties"]["token"] = self.side.token
                self.side.call("POST", f"{self.side.base}/s/", [event])
        began, found = time.monotonic(), 0
        while found < wanted:
            if time.monotonic() - began > limit:
                raise RuntimeError(f"{found} of {wanted} events of recordings are there after {limit} s")
            time.sleep(1)
            found = self.side.rows(f"SELECT sum(event_count) FROM raw_session_replay_events WHERE startsWith(distinct_id, '{self.ns}')")[0][0] or 0
        self.log(f"  sent recordings with {wanted} events and waited in {time.monotonic() - began:.1f} s")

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
                self.sent_at.update({key: now for event in batch.events for key in (event["properties"]["n"], event["distinct_id"])})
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
        began = since
        while True:
            count = self.count()
            if count >= self.traffic.n - self.missing:
                if time.monotonic() - began > 10:
                    self.log(f"  {self.traffic.n} events were there only after {time.monotonic() - began:.0f} s")
                return
            if count != seen:
                seen, since = count, time.monotonic()
            elif time.monotonic() - since > self.patience:
                self.log(f"  only {count} of {self.traffic.n} events arrived, going on")
                self.missing = self.traffic.n - count
                return
            time.sleep(0.5)

    def settle(self, limit=300):
        """Persons and groups are written behind the events."""
        queries = [
            f"SELECT count(), max(created_at), sum(cityHash64(toString(properties))) FROM persons WHERE properties.run = '{self.ns}'",
            f"SELECT count(), sum(cityHash64(toString(person_id))) FROM events WHERE properties.run = '{self.ns}'"]
        if set(self.sections) - {"events", "persons"}:
            queries.append(f"SELECT count(), sum(cityHash64(toString(properties))) FROM groups WHERE startsWith(key, '{self.ns}')")
        behind = (lambda: None)
        if self.side.clickhouse and self.parts.folder:
            from reference import behind   # the stages stop what writes it
        same, last, began = 0, None, time.monotonic()
        while same < 4:
            if time.monotonic() - began > limit:
                raise RuntimeError(f"persons, groups or events still change after {limit} s")
            state = [self.people(), *(self.side.rows(sql) for sql in queries), behind()]
            same = same + 1 if state == last else 0
            last = state
            time.sleep(2)

    def stored_twice(self, limit=60):
        """Rows too many, after time to clean up. A correct system ends at 0."""
        if self.side.clickhouse:
            self.side.merge()
        began = time.monotonic()
        while True:
            rows = self.side.rows(f"SELECT count() - count(DISTINCT uuid) FROM events WHERE properties.run = '{self.ns}'")[0][0]
            if not rows or time.monotonic() - began > limit:
                if rows:
                    self.log(f"  {rows} rows are stored twice, still after {limit} s")
                return rows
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
        if not self.side.clickhouse:
            return self.people_of_ours()
        only = f"startsWith(distinct_id, '{self.ns}') AND " if self.shared else ""
        sql = (f"SELECT distinct_id, toString(person_id) FROM person_distinct_ids WHERE {only}"
               "distinct_id > '{after}' ORDER BY distinct_id")
        return dict(self.pages(sql))

    def people_of_ours(self):
        """Our HogQL has no table of distinct ids, but our API has them."""
        found, address = {}, f"{self.side.project}/persons/?limit=1000"
        headers = {"Authorization": f"Bearer {self.side.key}"}
        while address:
            page = self.side.call("GET", address, None, headers)
            for person in page["results"]:
                names = person["distinct_ids"]
                if len(names) >= 10:   # a list has only the first ones
                    names = self.side.api("GET", f"/persons/{person['uuid']}/")["distinct_ids"]
                found.update({name: person["uuid"] for name in names if name.startswith(self.ns) or not self.shared})
            address = page["next"]
        return found

    def moment(self, value, sender=None):
        """A time made by the server's clock becomes seconds after sending."""
        text = str(value).replace(" ", "T")
        parsed = datetime.datetime.fromisoformat(text.replace("Z", "+00:00"))
        if parsed.tzinfo is None:
            parsed = parsed.replace(tzinfo=datetime.UTC)
        sent = self.sent_at.get(sender)
        if sent and parsed.date().isoformat() >= LONG_AFTER:
            return {"after_sending": round(parsed.timestamp() - sent / 1000, 1)}
        return parsed.astimezone(datetime.UTC).isoformat(timespec="milliseconds")

    def events(self, people):
        names = {}
        for distinct_id, person_id in sorted(people.items(), reverse=True):
            names[person_id] = distinct_id
        total = self.traffic.n
        step = sample_step(total)
        result, unknown, issues = {}, collections.defaultdict(list), {}
        columns = "uuid, event, distinct_id, toString(timestamp), properties, elements_chain, toString(person_id), toString($group_0), toString($group_1)"
        number = "toInt(toString(properties.n))"
        ranges = [(low, min(low + 5000, FULL, total), "") for low in range(0, min(FULL, total), 5000)]
        width = 5000 * step
        ranges += [(low, min(low + width, total), f" AND {number} % {step} = 0") for low in range(FULL, total, width)]
        for low, high, sample in ranges:
            for row in self.side.rows(
                    f"SELECT {number}, {columns} FROM events WHERE properties.run = '{self.ns}'"
                    f" AND {number} >= {low} AND {number} < {high}{sample} LIMIT {PAGE}"):
                n, event_id, name, distinct_id, timestamp, properties, elements, person_id, *groups = row
                properties = json.loads(properties) if isinstance(properties, str) else properties
                for key in ("$session_id", "$window_id"):
                    if isinstance(properties.get(key), str):
                        properties[key] = self.traffic.sessions.get(properties[key], properties[key])
                if is_address(properties.get("$ip")) and not properties["$ip"].startswith("203.0.113."):
                    properties["$ip"] = "address of the sender"
                if "$exception_issue_id" in properties:
                    # An id of its own on each side. Which events share it follows from the fingerprint.
                    issues.setdefault(properties["$exception_issue_id"], f"issue of {properties.get('$exception_fingerprint')}")
                    properties["$exception_issue_id"] = issues[properties["$exception_issue_id"]]
                if "$sent_at" in properties:
                    properties["$sent_at"] = self.moment(properties["$sent_at"], n)
                key = f"{n} {name}"
                stored = {
                    "distinct_id": distinct_id, "timestamp": self.moment(timestamp, n), "properties": properties,
                    "elements": elements, "person": names.get(person_id), "groups": groups}
                if str(event_id) != self.uuid_of(n):
                    key += " with another uuid"
                if not stored["person"]:
                    unknown[person_id].append((distinct_id, n, stored))
                while key in result:
                    if result[key] == stored:
                        break   # counted by stored_twice
                    key += " again"
                else:
                    result[key] = stored
        self.name_unknown(unknown)
        if total > FULL:
            result.update(self.totals())
        if not self.shared:
            strangers = self.side.rows(f"SELECT count() FROM events WHERE coalesce(toString(properties.run), '') != '{self.ns}'")[0][0]
            if strangers:
                result["events that were not sent"] = strangers
        return result

    @staticmethod
    def name_unknown(unknown):
        """Person ids without a person, as events without a profile have them. Who
        shares one with whom must be the same on both sides."""
        seen = collections.Counter()
        for rows in sorted(unknown.values(), key=lambda rows: min(row[:2] for row in rows)):
            first, *others = sorted({distinct_id for distinct_id, _, _ in rows})
            seen[first] += 1
            name = f"no person, id {seen[first]} of {first}" + (f" and {len(others)} others" if others else "")
            for _, _, stored in rows:
                stored["person"] = name

    def uuid_of(self, number):
        return str(uuid.UUID(bytes=self.traffic.digest(f"event:{number}"), version=4))

    def totals(self):
        """For the events that are not read one by one: sums per 10,000."""
        rows = self.side.rows(
            "SELECT intDiv(toInt(toString(properties.n)), 10000) AS part, event, count(), count(DISTINCT uuid), count(DISTINCT distinct_id),"
            " count(DISTINCT person_id), sum(toUnixTimestamp(timestamp)), sum(toFloat(properties.price)), sum(toFloat(properties.amount))"
            f" FROM events WHERE properties.run = '{self.ns}' AND event IN ('$pageview', '$autocapture', 'item viewed', 'purchase')"
            f" GROUP BY part, event ORDER BY part, event LIMIT {PAGE}")
        names = ("rows", "events", "distinct_ids", "persons", "time_sum", "price_sum", "amount_sum")
        return {f"part {part} {event}": dict(zip(names, values)) for part, event, *values in rows}

    def persons(self, people):
        ids = collections.defaultdict(list)
        for distinct_id, person_id in people.items():
            ids[person_id].append(distinct_id)
        uuids = {}
        if self.traffic.n <= 100_000:
            uuids = {self.uuid_of(n): f"uuid of event {n}" for n in range(self.traffic.n)}
        result, left = {}, []
        sql = ("SELECT toString(id) AS key, properties, created_at, is_identified, toString(properties.run) FROM persons"
               " WHERE key > '{after}' ORDER BY key")
        for person_id, properties, created_at, identified, run in self.pages(sql):
            names = sorted(ids.get(person_id, []))
            if not names and self.shared and run != self.ns:
                continue
            properties = json.loads(properties) if isinstance(properties, str) else properties
            sender = next((name for name in names if name in self.sent_at), None)
            person = {
                "distinct_ids": names,
                "properties": {key: uuids.get(value, value) if isinstance(value, str) else value for key, value in properties.items()},
                "created_at": self.moment(created_at, sender),
                "identified": bool(identified) if identified in (0, 1) else identified}
            if not names:
                left.append(person)
                continue
            key = names[0]
            while key in result:
                key += " again"
            result[key] = person
        for person_id in ids.keys() - {people[name] for person in result.values() for name in person["distinct_ids"]}:
            result[min(ids[person_id])] = {"distinct_ids": sorted(ids[person_id]), "missing": True}
        for number, person in enumerate(sorted(left, key=lambda person: json.dumps(person, sort_keys=True))):
            result[f"left without a distinct id {number}"] = person
        return result

    def groups(self):
        rows = self.side.rows(f"SELECT index, key, properties FROM groups WHERE startsWith(key, '{self.ns}') ORDER BY index, key LIMIT {PAGE}")
        return {f"{index} {key}": json.loads(properties) if isinstance(properties, str) else properties for index, key, properties in rows}

    @functools.cached_property
    def cohort_ids(self):
        return self.parts.get("cohorts", self.make_cohorts)

    def make_cohorts(self):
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
        cohort = attempt(lambda: {"id": self.flag_cohort})
        wanted = definitions.flags(self.ns, cohort.get("id"))
        if "error" in cohort:   # the other flags can still be compared
            del wanted["cohort"]
        for name, filters in wanted.items():
            self.side.api("POST", "/feature_flags/", {"key": prefix + name, "name": name, "active": True, "filters": filters})

        def ask(distinct_id, company):
            answer = self.side.call("POST", f"{self.side.base}/flags/?v=2", {
                "token": self.side.token, "distinct_id": distinct_id, "groups": {"company": company}})
            if answer.get("errorsWhileComputingFlags"):
                raise RuntimeError(f"errorsWhileComputingFlags for {distinct_id}")
            return {key.removeprefix(prefix): {
                "enabled": flag["enabled"], "variant": flag.get("variant"), "payload": flag["metadata"].get("payload"),
                "reason": flag["reason"]["code"], "condition": flag["reason"].get("condition_index"), "failed": flag.get("failed", False)}
                for key, flag in answer["flags"].items() if key.startswith(prefix)}

        asked = self.traffic.asked(self.users)
        # New definitions reach the flag service through a cache.
        # It answers with errors while it does not know the cohort, see flag_cohort.
        deadline = time.monotonic() + 330
        while True:
            first = attempt(lambda: ask(*asked[0]))
            if len(first) == len(wanted):
                break
            if time.monotonic() > deadline:
                raise RuntimeError(f"the flag service does not know the new flags: {first.get('error', len(first))}")
            time.sleep(2)
        with concurrent.futures.ThreadPoolExecutor(8) as pool:
            return dict(zip([name for name, _ in asked], pool.map(lambda pair: ask(*pair), asked)))

    def all_queries(self):
        """Without cohorts, the other queries can still be compared."""
        ids = attempt(lambda: self.cohort_ids)
        if ids.keys() == {"error"}:
            missing = definitions.query_names() - definitions.hogql(self.ns, {}).keys()
            return {**self.queries(definitions.hogql(self.ns, {})), **dict.fromkeys(missing, ids)}
        return self.queries(definitions.hogql(self.ns, ids))

    def queries(self, wanted):
        def ask(sql):
            answer = self.side.query({"kind": "HogQLQuery", "query": sql})
            return {"columns": answer.get("columns"), "types": answer.get("types"), "rows": answer["results"], "has_more": answer.get("hasMore")}

        return {name: attempt(lambda sql=sql: ask(sql)) for name, sql in wanted.items()}

    def insights(self, wanted):
        def ask(query):
            answer = self.side.query(query)
            return {"rows": tidy(query["kind"], answer["results"]), "has_more": answer.get("hasMore")}

        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            return dict(zip(wanted, pool.map(lambda query: attempt(lambda: ask(query)), wanted.values())))

    def zone(self):
        """The same questions in a project with another time zone."""
        self.side.set_team(timezone=definitions.ZONE)
        try:
            return {**self.insights(definitions.zone_insights(self.ns)), **self.queries(definitions.zone_hogql(self.ns))}
        finally:
            self.side.set_team(timezone="UTC")

    def logs(self):
        """Sent here and not in `load`: other services of PostHog take them."""
        import logs_section

        def send():
            now = int(time.time() * 1000)
            try:
                logs_section.send(self.side, now)
            except RuntimeError as error:   # its last part makes alerts, which no question needs
                self.log(f"  not all of the logs section was sent: {error}")
            return now

        now, deadline = self.parts.get("logs sent", send), time.monotonic() + 240
        while not logs_section.settled(self.side):
            if time.monotonic() > deadline:
                raise RuntimeError("the logs cannot be read after 4 minutes")
            time.sleep(2)
        return logs_section.answers(self.side, now)

    def dashboards(self):
        """Also what each tile shows."""
        dashboard = self.side.api("POST", "/dashboards/", {"name": f"{self.ns}Übersicht", "description": "a\nb"})["id"]
        result, names, wanted = {}, {}, definitions.insights(self.ns)
        for name, query in wanted.items():
            saved = self.side.api("POST", "/insights/", {
                "name": f"{self.ns}{name}", "query": {"kind": "InsightVizNode", "source": query}, "dashboards": [dashboard], "saved": True})
            read = self.side.api("GET", f"/insights/{saved['id']}/")
            names[saved["id"]] = name
            result[f"insight {name}"] = {"name": read["name"], "query": read["query"], "on_dashboard": dashboard in read["dashboards"]}
        read = self.side.api("GET", f"/dashboards/{dashboard}/?refresh=force_blocking")
        for tile in read["tiles"]:
            name = names[tile["insight"]["id"]]
            result[f"tile {name}"] = attempt(lambda tile=tile, name=name: tidy(wanted[name]["kind"], tile["insight"]["result"]))
        result["dashboard"] = {"name": read["name"], "description": read["description"],
                               "tiles": sorted(tile["insight"]["name"] for tile in read["tiles"])}
        return result


def is_address(value):
    try:
        return isinstance(value, str) and bool(ipaddress.ip_address(value))
    except ValueError:
        return False


def tidy(kind, results):
    """What a user sees of an insight, in the order they see it, without links and
    ids. A field that an answer does not have stays absent."""
    def pick(row, *names):
        return {name: row[name] for name in names if name in row}

    if kind in ("TrendsQuery", "LifecycleQuery", "StickinessQuery"):
        return [{**pick(row, "label", "count", "data", "days", "labels", "breakdown_value", "aggregated_value", "compare", "compare_label", "status"),
                 "series": pick(row.get("action") or {}, "order", "name", "custom_name", "math")} for row in results]
    if kind == "FunnelsQuery" and isinstance(results, dict):   # time to convert
        return pick(results, "bins", "average_conversion_time")
    if kind == "FunnelsQuery" and results and "data" in results[0]:   # over time
        return [pick(row, "count", "data", "days", "labels", "breakdown_value") for row in results]
    if kind == "FunnelsQuery":
        return [tidy(kind, row) if isinstance(row, list) else pick(
            row, "order", "name", "custom_name", "count", "average_conversion_time", "median_conversion_time", "breakdown", "breakdown_value")
            for row in results]
    if kind == "RetentionQuery":
        return [{**pick(row, "date", "label", "breakdown_value"), "values": [pick(value, "count", "label") for value in row["values"]]} for row in results]
    if kind == "PathsQuery":   # drawn as a graph, and PostHog orders equal values at random
        return sorted((pick(row, "source", "target", "value", "average_conversion_time") for row in results),
                      key=lambda row: (row["source"], row["target"]))
    raise ValueError(kind)


def save(answers, path):
    text = json.dumps(answers, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
    if str(path).endswith(".gz"):
        text = gzip.compress(text, 9, mtime=0)
    with open(f"{path}.part", "wb") as file:
        file.write(text)
    os.replace(f"{path}.part", path)


def load(path):
    with open(path, "rb") as file:
        data = file.read()
    if data[:2] == b"\x1f\x8b":
        data = gzip.decompress(data)
    return json.loads(data)


