"""Cohorts, flags, insights, dashboards and HogQL that both sides must answer the
same. Everything is limited to one namespace, so several runs fit in one project.
"""

import hashlib
import json

import sql_questions
import wide
from traffic import WINDOW

MAY_BE_EMPTY = set()   # names of queries and insights whose right answer is empty


def person(key, value=None, operator="exact"):
    filter = {"key": key, "type": "person", "operator": operator}
    return filter if value is None else {**filter, "value": value}


def cohorts(ns):
    def cohort(*groups):
        return {"properties": {"type": "OR", "values": [
            {"type": "AND", "values": [person("run", [ns]), *group]} for group in groups]}}

    return {
        "payers": cohort([person("plan", ["pro", "enterprise"])]),
        "beta or large": cohort([person("beta", ["true"])], [person("seats", 150, "gt")]),
        "ünïcode": cohort([person("bio", "ü", "icontains")]),
        "no ratio": cohort([person("ratio", "is_not_set", "is_not_set")]),
        "nobody": cohort([person("plan", ["does not exist"])]),
    }


def flags(ns, cohort_id):
    def simple(properties, rollout=100, **extra):
        return {"groups": [{"properties": properties, "rollout_percentage": rollout}], **extra}

    ab = {"variants": [{"key": "control", "rollout_percentage": 34}, {"key": "a", "rollout_percentage": 33},
                       {"key": "b", "rollout_percentage": 33}]}
    # Names that start with "rollout" depend on a hash of the distinct id, so they
    # are only comparable between runs with the same namespace.
    return {
        "everyone": simple([]),
        "nobody": simple([], 0),
        "pro": simple([person("plan", ["pro"])]),
        "not-pro": simple([person("plan", ["pro"], "is_not")]),
        "seats-over-50": simple([person("seats", 50, "gt")]),
        "regex": simple([person("email", r"^user-\d*[02468]@", "regex")]),
        "is-set": simple([person("first_plan", "is_set", "is_set")]),
        "unicode": simple([person("bio", ["山田太郎", "🦔🚀"])]),
        "cohort": simple([{"key": "id", "type": "cohort", "value": cohort_id}]),
        "payload": simple([person("beta", ["true"])], payloads={"true": '{"color": "grün", "n": 1.5}'}),
        "two-groups": {"groups": [{"properties": [person("country", ["DE"])], "rollout_percentage": 100},
                                  {"properties": [person("plan", ["free"]), person("beta", ["true"])], "rollout_percentage": 100}]},
        "company-tech": simple([{"key": "industry", "type": "group", "group_type_index": 0, "operator": "exact", "value": ["tech"]}],
                               aggregation_group_type_index=0),
        "rollout-30": simple([], 30),
        "rollout-variants": simple([], 100, multivariate=ab, payloads={"a": '"A"'}),
        "rollout-variants-half": simple([person("country", ["US", "JP", "IN"])], 50, multivariate=ab),
    }


def insights(ns):
    here = [{"key": "run", "type": "event", "operator": "exact", "value": [ns]}]
    dates = {"date_from": WINDOW[0], "date_to": WINDOW[1]}

    def node(event, **extra):
        return {"kind": "EventsNode", "event": event, "name": event, **extra}

    def query(kind, **fields):
        return {"kind": kind, "properties": here, "dateRange": dates, **fields}

    return {
        "trends daily": query("TrendsQuery", interval="day", series=[node("$pageview"), node("purchase")]),
        "trends weekly users": query("TrendsQuery", interval="week", series=[node("$pageview", math="dau")]),
        "trends sum": query("TrendsQuery", interval="week", series=[node("purchase", math="sum", math_property="amount")]),
        "trends breakdown": query("TrendsQuery", interval="week", series=[node("$pageview")],
                                  breakdownFilter={"breakdown": "$browser", "breakdown_type": "event"}),
        "trends person breakdown": query("TrendsQuery", interval="month", series=[node("purchase")],
                                         breakdownFilter={"breakdown": "plan", "breakdown_type": "person"}),
        "funnel": query("FunnelsQuery", series=[node("$pageview"), node("item viewed"), node("purchase")],
                        funnelsFilter={"funnelWindowInterval": 14, "funnelWindowIntervalUnit": "day"}),
        "funnel strict": query("FunnelsQuery", series=[node("$pageview"), node("$autocapture")],
                               funnelsFilter={"funnelOrderType": "strict"}),
        "retention": query("RetentionQuery", retentionFilter={
            "period": "Week", "totalIntervals": 5, "retentionType": "retention_first_time",
            "targetEntity": {"id": "$pageview", "name": "$pageview", "type": "events"},
            "returningEntity": {"id": "$pageview", "name": "$pageview", "type": "events"}}),
        "paths": query("PathsQuery", pathsFilter={"includeEventTypes": ["$pageview"], "stepLimit": 4, "edgeLimit": 500}),
    }


