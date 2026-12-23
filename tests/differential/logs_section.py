"""Logs and traces for both sides: what is sent, and what is asked about it.

    send(side, now_ms)       sends logs and spans, and makes views, a rule and alerts
    settled(side)            whether all of it can be read
    answers(side, now_ms)    {name of the question: plain JSON}
    names()                  the names of all questions

The data is the same in every run. Its times are counted from the last full six hours before
now_ms, so that charts have the same bars on both sides, and are less than a day old: PostHog
replaces older ones. All names of services start with "v~".
"""

import base64
import datetime
import functools
import gzip
import json
import random
import re
import time
import urllib.error
import urllib.parse
import urllib.request

LOGS, TRACES, LATE = 5000, 500, 20
HOUR = 3600
OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))   # not through a proxy that the environment names
LENGTH = 16 * HOUR   # everything is in the 16 hours before the base
SERVICES = ("v~api", "v~web", "v~worker")
LEVELS = ((1, "TRACE"), (5, "DEBUG"), (9, "INFO"), (9, "Information"), (13, "WARN"), (13, "warning"), (17, "ERROR"), (21, "FATAL"),
          (17, ""), (0, "error"), (0, ""), (10, "info2"))
WEIGHTS = (2, 8, 40, 4, 12, 3, 14, 2, 2, 2, 2, 1)
ROUTES = ("/pay", "/cart", "/api/users/{id}", "/search?q=a&b=1")
OPERATIONS = ("GET /pay", "SELECT orders", "charge card", "render")


def base_of(now_ms):
    return now_ms // 1000 // (6 * HOUR) * 6 * HOUR


def value(plain):
    if isinstance(plain, bool):
        return {"boolValue": plain}
    if isinstance(plain, int):
        return {"intValue": str(plain)}
    if isinstance(plain, float):
        return {"doubleValue": plain}
    if isinstance(plain, bytes):
        return {"bytesValue": base64.b64encode(plain).decode()}
    if isinstance(plain, list):
        return {"arrayValue": {"values": [value(one) for one in plain]}}
    if isinstance(plain, dict):
        return {"kvlistValue": {"values": pairs(plain)}}
    return {"stringValue": plain}


def pairs(plain):
    return [{"key": key, "value": value(one)} for key, one in plain.items()]


def resource(service):
    return {"attributes": pairs({"service.name": service, "host.name": f"host-{len(service)}", "service.version": "1.2.0",
                                 "deployment.environment": "test", "process.pid": 4711})}


def trace_of(number):
    return f"{0xabc0000000000000000000000000 + number:032x}"


def span_of(number, part):
    return f"{0xa100000000000000 + number * 16 + part:016x}"


def body(rng, n):
    kind = n % 50
    if kind == 0:
        return {"kvlistValue": {"values": pairs({"message": "structured", "order": n, "nested": {"ok": True}})}}
    if kind == 1:
        return value("")
    if kind == 2:
        return value("x" * 20_000 + f" end {n}")
    if kind == 3:
        return value(json.dumps({"msg": "text of json", "user": {"id": n % 7}}))
    if kind == 4:
        return value(f"Zahlung für Bestellung {n} – fehlgeschlagen 🙂\nsecond line\t'quoted' \"twice\" 100% _under_ back\\slash")
    texts = (f"Order {n} was paid in {rng.randint(1, 900)} ms", f"GET /pay took {rng.randint(1, 900)} ms", "Connection refused",
             f"User {rng.randint(1, 40)} signed in", "Cache MISS for key", "timeout while calling upstream")
    return value(rng.choice(texts))


