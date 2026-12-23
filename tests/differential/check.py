"""Is an answer file complete? Compared with what was sent, not with the other
side: two sides that lost the same events agree, and are both wrong.
"""

import collections
import datetime

import definitions
import pages
import sql_questions
from compare import MISSING, has_error
import wide
from traffic import FULL, SENT, Barrier, fingerprint, selected, traffic_of


def in_utc(text):
    if text.endswith("Z"):
        return text
    return datetime.datetime.fromisoformat(text).astimezone(datetime.UTC).isoformat(timespec="milliseconds").replace("+00:00", "Z")


class Expected:
    """What traffic.py sent for one seed, size and namespace."""

    def __init__(self, seed, events, ns, strip=False, kind="plain"):
        self.traffic = traffic_of(kind, seed, events, ns)
        self.fingerprint = fingerprint(seed, events, ns, kind)
        self.parts = collections.defaultdict(set)   # as Run.totals names them
        self.events, self.with_profile, self.group_keys = {}, set(), set()
        self.values = collections.defaultdict(set)   # (distinct id, property) -> values sent
        clean = (lambda text: text.replace(ns, "")) if strip else (lambda text: text)
        for batch in self.traffic.requests():
            if isinstance(batch, Barrier):
                continue
            for event in batch.events:
                properties, distinct_id = event["properties"], clean(event["distinct_id"][:200])
                if selected(properties["n"], events):
                    self.events[f"{properties['n']} {event['event']}"] = (
                        distinct_id, None if batch.clock_error is not None else in_utc(event["timestamp"]))
                if properties.get("$process_person_profile") is not False:
                    self.with_profile.add(distinct_id)
                    if "$anon_distinct_id" in properties:
                        self.with_profile.add(clean(properties["$anon_distinct_id"]))
                if event["event"] in ("$pageview", "$autocapture", "item viewed", "purchase"):
                    self.parts[f"part {properties['n'] // 10_000} {event['event']}"].add(properties["n"])
                if event["event"] == "$groupidentify":
                    self.group_keys.add(clean(properties["$group_key"]))
                for key in SENT:
                    if key in properties:
                        self.values[distinct_id, key].add(properties[key])

    def was_sent(self, person_ids, key, value):
        return isinstance(value, (str, int)) and any(value in self.values[name, key] for name in person_ids)


def problems(answers, expected, sections, label):
    """Yields (path, wanted, found) for everything that is not there or not as sent."""
    meta = answers["meta"]
    if meta.get("traffic") != expected.fingerprint:
        yield f"{label} was collected with another traffic.py", expected.fingerprint, meta.get("traffic")
    made = definitions.fingerprints()
    for name in sections:
        if name in made and name in meta["sections"] and meta.get("definitions", {}).get(name) != made[name]:
            yield f"{label} was collected with other definitions of {name}", made[name], meta.get("definitions", {}).get(name)
        if name not in meta["sections"] or name not in answers:
            yield f"{label} has no section {name}", "answers", MISSING
            continue
        body = answers[name]
        if has_error(body):
            continue   # compare.py reports it
        if not body:
            yield f"{label} has nothing in {name}", "answers", body
            continue
        if name == "flags":
            yield from _flags(f"{label}: flags", body, expected, meta["users"])
        elif name in ("events", "persons", "groups"):
            yield from {"events": _events, "persons": _persons, "groups": _groups}[name](f"{label}: {name}", body, expected)
        else:
            yield from _named(f"{label}: {name}", name, body)
    if meta.get("stored_twice") != 0:
        yield f"{label} stores events twice for good", 0, meta.get("stored_twice", MISSING)


def _events(where, body, expected):
    parts = expected.parts if len(expected.events) > FULL else {}
    for key in sorted(body.keys() - expected.events.keys() - parts.keys()):
        yield f"{where}/{key}", MISSING, "never sent"
    for key, numbers in parts.items():
        if body.get(key, {}).get("rows") != len(numbers):
            yield f"{where}/{key}/rows", len(numbers), body.get(key, {}).get("rows", MISSING)
    for key, (distinct_id, timestamp) in expected.events.items():
        stored = body.get(key)
        if stored is None:
            yield f"{where}/{key}", "sent", MISSING
            continue
        if stored["distinct_id"] != distinct_id:
            yield f"{where}/{key}/distinct_id", distinct_id, stored["distinct_id"]
        if timestamp and expected.traffic.window[0] <= timestamp < expected.traffic.window[1] and stored["timestamp"] != timestamp.replace("Z", "+00:00"):
            yield f"{where}/{key}/timestamp", timestamp, stored["timestamp"]


def _persons(where, body, expected):
    known = {name for person in body.values() for name in person["distinct_ids"]}
    for name in sorted(expected.with_profile - known):
        yield f"{where}/{name}", "a person", MISSING


def _groups(where, body, expected):
    for key in sorted(expected.group_keys - {name.split(" ", 1)[1] for name in body}):
        yield f"{where}/{key}", "a group", MISSING


def _flags(where, body, expected, users):
    wanted = definitions.flags("x~", 0).keys()
    asked = {name for name, _ in expected.traffic.asked(users)}
    for user in sorted(asked ^ body.keys()):
        yield f"{where}/{user}", *(("an answer", MISSING) if user in asked else (MISSING, "never asked"))
    for user, flags in body.items():
        if wanted != flags.keys():
            yield f"{where}/{user}", sorted(wanted), sorted(flags)


def _named(where, section, body):
    if section == "people":   # which there are depends on the answers
        return
    if section in ("wide", "random", "web", "experiments"):   # with random options, nothing can be right
        for name in sorted(wide.names(section) ^ body.keys()):
            yield f"{where}/{name}", *(("an answer", MISSING) if name not in body else (MISSING, "not in wide.py"))
        return
    if section == "logs":
        import logs_section

        for name in sorted(logs_section.names() ^ body.keys()):
            yield f"{where}/{name}", *(("an answer", MISSING) if name not in body else (MISSING, "not in logs_section.py"))
        return
    if section in pages.SECTIONS:
        for name in sorted(pages.names(section) ^ body.keys()):
            yield f"{where}/{name}", *(("an answer", MISSING) if name not in body else (MISSING, "not in pages.py"))
        return
    if section == "sql":
        for name in sorted(sql_questions.questions().keys() ^ body.keys()):
            yield f"{where}/{name}", *(("an answer", MISSING) if name not in body else (MISSING, "not in sql_questions.json"))
        for name, question in sql_questions.questions().items():
            if body.get(name, {}).get("rows") == [] and not question.get("empty"):
                yield f"{where}/{name}", "rows", []
        return
    names = {"queries": definitions.query_names, "insights": definitions.insight_names, "dashboards": definitions.dashboard_names,
             "more": definitions.more_names, "zone": definitions.zone_names}[section]()
    for name in sorted(names ^ body.keys()):
        yield f"{where}/{name}", *(("an answer", MISSING) if name in names else (MISSING, "not in definitions.py"))
    for name in sorted(names & body.keys()):
        answer = body[name]
        if isinstance(answer, dict) and "rows" in answer:
            answer = answer["rows"]
        if not answer and name not in definitions.MAY_BE_EMPTY:
            yield f"{where}/{name}", "an answer", answer
