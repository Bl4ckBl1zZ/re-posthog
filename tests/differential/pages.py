"""Questions behind single pages, for the traffic of full.py: AI, errors, bots and recordings.
PostHog's pages ask with queries of their own kinds. Where our app has another address for
the same page, both answers are brought into one form here.

`asked` has questions of others, from g2_questions.json and sql_questions_next.json. They are
for the traffic of mixed.py.
"""

import collections
import concurrent.futures
import functools
import json
import pathlib
import re
import urllib.parse

from full import Full
from wide import TEAM, event, node, person

HERE = pathlib.Path(__file__).resolve().parent
PAGES = ("ai", "errors", "bots", "replays")
SECTIONS = (*PAGES, "asked")
START, END = Full.window
AT_ONCE = 4
BLOCK = 25   # questions that a stop can cost
LAST_WEEK = {"date_from": "2026-12-14", "date_to": "2026-12-20"}
# Addresses and texts of queries, and what says how long it took.
NOISE = {"hogql", "timings", "modifiers", "clickhouse", "query_status", "person", "action", "filter", "persons_urls", "link"}


# The questions

def only(ns):
    return event("run", [ns])


def trends(ns, *series, properties=(), start=START, end=END, **fields):
    return {"kind": "TrendsQuery", "series": list(series), "dateRange": {"date_from": start, "date_to": end}, "interval": "day",
            "properties": [only(ns), *properties], **fields}


def ai_queries(ns):
    call = functools.partial(node, "$ai_generation")
    cost = {"math": "sum", "math_property": "$ai_total_cost_usd"}
    users = [{"type": "hogql", "key": "distinct_id != properties.$ai_trace_id"}]

    def by(name, **fields):
        return {"breakdownFilter": {"breakdown_type": "event", "breakdown": name}, **fields}

    def traces(*properties, start=START, end=END, **fields):
        return {"kind": "TracesQuery", "dateRange": {"date_from": start, "date_to": end}, "limit": 100, "properties": [only(ns), *properties], **fields}

    bar = {"trendsFilter": {"display": "ActionsBarValue"}}
    found = {
        # The dashboard that PostHog makes for each project, products/ai_observability/backend/dashboard_templates.py.
        "traces": trends(ns, call(math="hogql", math_hogql="COUNT(DISTINCT properties.$ai_trace_id)")),
        "users": trends(ns, call(math="dau"), properties=users),
        "cost": trends(ns, call(**cost), trendsFilter={"display": "BoldNumber"}),
        "cost per user": trends(ns, call(**cost), call(math="dau"), properties=users, trendsFilter={"formula": "A / B"}),
        "cost by model": trends(ns, call(**cost), **by("$ai_model", **bar)),
        "calls": trends(ns, call()),
        "failed calls": trends(ns, call(), properties=[event("$ai_is_error", "true")]),
        "latency by model": trends(ns, call(math="median", math_property="$ai_latency"), **by("$ai_model")),
        "calls by status": trends(ns, call(), **by("$ai_http_status", **bar)),
        "tokens by provider": trends(ns, call(math="sum", math_property="$ai_input_tokens"), call(math="sum", math_property="$ai_output_tokens"), **by("$ai_provider")),
        "cost of embeddings": trends(ns, node("$ai_embedding", **cost)),
        "slow calls": trends(ns, call(math="p95", math_property="$ai_latency"), interval="week"),
        # The list of traces.
        "list": traces(),
        "list of a week": traces(start=LAST_WEEK["date_from"], end=LAST_WEEK["date_to"]),
        "list with errors": traces(event("$ai_is_error", "true")),
        "list of a model": traces(event("$ai_model", ["gpt-4o-mini"])),
        "list of a plan": traces(person("plan", ["pro"])),
        "list searched": traces(searchTerm="order"),
        "first page": traces(limit=5),
        "second page": traces(limit=5, offset=5),
    }
    return found


