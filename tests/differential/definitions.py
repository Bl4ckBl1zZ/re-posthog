"""Cohorts, flags, insights, dashboards and HogQL that both sides must answer the
same. Everything is limited to one namespace, so several runs fit in one project.
"""

from traffic import WINDOW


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


def flags(ns, cohort_ids):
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
        "cohort": simple([{"key": "id", "type": "cohort", "value": cohort_ids["payers"]}]),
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
    # "sent twice" may be stored twice for a while, see traffic.py.
    here = f"properties.run = '{ns}' AND event != 'sent twice'"
    window = f"timestamp >= '{WINDOW[0]}' AND timestamp < '{WINDOW[1]}'"
    return {
        "events by name": f"SELECT event, count() AS c, count(DISTINCT person_id) FROM events WHERE {here} GROUP BY event ORDER BY event",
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