def hogql(ns, cohort_ids):
    here = f"properties.run = '{ns}'"
    window = f"timestamp >= '{WINDOW[0]}' AND timestamp < '{WINDOW[1]}'"
    return {
        "events by name": f"SELECT event, count() AS c, count(DISTINCT person_id) FROM events WHERE {here} GROUP BY event ORDER BY event",
        "sent twice": f"SELECT count(), count(DISTINCT uuid) FROM events WHERE {here} AND event = 'sent twice'",
        "events by day": f"SELECT toStartOfDay(timestamp) AS day, count() FROM events WHERE {here} AND {window} GROUP BY day ORDER BY day",
        "person property": f"SELECT person.properties.plan AS plan, count() FROM events WHERE {here} GROUP BY plan ORDER BY plan",
        "json access": f"SELECT toString(properties.nested.`ключ`) AS v, count(), max(toFloat(properties.price)) FROM events WHERE {here} AND event = 'item viewed' GROUP BY v ORDER BY v",
        "text": f"SELECT toString(properties.text) AS t, count() FROM events WHERE {here} AND event = 'item viewed' GROUP BY t ORDER BY t",
        "elements": f"SELECT elements_chain, count() FROM events WHERE {here} AND event = '$autocapture' GROUP BY elements_chain ORDER BY elements_chain",
        "sessions": f"SELECT count(DISTINCT $session_id), min(timestamp), max(timestamp) FROM events WHERE {here} AND {window}",
        "groups": f"SELECT toString($group_0) AS g, sum(toFloat(properties.amount)) FROM events WHERE {here} AND event = 'purchase' GROUP BY g ORDER BY g",
        "conditional": f"SELECT countIf(properties.$browser = 'Chrome'), countIf(properties.$browser IS NULL), uniqExact(distinct_id) FROM events WHERE {here}",
        "window function": f"SELECT event, c, sum(c) OVER (ORDER BY event) FROM (SELECT event, count() AS c FROM events WHERE {here} GROUP BY event) ORDER BY event",
        **{f"cohort {name}": f"SELECT count(DISTINCT person_id) FROM events WHERE {here} AND person_id IN COHORT {number}"
           for name, number in cohort_ids.items()},
    }