def ai_sql(ns):
    where = f"properties.run = '{ns}'"
    numbers = "count(), countIf(properties.$ai_is_error = 'true'), countDistinctIf(properties.$ai_trace_id, properties.$ai_trace_id != '')"
    queries = {name: (HERE / "ai_queries" / f"{name}.sql").read_text(encoding="utf-8") for name in ("errors", "sessions", "tools")}
    order = {"errors": "traces DESC, error", "sessions": "session_id", "tools": "total_calls DESC, tool"}
    made = {f"page {name}": re.sub(r"ORDER BY __ORDER_BY__ __ORDER_DIRECTION__", f"ORDER BY {order[name]}", text)
            .replace("LIMIT __LIMIT__\nOFFSET __OFFSET__", "LIMIT 500").replace("{filters}", where) for name, text in queries.items()}
    return {
        **made,
        "events": f"SELECT event, {numbers}, uniq(distinct_id) FROM events WHERE {where} AND startsWith(event, '$ai_') GROUP BY event ORDER BY event",
        "by model": f"SELECT properties.$ai_model AS model, properties.$ai_provider AS provider, {numbers}, sum(toFloat(properties.$ai_input_tokens)),"
                    f" sum(toFloat(properties.$ai_output_tokens)), round(sum(toFloat(properties.$ai_total_cost_usd)), 8), round(sum(toFloat(properties.$ai_input_cost_usd)), 8),"
                    f" round(sum(toFloat(properties.$ai_output_cost_usd)), 8) FROM events WHERE {where} AND event = '$ai_generation' GROUP BY model, provider ORDER BY model, provider",
        "without a price": f"SELECT properties.$ai_model AS model, count() FROM events WHERE {where} AND event IN ('$ai_generation', '$ai_embedding')"
                           " AND properties.$ai_total_cost_usd IS NULL GROUP BY model ORDER BY model",
        "latency": f"SELECT toStartOfWeek(timestamp) AS week, round(quantile(0.5)(toFloat(properties.$ai_latency)), 6), round(max(toFloat(properties.$ai_latency)), 6)"
                   f" FROM events WHERE {where} AND event = '$ai_generation' GROUP BY week ORDER BY week",
        "each call": f"SELECT properties.$ai_span_id AS id, properties.$ai_parent_id, properties.$ai_model, toFloat(properties.$ai_total_cost_usd), properties.$ai_http_status,"
                     f" properties.$ai_error_normalized, properties.$ai_tools_called, properties.$ai_model_cost_used, properties.$ai_total_tokens"
                     f" FROM events WHERE {where} AND event IN ('$ai_generation', '$ai_embedding') ORDER BY id LIMIT 1000",
        "texts": f"SELECT properties.$ai_span_id AS id, properties.$ai_input, properties.$ai_output_choices FROM events"
                 f" WHERE {where} AND event = '$ai_generation' ORDER BY id LIMIT 1000",
        "feedback": f"SELECT properties.$ai_feedback_text AS text, count(), uniq(properties.$ai_trace_id) FROM events WHERE {where} AND event = '$ai_feedback' GROUP BY text ORDER BY text",
        "metrics": f"SELECT properties.$ai_metric_name AS name, count(), round(avg(toFloat(properties.$ai_metric_value)), 6) FROM events"
                   f" WHERE {where} AND event = '$ai_metric' GROUP BY name ORDER BY name",
        "cost by plan": f"SELECT person.properties.plan AS plan, round(sum(toFloat(properties.$ai_total_cost_usd)), 8) FROM events WHERE {where} GROUP BY plan ORDER BY plan",
    }


def issue_lists(ns):
    """Filters of the page of all issues, in words that both sides are asked in."""
    base = {"filters": [only(ns)], "from": START, "to": END, "order": "occurrences"}
    return {name: {**base, **own} for name, own in {
        "all": {},
        "by users": {"order": "users"},
        "by sessions": {"order": "sessions"},
        "newest": {"order": "last_seen"},
        "a week": {"from": LAST_WEEK["date_from"], "to": LAST_WEEK["date_to"]},
        "in the browser": {"filters": [only(ns), event("$lib", ["web"])]},
        "of a plan": {"filters": [only(ns), person("plan", ["pro"])]},
        "warnings": {"filters": [only(ns), event("$exception_level", ["warning"])]},
        "without tests": {"tests": False},
        "active": {"status": "active"},
        "resolved": {"status": "resolved"},
    }.items()}


BREAKDOWNS = ["$browser", "$os", "$device_type", "$pathname", "$lib"]