def logs(now_ms):
    """By service: the records. Every time is there only once, so that the order is certain."""
    rng, start = random.Random(20261223), base_of(now_ms) - LENGTH
    seconds = rng.sample(range(LENGTH), LOGS)
    found = {}
    for n, second in enumerate(seconds):
        # Every fourth one at a whole second.
        nanos = (start + second) * 10**9 + (0 if n % 4 == 0 else rng.randrange(1, 10**6) * 1000)
        number, text = rng.choices(LEVELS, WEIGHTS)[0]
        attributes = {"n": n, "http.route": rng.choice(ROUTES), "http.status": rng.choice((200, 200, 200, 404, 500)), "ok": n % 3 == 0,
                      "ratio": n / 8, "tenant": f"t{n % 11}"}
        if n % 5 == 0:
            attributes.update({"with space": "a b", "schlüssel": "wert ü", "it's": "it's", "list": [1, "two", False], "map": {"a": {"b": n % 3}}})
        if n % 7 == 0:
            attributes.update({"empty": "", "posthogDistinctId": f"v~user{n % 5}", "sessionId": f"v~session{n % 4}"})
        if n % 41 == 0:
            attributes["raw"] = b"\x00\x01binary"
        record = {"timeUnixNano": str(nanos), "observedTimeUnixNano": str(nanos + 5_000_000), "body": body(rng, n), "attributes": pairs(attributes)}
        if number:
            record["severityNumber"] = number
        if text:
            record["severityText"] = text
        if n % 3 == 0:
            record.update(traceId=trace_of(n % TRACES), spanId=span_of(n % TRACES, 0), flags=1)
        if n % 60 == 7:
            record["eventName"] = "checkout.done"
        found.setdefault(rng.choices(SERVICES, (5, 3, 2))[0], []).append(record)
    # Three days old, and without any time. The server sets the time of both.
    old = (start - 3 * 24 * HOUR) * 10**9 + 123_456_000
    found["v~late"] = [{"timeUnixNano": str(old + n * 10**9), "severityText": "INFO", "body": value(f"late {n}"), "attributes": pairs({"n": n})} for n in range(LATE)]
    found["v~timeless"] = [{"severityText": "WARN", "body": value(f"timeless {n}"), "attributes": pairs({"n": n})} for n in range(LATE)]
    return found