def more_insights(ns):
    """More kinds and options than insights(). The windows of the funnels fit the
    traffic: seconds between two events, 2 to 24 hours between two visits."""
    here = [{"key": "run", "type": "event", "operator": "exact", "value": [ns]}]

    def node(event, **extra):
        return {"kind": "EventsNode", "event": event, "name": event, **extra}

    def query(kind, *events, start=WINDOW[0], end=WINDOW[1], **fields):
        series = [node(event) if isinstance(event, str) else event for event in events]
        return {"kind": kind, "properties": here, "dateRange": {"date_from": start, "date_to": end},
                **({"series": series} if series else {}), **fields}

    def trends(*events, interval="week", **fields):
        return query("TrendsQuery", *events, interval=interval, **fields)

    def funnel(*events, **options):
        extra = {key: options.pop(key) for key in ("breakdownFilter", "interval") if key in options}
        return query("FunnelsQuery", *events, funnelsFilter=options, **extra)

    def retention(period, count, returning="$pageview", kind="retention_first_time", **options):
        entity = lambda name: {"id": name, "name": name, "type": "events"}
        return query("RetentionQuery", retentionFilter={
            "period": period, "totalIntervals": count, "retentionType": kind,
            "targetEntity": entity("$pageview"), "returningEntity": entity(returning), **options})

    def prices(math):
        return node("item viewed", math=math, math_property="price")

    def by(name, kind="event", **options):
        return {"breakdown": name, "breakdown_type": kind, **options}

    steps = ("$pageview", "item viewed", "purchase")
    return {
        "trends hourly": trends("$pageview", interval="hour", start="2026-11-05", end="2026-11-06"),
        "trends monthly": trends("$pageview", interval="month"),
        "trends exact times": trends("$pageview", interval="day", dateRange={
            "date_from": "2026-11-05T12:00:00", "date_to": "2026-11-09T06:30:00", "explicitDate": True}),
        **{f"trends {math}": trends(prices(math)) for math in ("avg", "min", "max", "median", "p90", "p99")},
        "trends weekly active": trends(node("$pageview", math="weekly_active"), interval="day"),
        "trends monthly active": trends(node("$pageview", math="monthly_active"), interval="day"),
        "trends sessions": trends(node("$pageview", math="unique_session"), interval="day"),
        "trends session duration": trends(node("$pageview", math="avg", math_property="$session_duration", math_property_type="session_properties")),
        "trends unique groups": trends(node("purchase", math="unique_group", math_group_type_index=0)),
        "trends first time": trends(node("$pageview", math="first_time_for_user"), interval="day"),
        "trends per user": trends(node("$pageview", math="avg_count_per_actor")),
        "trends formula": trends("purchase", "$pageview", trendsFilter={"formula": "A / B * 100"}),
        "trends two formulas": trends("purchase", "$pageview", trendsFilter={"formulaNodes": [
            {"formula": "A + B", "custom_name": "both"}, {"formula": "B - A"}]}),
        "trends formula breakdown": trends("purchase", "$pageview", trendsFilter={"formula": "A / B"}, breakdownFilter=by("$browser")),
        "trends cumulative": trends("$pageview", interval="day", trendsFilter={"display": "ActionsLineGraphCumulative"}),
        "trends number": trends(node("$pageview", math="dau"), trendsFilter={"display": "BoldNumber"}),
        "trends table": trends("$pageview", trendsFilter={"display": "ActionsBarValue"}, breakdownFilter=by("$browser")),
        "trends smoothed": trends("$pageview", interval="day", trendsFilter={"smoothingIntervals": 3}),
        "trends compare": trends("$pageview", interval="day", start="2026-11-12", end="2026-11-16", compareFilter={"compare": True}),
        "trends compare week": trends("$pageview", interval="day", start="2026-11-12", end="2026-11-14",
                                      compareFilter={"compare": True, "compare_to": "-1w"}),
        "trends other": trends("$pageview", breakdownFilter=by("$pathname", breakdown_limit=3)),
        "trends without other": trends("$pageview", breakdownFilter=by("$pathname", breakdown_limit=3, breakdown_hide_other_aggregation=True)),
        "trends missing value": trends("$pageview", "purchase", breakdownFilter=by("currency")),
        "trends two breakdowns": trends("$pageview", breakdownFilter={"breakdowns": [
            {"property": "$browser", "type": "event"}, {"property": "plan", "type": "person"}]}),
        "trends bins": trends("item viewed", breakdownFilter={"breakdowns": [{"property": "price", "type": "event", "histogram_bin_count": 5}]}),
        "trends expression breakdown": trends("$pageview", breakdownFilter=by("length(properties.$pathname)", "hogql")),
        "trends person filter": trends(node("$pageview", properties=[person("plan", ["pro", "free"]), person("seats", 120, "gt")])),
        "trends event filters": trends(*(node("$pageview", properties=[{"key": "$pathname", "type": "event", "operator": operator, "value": value}])
                                         for operator, value in (("icontains", "DOCS"), ("not_icontains", "docs"), ("regex", "^/app"), ("is_not", ["/"])))),
        "trends or": trends("$pageview", properties={"type": "AND", "values": [{"type": "AND", "values": here}, {"type": "OR", "values": [
            {"key": "$pathname", "type": "event", "operator": "exact", "value": ["/app"]}, person("country", ["DE"])]}]}),
        **{f"funnel {size} {unit}": funnel(*steps, funnelWindowInterval=size, funnelWindowIntervalUnit=unit)
           for size, unit in ((2, "minute"), (3, "hour"), (1, "day"), (14, "day"))},
        "funnel breakdown": funnel(*steps, breakdownFilter=by("$browser")),
        "funnel person breakdown": funnel(*steps, breakdownFilter=by("plan", "person")),
        "funnel last touch": funnel(*steps, breakdownFilter=by("$pathname"), breakdownAttributionType="last_touch"),
        "funnel step breakdown": funnel(*steps, breakdownFilter=by("$pathname"), breakdownAttributionType="step", breakdownAttributionValue=1),
        "funnel unordered": funnel(*steps, funnelOrderType="unordered"),
        "funnel exclusion": funnel("$pageview", "purchase", exclusions=[
            {"kind": "EventsNode", "event": "$autocapture", "name": "$autocapture", "funnelFromStep": 0, "funnelToStep": 1}]),
        "funnel same step twice": funnel("$pageview", "$pageview", "$pageview", funnelWindowInterval=1, funnelWindowIntervalUnit="hour"),
        "funnel over time": funnel("$pageview", "purchase", funnelVizType="trends", interval="day"),
        "funnel time to convert": funnel("$pageview", "purchase", funnelVizType="time_to_convert"),
        "retention day": retention("Day", 8),
        "retention day recurring": retention("Day", 8, kind="retention_recurring"),
        "retention day other event": retention("Day", 8, returning="purchase"),
        "retention month": retention("Month", 2),
        "retention day cumulative": retention("Day", 8, cumulative=True),
        "lifecycle day": query("LifecycleQuery", "$pageview", interval="day"),
        "lifecycle week": query("LifecycleQuery", "$pageview", interval="week"),
        "stickiness day": query("StickinessQuery", "$pageview", "purchase", interval="day"),
        "stickiness week": query("StickinessQuery", "$pageview", interval="week"),
        "stickiness twice a day": query("StickinessQuery", "$pageview", interval="day", stickinessFilter={
            "stickinessCriteria": {"operator": "gte", "value": 2}}),
        "stickiness cumulative": query("StickinessQuery", "$pageview", interval="day", stickinessFilter={"computedAs": "cumulative"}),
    }