def error_sql(ns):
    where = f"properties.run = '{ns}' AND event = '$exception'"
    return {
        "kinds": f"SELECT properties.`kind of error` AS kind, count(), uniq(person_id), count(DISTINCT properties.$exception_issue_id), count(DISTINCT properties.$exception_fingerprint)"
                 f" FROM events WHERE {where} GROUP BY kind ORDER BY kind",
        "issues": f"SELECT issue_id IS NOT NULL AS has_issue, count(), count(DISTINCT issue_id) FROM events WHERE {where} GROUP BY has_issue ORDER BY has_issue",
        "fingerprints": f"SELECT properties.$exception_fingerprint AS fingerprint, count() AS found FROM events WHERE {where} GROUP BY fingerprint ORDER BY found DESC, fingerprint",
        "types": f"SELECT arrayJoin(JSONExtract(ifNull(properties.$exception_types, '[]'), 'Array(String)')) AS kind, count() FROM events WHERE {where} GROUP BY kind ORDER BY kind",
        "sources": f"SELECT properties.$exception_sources AS source, properties.$exception_functions AS function, count() FROM events WHERE {where}"
                   " GROUP BY source, function ORDER BY source, function",
        "handled": f"SELECT properties.$exception_handled AS handled, count() FROM events WHERE {where} GROUP BY handled ORDER BY handled",
        "by day": f"SELECT toStartOfDay(timestamp) AS day, count(), uniq($session_id) FROM events WHERE {where} GROUP BY day ORDER BY day",
        "sessions": "SELECT count(DISTINCT $session_id), countIf(event = '$pageview') FROM events"
                    f" WHERE properties.run = '{ns}' AND $session_id IN (SELECT $session_id FROM events WHERE {where} AND $session_id != '')",
    }


def error_queries(ns):
    return {
        "trend": trends(ns, node("$exception")),
        "users": trends(ns, node("$exception", math="dau"), interval="week"),
        "by kind": trends(ns, node("$exception"), breakdownFilter={"breakdown_type": "event", "breakdown": "kind of error"}),
        "by type": trends(ns, node("$exception"), breakdownFilter={"breakdown_type": "event", "breakdown": "$exception_types"}),
        "from page to error": {"kind": "FunnelsQuery", "series": [node("$pageview"), node("$exception")], "dateRange": {"date_from": START, "date_to": END},
                               "properties": [only(ns)], "funnelsFilter": {"funnelVizType": "steps", "funnelWindowInterval": 14, "funnelWindowIntervalUnit": "day"}},
    }


BOT = event("$virt_is_bot", ["true"])
NAMED_BOT = [BOT, event("$virt_bot_name", [""], "is_not")]


def bot_queries(ns):
    requests = [node(name, math="total") for name in ("$pageview", "$screen", "$http_log")]

    def ask(kind, *properties, **fields):
        return {"kind": kind, "dateRange": {"date_from": START, "date_to": END}, "properties": [only(ns), *properties], **fields}

    def by(name):
        return trends(ns, *requests, properties=NAMED_BOT, breakdownFilter={"breakdown_type": "event", "breakdown": name})

    without = {"all": [], "without bots": [event("$virt_is_bot", ["false"])], "not bots": [event("$virt_is_bot", ["true"], "is_not")],
               "only bots": [BOT], "only crawlers": [event("$virt_traffic_type", ["AI Agent", "Bot"])], "googlebot": [event("$virt_bot_name", ["Googlebot"])]}
    found = {}
    for name, properties in without.items():
        found[f"overview {name}"] = ask("WebOverviewQuery", *properties)
        for column in ("Page", "InitialChannelType", "Browser", "DeviceType", "InitialReferringDomain"):
            found[f"{column} {name}"] = ask("WebStatsTableQuery", *properties, breakdownBy=column, limit=500)
        found[f"trend {name}"] = trends(ns, node("$pageview", math="dau"), properties=properties)
    return {
        **found,
        "bounce without bots": ask("WebStatsTableQuery", *without["without bots"], breakdownBy="Page", limit=500, includeBounceRate=True),
        "crawlers": by("$virt_bot_name"), "categories": by("$virt_traffic_category"), "hosts": by("$host"), "paths": by("$pathname"),
        "types": trends(ns, *requests, breakdownFilter={"breakdown_type": "event", "breakdown": "$virt_traffic_type"}),
        "operators": trends(ns, *requests, breakdownFilter={"breakdown_type": "event", "breakdown": "$virt_bot_operator"}),
    }