def spans(now_ms):
    rng, start = random.Random(42), base_of(now_ms) - LENGTH
    seconds = rng.sample(range(LENGTH - 60), TRACES)
    found = {}
    for n, second in enumerate(seconds):
        begin, length = (start + second) * 10**9 + n * 1000, rng.randrange(5, 4000) * 10**6
        for part in range(4):
            name = OPERATIONS[(n + part) % 4]
            own_start = begin + (part * length // 5 if part else 0)
            own_length = length // 5 + n * 1000 if part else length
            span = {"traceId": trace_of(n), "spanId": span_of(n, part), "name": name, "kind": part + 1, "startTimeUnixNano": str(own_start),
                    "endTimeUnixNano": str(own_start + own_length),
                    "attributes": pairs({"n": n * 4 + part, "db.system": "postgresql" if "SELECT" in name else "none", "http.status": 500 if n % 9 == 0 else 200})}
            if part:
                span["parentSpanId"] = span_of(n, 0 if part < 3 else 2)
            if n % 9 == 0 and part in (0, 2):
                span["status"] = {"code": 2, "message": "card refused"}
            elif n % 2:
                span["status"] = {"code": 1}
            if part == 2 and n % 9 == 0:
                span["events"] = [{"name": "exception", "timeUnixNano": str(own_start + 1000), "attributes": pairs({"exception.type": "Refused", "exception.message": "no funds"})}]
            if part == 3 and n % 25 == 1:
                span["links"] = [{"traceId": trace_of(n - 1), "spanId": span_of(n - 1, 0), "attributes": pairs({"why": "retry"})}]
            found.setdefault(SERVICES[part % 3], []).append(span)
    return found


def upload(side, path, content, zipped):
    data = json.dumps(content, ensure_ascii=False).encode()
    headers = {"Content-Type": "application/json", "Authorization": f"Bearer {side.token}"}
    if zipped:
        data, headers["Content-Encoding"] = gzip.compress(data, 1), "gzip"
    request = urllib.request.Request(side.base.rstrip("/") + path, data=data, headers=headers)
    for turn in range(5):
        try:
            with OPENER.open(request, timeout=60) as answer:
                answer.read()
                return
        except urllib.error.HTTPError as error:
            if error.code < 500 and error.code != 429 or turn == 4:
                raise RuntimeError(f"{path} answered {error.code}: {error.read()[:300]!r}") from None
        time.sleep(2 ** turn)


def send(side, now_ms):
    scope = {"name": "shop", "version": "2.0", "attributes": pairs({"library": "test"})}
    for path, found, outer, inner, records in (("/i/v1/logs", logs(now_ms), "resourceLogs", "scopeLogs", "logRecords"),
                                               ("/i/v1/traces", spans(now_ms), "resourceSpans", "scopeSpans", "spans")):
        for service, all_of_it in found.items():
            for at in range(0, len(all_of_it), 250):
                part = {"resource": resource(service), inner: [{"scope": scope, records: all_of_it[at:at + 250]}]}
                upload(side, path, {outer: [part]}, zipped=at % 500 == 0)
    make_settings(side)


GROUP = {"type": "AND", "values": [{"type": "AND", "values": [{"key": "http.status", "value": ["500"], "operator": "exact", "type": "log_attribute"}]}]}


def make_settings(side):
    for name, filters, pinned in (("v~ errors", {"severityLevels": ["error", "fatal"], "serviceNames": ["v~api"]}, True),
                                  ("v~ failed", {"serviceNames": ["v~web"], "filterGroup": GROUP}, False)):
        side.api("POST", "/logs/views/", {"name": name, "filters": filters, "pinned": pinned})
    side.api("POST", "/logs/sampling_rules/", {"name": "v~ less of it", "enabled": True, "rule_type": "severity_sampling", "scope_service": "v~nothing",
                                               "config": {"actions": {"DEBUG": {"type": "drop"}, "INFO": {"type": "sample", "rate": 0.5}}}})
    if not side.clickhouse:
        return   # our alerts on logs are alerts on an insight
    errors = {"severityLevels": ["error"], "serviceNames": ["v~api"]}
    alerts = [{"name": "v~ plain", "filters": errors, "threshold_count": 5, "threshold_operator": "above", "window_minutes": 5},
              {"name": "v~ three of five", "filters": errors, "threshold_count": 5, "window_minutes": 10, "evaluation_periods": 5, "datapoints_to_alarm": 3},
              {"name": "v~ off", "filters": errors, "threshold_count": 1, "threshold_operator": "below", "window_minutes": 60, "enabled": False},
              {"name": "v~ with a webhook", "filters": {"filterGroup": GROUP}, "threshold_count": 0, "window_minutes": 15, "cooldown_minutes": 30}]
    for alert in alerts:
        made = side.api("POST", "/logs/alerts/", {"enabled": True, **alert})
        if "webhook" in alert["name"]:
            side.api("POST", f"/logs/alerts/{made['id']}/destinations/", {"type": "webhook", "webhook_url": "https://example.com/hook"})


# Questions


def moment(text):
    """Seconds since 1970, from a time with or without zone and fraction."""
    text = text.replace(" ", "T").replace("Z", "+00:00")
    if "." in text:   # Python reads six digits at most
        whole, rest = text.split(".", 1)
        digits = rest[:len(rest) - len(rest.lstrip("0123456789"))]
        text = f"{whole}.{digits[:6].ljust(6, '0')}{rest[len(digits):]}"
    found = datetime.datetime.fromisoformat(text)
    return (found if found.tzinfo else found.replace(tzinfo=datetime.UTC)).timestamp()


def iso(seconds):
    return datetime.datetime.fromtimestamp(seconds, datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


LOG = ("body", "severity_text", "severity_number", "service_name", "trace_id", "span_id", "event_name", "instrumentation_scope", "attributes", "resource_attributes")
SPAN = ("name", "kind", "service_name", "trace_id", "span_id", "parent_span_id", "status_code", "duration_nano", "is_root_span", "attributes", "resource_attributes")


class Ask:
    def __init__(self, side, now_ms):
        self.side, self.base = side, base_of(now_ms)
        # Nothing is near the ends. Those that got their time from the server are after it.
        self.range = {"date_from": iso(self.base - LENGTH - 600), "date_to": iso(self.base + 600)}

    def post(self, path, **query):
        query = {"dateRange": self.range, "serviceNames": list(SERVICES), **query}
        return self.side.api("POST", path, {"query": query})

    def get(self, path, **query):
        query = {"dateRange": json.dumps(self.range), "serviceNames": json.dumps(SERVICES), **query}
        return self.side.api("GET", f"{path}?{urllib.parse.urlencode(query)}", None)

    def ago(self, text):
        return round(self.base - moment(text), 6)

    def rows(self, answer, fields):
        return [{"seconds_ago": self.ago(row["timestamp"]), **{name: row.get(name) for name in fields}} for row in answer["results"]]

    def logs(self, **query):
        answer = self.post("/logs/query/", **{"limit": 40, **query})
        return {"rows": self.rows(answer, LOG), "more": answer.get("hasMore")}

    def pages(self, order):
        """All errors of a service in pages, by their number."""
        seen, after = [], {}
        for _ in range(40):
            answer = self.post("/logs/query/", limit=37, orderBy=order, serviceNames=["v~web"], severityLevels=["error"], **after)
            seen += [row["attributes"].get("n") for row in answer["results"]]
            if not answer.get("hasMore"):
                return seen
            after = {"after": answer["nextCursor"]}
        raise RuntimeError("the pages do not end")

    def count(self, *filters, kind="AND", **query):
        if filters:
            query["filterGroup"] = {"type": "AND", "values": [{"type": kind, "values": list(filters)}]}
        return self.post("/logs/count/", **query)["count"]

    def facet(self, **query):
        return sorted(([row["value"], row["count"]] for row in self.post("/logs/facet_values/", **query)["results"]), key=json.dumps)

    def bars(self, answer, by):
        rows = answer["results"] if isinstance(answer, dict) else answer
        return sorted(([self.ago(row["time"]), row.get(by), row["count"]] for row in rows if row["count"]), key=json.dumps)

    def named(self, answer):
        return sorted(row["name"] for row in answer["results"])

    def values(self, answer):
        rows = answer["results"] if isinstance(answer, dict) else answer
        return sorted(str(row.get("name", row.get("id"))) for row in rows)

    def spans(self, **query):
        answer = self.post("/tracing/spans/query/", **{"limit": 30, "prefetchSpans": 0, **query})
        return {"rows": self.rows(answer, SPAN), "more": answer.get("hasMore")}

    def span_count(self, *filters, **query):
        found = self.post("/tracing/spans/count/", rootSpans=False, filterGroup=list(filters), **query)
        return found["count"]

    def trace(self, number):
        found = self.side.api("POST", f"/tracing/spans/trace/{trace_of(number)}/", {"dateRange": self.range})

        def inner(span, name):
            items = [json.loads(one) if isinstance(one, str) else one for one in span.get(name) or []]
            return [{key: one for key, one in item.items() if "time" not in key.lower()} for item in items]

        return [{**row, "events": inner(span, "events"), "links": inner(span, "links")}
                for row, span in zip(self.rows(found, SPAN), found["results"], strict=True)]

    def sql(self, text):
        where = f"timestamp >= toDateTime('{self.range['date_from'][:19].replace('T', ' ')}', 'UTC') AND timestamp < toDateTime('{self.range['date_to'][:19].replace('T', ' ')}', 'UTC') AND service_name IN {SERVICES}"
        answer = self.side.api("POST", "/query/", {"query": {"kind": "HogQLQuery", "query": text.replace("WHERE ours", f"WHERE {where}")}, "refresh": "force_blocking"})
        if answer.get("error"):
            raise RuntimeError(answer["error"])
        return [[self.ago(one) if isinstance(one, str) and re.match(r"\d{4}-\d\d-\d\d[T ]", one) else one for one in row] for row in answer["results"]]

    def received(self, service):
        """The time comes from the server, so only whether it is that of the arrival counts."""
        wide = {"date_from": iso(self.base - 10 * 24 * HOUR), "date_to": iso(self.base + 30 * HOUR)}
        rows = self.post("/logs/query/", limit=100, serviceNames=[service], dateRange=wide)["results"]

        def one(row):
            attributes = dict(row["attributes"])
            first = attributes.pop("posthog.original_timestamp", None)
            return {"body": row["body"], "attributes": attributes, "is_new": moment(row["timestamp"]) > self.base - LENGTH,
                    "first": first and self.ago(first)}

        return sorted(map(one, rows), key=lambda row: int(row["attributes"]["n"]))

    def kept(self, path, fields):
        rows = self.side.api("GET", path, None)
        rows = rows["results"] if isinstance(rows, dict) else rows
        return sorted(({name: row.get(name) for name in fields} for row in rows if row["name"].startswith("v~")), key=json.dumps)


def leaf(key, value, operator="exact", kind="log_attribute"):
    return {"key": key, "value": value, "operator": operator, "type": kind}


FILTERS = {
    "exact": [leaf("http.status", ["500"])],
    "exact of several": [leaf("tenant", ["t1", "t2"])],
    "is not": [leaf("http.status", ["200"], "is_not")],
    "contains": [leaf("http.route", "PAY", "icontains")],
    "does not contain": [leaf("http.route", "pay", "not_icontains")],
    "regex": [leaf("tenant", "^t1", "regex")],
    "not regex": [leaf("tenant", "^t1", "not_regex")],
    "above": [leaf("http.status", "404", "gt")],
    "below": [leaf("ratio", "10.5", "lt")],
    "set": [leaf("with space", None, "is_set")],
    "not set": [leaf("with space", None, "is_not_set")],
    "set but empty": [leaf("empty", None, "is_set")],
    "unknown attribute": [leaf("nobody has it", ["1"])],
    "unknown attribute is not": [leaf("nobody has it", ["1"], "is_not")],
    "quote in the name": [leaf("it's", ["it's"])],
    "umlaut": [leaf("schlüssel", ["wert ü"])],
    "resource": [leaf("host.name", ["host-5"], kind="log_resource_attribute")],
    "text": [leaf("message", "refused", "icontains", "log")],
    "two": [leaf("http.status", ["500"]), leaf("ok", ["true"])],
}
SEARCHES = ("refused", "TOOK", "100%", "_under_", "back\\slash", "'quoted'", "für", "🙂", "order 1", "nothing has this")
SQL = {
    "by service and level": "SELECT service_name, severity_text, count() FROM logs WHERE ours GROUP BY 1, 2 ORDER BY 1, 2",
    "by hour": "SELECT toStartOfHour(timestamp) AS hour, count() FROM logs WHERE ours GROUP BY hour ORDER BY hour",
    "attributes": "SELECT attributes['http.route'] AS route, count(), avg(toFloat(attributes['ratio'])) FROM logs WHERE ours AND attributes['http.status'] = '500' GROUP BY route ORDER BY route",
    "resource": "SELECT resource_attributes['host.name'] AS host, uniq(attributes['tenant']) FROM logs WHERE ours GROUP BY host ORDER BY host",
    "text": "SELECT count(), max(length(body)) FROM logs WHERE ours AND body ILIKE '%refused%'",
    "missing attribute": "SELECT count() FROM logs WHERE ours AND attributes['nobody has it'] = ''",
    "spans": "SELECT name, count(), min(duration_nano), max(duration_nano) FROM trace_spans WHERE ours GROUP BY name ORDER BY name",
    "failed spans": "SELECT service_name, countIf(status_code = 2), countIf(is_root_span) FROM trace_spans WHERE ours GROUP BY 1 ORDER BY 1",
}


def questions():
    """Name: what to ask."""
    made = {
        "logs/newest": lambda ask: ask.logs(),
        "logs/earliest": lambda ask: ask.logs(orderBy="earliest"),
        "logs/without attributes": lambda ask: [row["body"] for row in ask.logs(excludeAttributes=True, limit=10)["rows"]],
        "logs/pages": lambda ask: ask.pages("latest"),
        "logs/pages from the start": lambda ask: ask.pages("earliest"),
        "logs/events": lambda ask: ask.logs(filterGroup={"type": "AND", "values": [{"type": "AND", "values": [leaf("event_name", ["checkout.done"], kind="log")]}]}),
        "logs/older than a day": lambda ask: ask.received("v~late"),
        "logs/without a time": lambda ask: ask.received("v~timeless"),
        "logs/count": lambda ask: ask.count(),
        "logs/chart by level": lambda ask: ask.bars(ask.post("/logs/sparkline/"), "severity"),
        "logs/chart by service": lambda ask: ask.bars(ask.post("/logs/sparkline/", sparklineBreakdownBy="service"), "service"),
        "logs/levels": lambda ask: ask.facet(facetField="severity_text"),
        "logs/services": lambda ask: ask.facet(facetField="service_name", serviceNames=[], searchTerm="refused"),
        "logs/facet of an attribute": lambda ask: ask.facet(facetAttribute="http.route"),
        "logs/facet of a resource": lambda ask: ask.facet(facetResourceAttribute="host.name"),
        "logs/names of attributes": lambda ask: ask.named(ask.get("/logs/attributes/", attribute_type="log")),
        "logs/names of attributes of resources": lambda ask: ask.named(ask.get("/logs/attributes/", attribute_type="resource")),
        "logs/names with a word": lambda ask: ask.named(ask.get("/logs/attributes/", attribute_type="log", search="http")),
        "logs/values": lambda ask: ask.values(ask.get("/logs/values/", attribute_type="log", key="tenant")),
        "logs/one of two": lambda ask: ask.count(leaf("http.status", ["500"]), leaf("tenant", ["t3"]), kind="OR"),
        "logs/patterns": lambda ask: ask.post("/logs/patterns/", severityLevels=["error"])["total_count"],
        "logs/views": lambda ask: ask.kept("/logs/views/", ("name", "filters", "pinned")),
        "logs/rules": lambda ask: ask.kept("/logs/sampling_rules/", ("name", "enabled", "rule_type", "scope_service", "config")),
        "traces/newest": lambda ask: ask.spans(),
        "traces/longest": lambda ask: ask.spans(orderBy="duration", orderDirection="DESC"),
        "traces/single spans": lambda ask: ask.spans(flatSpans=True, rootSpans=False),
        "traces/failed": lambda ask: ask.spans(statusCodes=[2]),
        "traces/count": lambda ask: ask.span_count(),
        "traces/count of a service": lambda ask: ask.span_count(serviceNames=["v~web"]),
        "traces/count by name": lambda ask: ask.span_count(leaf("name", ["render"], kind="span")),
        "traces/count by attribute": lambda ask: ask.span_count(leaf("db.system", ["postgresql"], kind="span_attribute")),
        "traces/chart": lambda ask: ask.bars(ask.post("/tracing/spans/sparkline/", rootSpans=False), "service"),
        "traces/durations": lambda ask: sorted(([row["bucket_ns"], row["service"], row["count"]] for row in ask.post("/tracing/spans/duration-histogram/")["results"]), key=json.dumps),
        "traces/services": lambda ask: [name for name in ask.named(ask.get("/tracing/spans/service-names/")) if name in SERVICES],
        "traces/names of attributes": lambda ask: ask.named(ask.get("/tracing/spans/attributes/", attribute_type="span_attribute")),
        "traces/values": lambda ask: ask.values(ask.get("/tracing/spans/values/", attribute_type="span_attribute", key="db.system")),
        "traces/one that failed": lambda ask: ask.trace(9),
        "traces/one with a link": lambda ask: ask.trace(26),
    }
    for level in ("trace", "debug", "info", "warn", "error", "fatal"):
        made[f"logs/count of {level}"] = functools.partial(lambda level, ask: ask.count(severityLevels=[level]), level)
    for text in SEARCHES:
        made[f"logs/search {text}"] = functools.partial(lambda text, ask: ask.count(searchTerm=text), text)
    for name, filters in FILTERS.items():
        made[f"logs/filter {name}"] = functools.partial(lambda filters, ask: ask.count(*filters), filters)
    for name, text in SQL.items():
        made[f"sql/{name}"] = functools.partial(lambda text, ask: ask.sql(text), text)
    return made


def names():
    return set(questions())


def settled(side):
    """Asks for the last two days, and does not know the time of sending."""
    now = int(time.time())
    wide = {"date_from": iso(now - 48 * HOUR), "date_to": iso(now + HOUR)}
    services = [*SERVICES, "v~late", "v~timeless"]
    found = side.api("POST", "/logs/count/", {"query": {"dateRange": wide, "serviceNames": services}})["count"]
    if found < LOGS + 2 * LATE:
        return False
    query = {"dateRange": wide, "serviceNames": list(SERVICES), "rootSpans": False}
    return side.api("POST", "/tracing/spans/count/", {"query": query})["count"] >= 4 * TRACES


def answers(side, now_ms):
    ask, found = Ask(side, now_ms), {}
    for name, question in questions().items():
        try:
            found[name] = question(ask)
        except Exception as error:   # whatever one side cannot do
            found[name] = {"refused": f"{type(error).__name__}: {error}"[:500]}
    return found