ZONE = "America/New_York"   # its clocks went back on 2026-11-01


def zone_insights(ns):
    """Asked again while the project's time zone is ZONE."""
    names = ("trends hourly", "trends monthly", "trends exact times", "trends weekly active", "trends cumulative", "trends compare",
             "funnel over time", "retention day", "lifecycle day", "lifecycle week", "stickiness day")
    more = more_insights(ns)
    return {**{name: more[name] for name in names}, "trends daily": insights(ns)["trends daily"],
            "trends hourly, clocks change": {**more["trends hourly"], "dateRange": {"date_from": "2026-11-01", "date_to": "2026-11-02"}},
            "trends weekly users": insights(ns)["trends weekly users"]}


def zone_hogql(ns):
    here = f"properties.run = '{ns}' AND timestamp >= '{WINDOW[0]}' AND timestamp < '{WINDOW[1]}'"
    return {f"sql {name}": f"SELECT {name}(timestamp) AS t, count() FROM events WHERE {here} GROUP BY t ORDER BY t LIMIT 1000"
            for name in ("toStartOfDay", "toStartOfWeek", "toHour", "toDate")}


def query_names():
    return set(hogql("x~", dict.fromkeys(cohorts("x~"), 0)))


def insight_names():
    return set(insights("x~"))


def dashboard_names():
    return {"dashboard", *(f"{kind} {name}" for name in insight_names() for kind in ("insight", "tile"))}


def more_names():
    return set(more_insights("x~"))


def zone_names():
    return zone_insights("x~").keys() | zone_hogql("x~").keys()


def fingerprints():
    """Per section. Answers to other questions are not comparable."""
    ns = "x~"
    ids = dict.fromkeys(cohorts(ns), 0)
    parts = {"flags": (cohorts(ns), flags(ns, 0)), "queries": (cohorts(ns), hogql(ns, ids)), "insights": insights(ns), "dashboards": insights(ns),
             "more": more_insights(ns), "zone": (ZONE, zone_insights(ns), zone_hogql(ns)), "sql": sql_questions.questions(), **wide.questions()}
    return {name: hashlib.sha256(json.dumps(part, sort_keys=True).encode()).hexdigest()[:16] for name, part in parts.items()}