def bot_sql(ns):
    where = f"properties.run = '{ns}'"
    bots = f"`$virt_is_bot` = true AND `$virt_bot_name` != '' AND event IN ('$pageview', '$screen', '$http_log') AND {where}"
    return {
        "table of crawlers": f"SELECT `$virt_bot_name` AS crawler, `$virt_traffic_category` AS category, count() AS requests, max(timestamp) FROM events WHERE {bots}"
                             " GROUP BY crawler, category ORDER BY requests DESC, crawler",
        "table of paths": f"SELECT properties.$pathname AS path, count(DISTINCT `$virt_bot_name`), count() AS requests, max(timestamp) FROM events"
                          f" WHERE {bots} AND path IS NOT NULL GROUP BY path ORDER BY requests DESC, path",
        "agents": f"SELECT properties.$raw_user_agent AS agent, properties.$lib AS lib, `$virt_is_bot`, `$virt_bot_name`, `$virt_bot_operator`, `$virt_traffic_type`,"
                  f" `$virt_traffic_category`, count() FROM events WHERE {where} GROUP BY 1, 2, 3, 4, 5, 6, 7 ORDER BY agent, lib LIMIT 1000",
        "functions": "SELECT properties.$raw_user_agent AS agent, isLikelyBot(agent), getBotName(agent), getBotOperator(agent), getBotType(agent), getTrafficType(agent),"
                     f" getTrafficCategory(agent), count() FROM events WHERE {where} GROUP BY 1, 2, 3, 4, 5, 6, 7 ORDER BY agent LIMIT 1000",
        "sessions of bots": f"SELECT `$virt_is_bot` AS bot, count(DISTINCT $session_id), uniq(person_id) FROM events WHERE {where} GROUP BY bot ORDER BY bot",
        "people without bots": f"SELECT count(DISTINCT person_id) FROM events WHERE {where} AND NOT `$virt_is_bot`",
    }


def replay_sql(ns):
    # PostHog has one row for each recording only if a query names `session_id`: it groups by the
    # columns that are asked for. Without it all recordings are one. It refuses `snapshot_source`,
    # which the list below has.
    columns = ("session_id, distinct_id, start_time, end_time, click_count, keypress_count, mouse_activity_count, active_milliseconds, console_log_count,"
               " console_warn_count, console_error_count, event_count, message_count, first_url")
    table = f"(SELECT {columns} FROM session_replay_events WHERE startsWith(distinct_id, '{ns}'))"
    seconds = "dateDiff('second', start_time, end_time)"
    return {
        "each": f"SELECT distinct_id, {seconds}, click_count, keypress_count, mouse_activity_count, active_milliseconds, console_log_count, console_warn_count,"
                f" console_error_count, event_count, message_count, first_url FROM {table} ORDER BY distinct_id",
        "all": f"SELECT count(), count(DISTINCT session_id), sum(click_count), sum(keypress_count), sum(mouse_activity_count), round(sum(active_milliseconds) / 1000, 3),"
               f" max({seconds}) FROM {table}",
        "active share": f"SELECT distinct_id, round(active_milliseconds / dateDiff('millisecond', start_time, end_time), 6) FROM {table} ORDER BY distinct_id",
        "with errors": f"SELECT count(), avg(console_error_count) FROM {table} WHERE console_error_count > 2",
        "long ones": f"SELECT distinct_id FROM {table} WHERE {seconds} > 200 ORDER BY {seconds} DESC, distinct_id LIMIT 10",
        "by page": f"SELECT cutQueryString(first_url) AS page, count(), sum(click_count) FROM {table} GROUP BY page ORDER BY page",
        "of a plan": "SELECT p.properties.plan AS plan, count(DISTINCT r.session_id) FROM session_replay_events AS r JOIN persons AS p ON r.person_id = p.id"
                     f" WHERE startsWith(r.distinct_id, '{ns}') GROUP BY plan ORDER BY plan",
        "raw": f"SELECT distinct_id, count(DISTINCT session_id), sum(click_count), sum(keypress_count), sum(event_count) FROM raw_session_replay_events"
               f" WHERE startsWith(distinct_id, '{ns}') GROUP BY distinct_id ORDER BY distinct_id",
    }


ORDERS = ("start_time", "active_seconds", "click_count", "console_error_count")


@functools.cache
def asked():
    g2 = json.loads((HERE / "g2_questions.json").read_text(encoding="utf-8"))
    sql = json.loads((HERE / "sql_questions_next.json").read_text(encoding="utf-8"))
    return {**{one["name"]: one["query"] for one in g2}, **{name: {"kind": "HogQLQuery", "query": one["sql"]} for name, one in sql.items()}}


def names(section):
    """What an answer must have. The traces and the issues of their own pages depend on the lists."""
    ns = "x~"
    return set({
        "ai": lambda: [*ai_queries(ns), *(f"sql {name}" for name in ai_sql(ns)), "one trace", "one session", "events"],
        "errors": lambda: [*(f"list {name}" for name in issue_lists(ns)), *(f"sql {name}" for name in error_sql(ns)), *error_queries(ns), "each issue"],
        "bots": lambda: [*bot_queries(ns), *(f"sql {name}" for name in bot_sql(ns))],
        "replays": lambda: [*(f"sql {name}" for name in replay_sql(ns)), *(f"list by {name}" for name in ORDERS)],
        "asked": lambda: asked(),
    }[section]())


# The answers

class Pages:
    def __init__(self, run, broad):
        self.run, self.broad, self.side, self.ns = run, broad, run.side, run.ns

    def refusing(self, ask):
        """Its answer, or that there is none, as Broad.ask."""
        try:
            return ask()
        except RuntimeError as error:
            self.side.check()
            return {"refused": re.sub(r"^\w+ \S+ ", "", str(error))[:300]}

    def clean(self, value):
        """Persons by name, since their ids differ."""
        if isinstance(value, dict):
            return {key: self.clean(one) for key, one in value.items() if key not in NOISE}
        if isinstance(value, list):
            return [self.clean(one) for one in value]
        if isinstance(value, str) and value in self.broad.names:
            return min(self.broad.names[value])
        return value

    def ask(self, query):
        kind = query["kind"]
        if kind == "HogQLQuery":
            return self.sql(query["query"])
        if kind in ("TracesQuery", "TraceQuery", "SessionQuery"):
            return self.traces(query)
        return self.broad.answer(query, False)[0]

    def sql(self, text):
        text = text.replace("{payers}", str(self.run.cohort_ids["payers"])) if "{payers}" in text else text
        found = self.broad.ask({"kind": "HogQLQuery", "query": text})
        if "refused" in found:
            return found
        return {"columns": found["columns"], "types": [kind for _, kind in found["types"]], "rows": self.clean(found["results"]), "has_more": bool(found.get("hasMore"))}

    def traces(self, query):
        found = self.broad.ask(query)
        if "refused" in found:
            return found
        rows = [{**self.clean(row), "who": self.clean((row.get("person") or {}).get("uuid"))} for row in found["results"]]
        return {"rows": rows, "has_more": bool(found.get("hasMore"))}

    def all(self, section, questions):
        """In blocks, so that a stop costs little."""
        # Only if it is needed: after a move the settings are there, and nothing may change.
        address = self.side.project if self.side.clickhouse else self.side.project.replace("/projects/", "/environments/")
        there = self.side.call("GET", f"{address}/", None, {"Authorization": f"Bearer {self.side.key}"}) or {}
        if any(there.get(name) != value for name, value in TEAM.items()):
            self.side.set_team(**TEAM)
        found, wanted = {}, list(questions)
        with concurrent.futures.ThreadPoolExecutor(AT_ONCE) as pool:
            for start in range(0, len(wanted), BLOCK):
                block = wanted[start:start + BLOCK]
                found.update(self.run.parts.get(f"{section} {start // BLOCK:02}", lambda block=block: dict(zip(block, pool.map(lambda name: self.ask(questions[name]), block)))))
        refused = collections.Counter(answer["refused"][:200] for answer in found.values() if "refused" in answer)
        self.run.log(f"  {section}: {len(found)}, {refused.total()} refused, {sum(answer.get('rows') == [] for answer in found.values())} without rows")
        for text, count in refused.most_common(20):
            self.run.log(f"    {count} times: {text}")
        return found

    @staticmethod
    def of_sql(queries):
        return {f"sql {name}": {"kind": "HogQLQuery", "query": sql} for name, sql in queries.items()}

    def ai(self):
        found = self.all("ai", {**ai_queries(self.ns), **self.of_sql(ai_sql(self.ns))})
        days, sessions, trace = {"date_from": START, "date_to": END}, [], []
        rows = found["list"].get("rows", [])
        for row in sorted(rows, key=lambda row: (-len(row.get("events") or []), row["id"]))[:12]:
            trace.append(self.traces({"kind": "TraceQuery", "traceId": row["id"], "dateRange": days}))
        for session in sorted({row["aiSessionId"] for row in rows if row.get("aiSessionId")})[:12]:
            sessions.append(self.traces({"kind": "SessionQuery", "sessionId": session, "dateRange": days}))
        listed = self.broad.ask({"kind": "EventsQuery", "select": ["uuid", "properties.$ai_model", "properties.$ai_latency", "properties.$ai_total_cost_usd", "distinct_id"],
                                 "event": "$ai_generation", "after": START, "before": END, "properties": [only(self.ns)], "orderBy": ["timestamp DESC", "uuid"], "limit": 200})
        return {**found, "one trace": {"rows": trace}, "one session": {"rows": sessions}, "events": {key: listed[key] for key in ("columns", "results", "refused") if key in listed}}

    def errors(self):
        found = self.all("errors", {**self.of_sql(error_sql(self.ns)), **error_queries(self.ns)})
        lists, ids = {}, {}
        for name, wanted in issue_lists(self.ns).items():
            answer = self.refusing(functools.partial(self.issues, wanted))
            if "refused" not in answer:
                answer, seen = answer
                ids = ids or seen
            lists[f"list {name}"] = answer
        each = self.refusing(lambda: {"rows": [{"issue": name, **self.issue(number)} for name, number in sorted(ids.items())]})
        return {**found, **lists, "each issue": each}

    def issues(self, wanted):
        """A page of issues in one form, and their ids by name."""
        tests = wanted.get("tests") is False
        if self.side.clickhouse:
            query = {"kind": "ErrorTrackingQuery", "dateRange": {"date_from": wanted["from"], "date_to": wanted["to"]}, "orderBy": wanted["order"], "orderDirection": "DESC",
                     "filterGroup": {"type": "AND", "values": [{"type": "AND", "values": wanted["filters"]}]}, "filterTestAccounts": tests, "volumeResolution": 30,
                     "withAggregations": True, "limit": 100, **({"status": wanted["status"]} if "status" in wanted else {})}
            results = self.side.query(query, tries=2)["results"]
        else:
            # PostHog's page ends as the last day begins, which moves all the bars. Ours has the last day too.
            results = self.side.api("POST", "/error_tracking/issues/query", {
                "date_range": {"date_from": wanted["from"], "date_to": wanted["to"] + "T00:00:00Z"}, "order_by": wanted["order"], "filters": wanted["filters"],
                "filter_test_accounts": tests, "limit": 100, **({"status": wanted["status"]} if "status" in wanted else {})}, tries=2)["results"]
        rows, ids = [], {}
        for one in results:
            counted = one["aggregations"]
            name = f"{one['name']}: {one['description']}"
            while name in ids:
                name += " again"
            ids[name] = one["id"]
            rows.append({"issue": name, "status": one["status"], "first_seen": self.run.moment(one["first_seen"]), "last_seen": self.run.moment(one["last_seen"]),
                         "library": one.get("library"), "source": one.get("source"), "volume": [bucket["value"] for bucket in counted["volume_buckets"]],
                         **{key: counted[key] for key in ("occurrences", "users", "sessions")}})
        # Of equal ones any may be first.
        rows.sort(key=lambda row: (row["last_seen"] if wanted["order"] == "last_seen" else row[wanted["order"]], row["issue"]), reverse=True)
        return {"rows": rows, "has_more": False}, ids

    def issue(self, number):
        """What the page of one issue shows of its events."""
        days = {"date_from": START, "date_to": END}
        if self.side.clickhouse:
            answer = self.side.query({"kind": "ErrorTrackingBreakdownsQuery", "issueId": number, "breakdownProperties": BREAKDOWNS, "maxValuesPerProperty": 10, "dateRange": days}, tries=2)
            shares = {name: one["values"] for name, one in answer["results"].items()}
        else:
            shares = self.side.api("POST", f"/error_tracking/issues/{number}/numbers", {"date_range": days}, tries=2)["breakdowns"]
        return {name: sorted([[one["value"], one["count"]] for one in shares.get(name, [])], key=lambda pair: (-pair[1], str(pair[0]))) for name in BREAKDOWNS}

    def bots(self):
        return self.all("bots", {**bot_queries(self.ns), **self.of_sql(bot_sql(self.ns))})

    def replays(self):
        found = self.all("replays", self.of_sql(replay_sql(self.ns)))
        return {**found, **{f"list by {order}": self.refusing(functools.partial(self.recordings, order)) for order in ORDERS}}

    def recordings(self, order):
        fields = ("distinct_id", "recording_duration", "active_seconds", "inactive_seconds", "click_count", "keypress_count", "mouse_activity_count",
                  "console_log_count", "console_warn_count", "console_error_count", "start_url", "snapshot_source")
        more = {} if self.side.clickhouse else {"direction": "desc"}
        results = self.side.api("GET", "/session_recordings?" + urllib.parse.urlencode({"date_from": "-30d", "limit": 100, "order": order, **more}), tries=2)["results"]
        return {"rows": [{key: one.get(key) for key in fields} for one in results if one["distinct_id"].startswith(self.ns)]}

    def asked(self):
        return self.all("asked", asked())
