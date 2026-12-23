"""Makes `fixtures/insights/stored.json` of what `collect.py` found:

    python -I tools/stored-insights/corpus.py found.json > fixtures/insights/stored.json

Of insights that differ only in names, numbers and dates it keeps one, and counts the others.
Then it adds one insight for each option in PostHog's schema that the found ones lack.
"""

import collections
import copy
import hashlib
import json
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parents[2] / "crates/migrate"
SCHEMA = json.loads((HERE / "src/convert/posthog-query-schema.json").read_text(encoding="utf-8"))["definitions"]
ORACLE = HERE / "tests/convert/oracle"

# Values of these say what something is called, and not how it works.
FREE = set(
    "id name custom_name event key value label title description breakdown property math_property query expression "
    "short_id color table_name uuid text pathsHogQLExpression math_hogql startPoint endPoint formula column".split()
)


def shape(node, key=""):
    if isinstance(node, dict):
        return {name: shape(inner, name) for name, inner in sorted(node.items())}
    if isinstance(node, list):
        shapes = []
        for inner in node:
            inner = shape(inner, key)
            if shapes[-2:] != [inner, inner]:
                shapes.append(inner)
        return shapes
    if isinstance(node, bool) or node is None:
        return node
    if isinstance(node, (int, float)):
        return 0
    if key == "query":
        # SQL: what is alike but for texts, numbers and white space.
        return re.sub(r"\s+|'[^']*'|\d+", " ", node)
    return "" if key in FREE else re.sub(r"\d+", "0", node)


def clean(node):
    """Without addresses, tokens and sites of anybody."""
    if isinstance(node, dict):
        return {key: clean(inner) for key, inner in node.items() if key not in ("response", "result")}
    if isinstance(node, list):
        return [clean(inner) for inner in node]
    if isinstance(node, str):
        node = re.sub(r"[\w.+-]+@[\w-]+\.[\w.]*\w", "ada@example.com", node)
        node = re.sub(r"\bph[cx]_\w+", "a-token", node)
        node = re.sub(r"(https?://)(?!localhost|example\.com)[\w.-]+", r"\1example.com", node)
        return re.sub(r"\b(?:[\w-]+\.)*(?:hedgebox|posthog)\.(?:net|com)\b", "example.com", node)
    return node


def distinct(node):
    """All cohorts have the id 1 in the found ones, so a list of them has it more than once."""
    if isinstance(node, dict):
        node = {key: distinct(inner) for key, inner in node.items()}
        if isinstance(node.get("breakdown"), list):
            node["breakdown"] = list(dict.fromkeys(node["breakdown"]))
    return [distinct(inner) for inner in node] if isinstance(node, list) else node


def view(source):
    return {"kind": "InsightVizNode", "source": source}


def series(*events, **more):
    return [{"kind": "EventsNode", "event": event, "name": event, **more} for event in events]


def prop(kind, key, value, operator="exact", **more):
    return {"type": kind, "key": key, "value": value, "operator": operator, **more}


BASES = {
    "TrendsQuery": {"series": series("$pageview"), "trendsFilter": {}, "dateRange": {"date_from": "-14d"}},
    "FunnelsQuery": {"series": series("$pageview", "signed_up", "paid"), "funnelsFilter": {}, "dateRange": {"date_from": "-14d"}},
    "RetentionQuery": {
        "retentionFilter": {
            "period": "Day", "totalIntervals": 8, "retentionType": "retention_first_time",
            "targetEntity": {"id": "$pageview", "type": "events"}, "returningEntity": {"id": "paid", "type": "events"},
        },
    },
    "PathsQuery": {"pathsFilter": {"includeEventTypes": ["$pageview", "custom_event"]}, "dateRange": {"date_from": "-14d"}},
    "StickinessQuery": {"series": series("$pageview"), "stickinessFilter": {}, "dateRange": {"date_from": "-14d"}},
    "LifecycleQuery": {"series": series("$pageview"), "lifecycleFilter": {}, "dateRange": {"date_from": "-14d"}},
}

# Something for the options that take any text or number.
SAMPLES = {
    "aggregation_group_type_index": [0], "samplingFactor": [0.1, 1], "dataColorTheme": [1],
    "date_from": ["all", "dStart", "-1dStart", "-24h", "-7d", "-3m", "-1y", "mStart", "-1mStart", "yStart", "wStart", "-2q",
                  "2024-01-10", "2024-01-10T08:00:00", "2024-01-10T08:00:00Z", None],
    "date_to": ["-1d", "dEnd", "-1dEnd", "-1mEnd", "2024-01-20", None], "daysOfWeek": [[1, 2, 3, 4, 5]],
    "breakdown_limit": [3, 25], "breakdown_histogram_bin_count": [5], "compare_to": ["-1w", "-2m"],
    "aggregationAxisPrefix": ["$"], "aggregationAxisPostfix": [" ms"], "decimalPlaces": [2], "minDecimalPlaces": [1],
    "formula": ["A * 2", "A / (A + 1)"], "formulas": [["A", "A * 2"]], "formulaNodes": [[{"formula": "A + 1", "custom_name": "One more"}]],
    "goalLines": [[{"label": "Goal", "value": 100}]], "hiddenLegendIndexes": [[0]], "confidenceLevel": [95], "movingAverageIntervals": [7],
    "resultCustomizations": [{"0": {"assignmentBy": "position", "color": "preset-2"}}], "yAxisScaleType": ["log10", "linear"],
    "smoothingIntervals": [7], "metricChangeIncreaseColor": ["preset-1"], "binCount": [6], "breakdownAttributionValue": [1],
    "funnelAggregateByHogQL": ["person_id", "properties.$session_id"], "funnelFromStep": [1], "funnelToStep": [1, 2],
    "funnelWindowInterval": [1, 30], "exclusions": [[{"kind": "EventsNode", "event": "left", "funnelFromStep": 0, "funnelToStep": 1}]],
    "hiddenLegendBreakdowns": [["Firefox"]], "breakdownSorting": ["-breakdown_value"],
    "aggregationProperty": ["price"], "cohortLabelStartIndex": [1], "minimumOccurrences": [2], "retentionCustomBrackets": [[1, 3, 5]],
    "selectedInterval": [1], "totalIntervals": [3, 14], "edgeLimit": [10], "stepLimit": [3], "startPoint": ["/"], "endPoint": ["/pricing"],
    "excludeEvents": [["/docs"]], "localPathCleaningFilters": [[{"alias": "/<id>", "regex": "/\\d+"}]], "minEdgeWeight": [1], "maxEdgeWeight": [100],
    "pathGroupings": [["/blog/*"]], "pathsHogQLExpression": ["properties.$browser"], "stickinessCriteria": [{"operator": "gte", "value": 2}],
    "toggledLifecycles": [["new"], ["dormant", "returning"]], "intervalCount": [2], "includeEventTypes": [["$pageview"], ["$screen"], ["custom_event"], ["hogql"]],
    "math_multiplier": [0.001], "custom_name": ["Visits"], "limit": [10], "optionalInFunnel": [True],
    "math_property_revenue_currency": [{"static": "EUR"}, {"property": "currency"}],
}
SKIP = {"funnelPathsFilter", "response", "version", "modifiers", "tags", "kind", "event", "name", "chartStyle", "nodes", "conversionGoal", "marketingAnalyticsCostFallback", "calendarHeatmapFilter", "customAggregationTarget", "series", "properties", "fixedProperties", "breakdown", "breakdowns", "breakdown_type", "breakdown_group_type_index", "math", "math_property", "math_property_type", "math_hogql", "math_group_type_index", "targetEntity", "returningEntity", "orderBy", "aggregationPropertyType", "pathStartKey", "pathEndKey", "pathDropoffKey"}


def options(definition):
    """Pairs of a path and a value, one for each thing that can be set."""
    for key, inner in SCHEMA[definition]["properties"].items():
        if key in SKIP:
            continue
        if key in SAMPLES:
            yield from (((key,), item) for item in SAMPLES[key])
            continue
        for part in inner.get("anyOf", [inner]):
            if "$ref" in part:
                name = part["$ref"].split("/")[-1]
                part = SCHEMA[name]
                if "properties" in part:
                    yield from (((key, *path), item) for path, item in options(name))
                    continue
            if "enum" in part:
                yield from (((key,), item) for item in part["enum"])
            elif part.get("type") == "boolean" or "boolean" in part.get("type", ()):
                yield from (((key,), item) for item in (True, False))


def put(query, path, item):
    query = copy.deepcopy(query)
    node = query
    for key in path[:-1]:
        node = node.setdefault(key, {})
    node[path[-1]] = item
    return query


def companions(query):
    """What an option needs to mean something."""
    trends, retention, funnel = query.get("trendsFilter", {}), query.get("retentionFilter", {}), query.get("funnelsFilter", {})
    if trends.get("display") == "BoxPlot":
        query["series"][0].update(math="avg", math_property="price")
    if trends.get("display") == "WorldMap":
        query["breakdownFilter"] = {"breakdown": "$geoip_country_code", "breakdown_type": "event"}
    if trends.get("display") == "ScatterPlot":
        query["series"] = series("$pageview", "paid")
    if retention.get("aggregationType") in ("sum", "avg"):
        retention["aggregationProperty"] = "price"
    if funnel.get("breakdownAttributionType") or "breakdownAttributionValue" in funnel:
        query["breakdownFilter"] = {"breakdown": "$browser", "breakdown_type": "event"}
        if "breakdownAttributionValue" in funnel:
            funnel["breakdownAttributionType"] = "step"
    if "compare_to" in query.get("compareFilter", {}):
        query["compareFilter"]["compare"] = True
    if "hogql" in query.get("pathsFilter", {}).get("includeEventTypes", ()):
        query["pathsFilter"]["pathsHogQLExpression"] = "event"
    if "pathsHogQLExpression" in query.get("pathsFilter", {}):
        query["pathsFilter"]["includeEventTypes"] = ["hogql"]
    return query


def maths():
    for math in dict.fromkeys(m for part in SCHEMA["MathType"]["anyOf"] for m in SCHEMA[part["$ref"].split("/")[-1]].get("enum", ["hogql"])):
        more = {"math": math}
        if math in SCHEMA["PropertyMathType"]["enum"]:
            more["math_property"] = "price"
        if "group" in math:
            more["math_group_type_index"] = 0
        if math == "hogql":
            more["math_hogql"] = "avg(toFloat(properties.price))"
        yield more
    yield {"math": "avg", "math_property": "$session_duration", "math_property_type": "session_properties"}
    yield {"math": "avg", "math_property": "age", "math_property_type": "person_properties"}


VALUES = {
    "regex": "^Fire", "not_regex": "^Fire", "gt": 5, "gte": "5", "lt": 5, "lte": 5, "min": 5, "max": 5, "between": [1, 10], "not_between": [1, 3],
    "is_set": "is_set", "is_not_set": "is_not_set", "is_date_exact": "2024-01-10", "is_date_before": "-1d", "is_date_after": "2024-01-10",
    "in": ["Firefox", "Safari"], "not_in": ["Safari"], "icontains_multi": ["fire", "saf"], "not_icontains_multi": ["saf"],
}


def filters():
    for operator in SCHEMA["PropertyOperator"]["enum"]:
        if operator == "flag_evaluates_to":
            continue
        numeric = operator in ("gt", "gte", "lt", "lte", "min", "max", "between", "not_between")
        key = "price" if numeric else "seen_at" if "date" in operator else "$app_version" if "semver" in operator else "$browser"
        given = VALUES.get(operator, "1.2.*" if operator == "semver_wildcard" else "1.2.3" if "semver" in operator else "Firefox")
        if "cleaned" in operator:
            key, given = "$pathname", "/pricing"
        yield prop("event", key, given, operator)
        if operator in ("exact", "is_not", "icontains", "regex", "is_set", "is_not_set", "gt"):
            yield prop("person", "age" if numeric else "email", given, operator)
    yield prop("event", "$browser", ["Firefox", "Safari"])
    yield prop("event", "$browser", None, "is_not_set")
    yield prop("event", "paid", ["true"])
    yield prop("event", "price", 9.5)
    yield {"key": "$browser", "value": "Firefox"}
    yield prop("person_metadata", "created_at", "-30d", "is_date_after")
    yield prop("event_metadata", "event", "$pageview")
    yield prop("event_metadata", "distinct_id", ["someone"])
    yield prop("session", "$session_duration", 1, "gt")
    yield prop("session", "$entry_pathname", ["/"])
    yield prop("session", "$channel_type", ["Direct"])
    for key, given in [("tag_name", "a"), ("text", "Buy"), ("href", "/pricing"), ("selector", "a.buy")]:
        yield prop("element", key, [given])
    yield prop("group", "plan", ["pro"], group_type_index=0)
    yield prop("group", "$group_key", ["acme"], group_type_index=0)
    yield prop("cohort", "id", 1, "in")
    yield prop("cohort", "id", 1, "not_in")
    yield prop("cohort", "id", 1, None)
    yield prop("feature", "$feature/beta", ["test"])
    yield prop("flag", "1", True, "flag_evaluates_to")
    yield prop("recording", "duration", 60, "gt")
    yield {"type": "hogql", "key": "properties.price > 5"}
    yield {"type": "empty"}
    yield prop("behavioral", "$pageview", "performed_event", None, event_type="events", time_value=7, time_interval="day", negation=False)
    yield prop("log_entry", "message", "hello", "icontains")
    yield prop("data_warehouse", "orders.total", 5, "gt")
    yield prop("data_warehouse_person_property", "orders.total", 5, "gt")
    yield prop("revenue_analytics", "revenue_analytics_product.name", ["Pro"])
    yield prop("error_tracking_issue", "first_seen", "-1d", "is_date_after")


BREAKDOWNS = [
    {"breakdown": "$browser", "breakdown_type": "event"}, {"breakdown": "$browser"}, {"breakdown": "email", "breakdown_type": "person"},
    {"breakdown": "$session_duration", "breakdown_type": "session"}, {"breakdown": "$channel_type", "breakdown_type": "session"},
    {"breakdown": "plan", "breakdown_type": "group", "breakdown_group_type_index": 0}, {"breakdown": [1], "breakdown_type": "cohort"},
    {"breakdown": ["all", 1], "breakdown_type": "cohort"}, {"breakdown": 1, "breakdown_type": "cohort"},
    {"breakdown": "properties.$browser", "breakdown_type": "hogql"}, {"breakdown": "tag_name", "breakdown_type": "element"},
    {"breakdown": "distinct_id", "breakdown_type": "event_metadata"}, {"breakdown": ["$browser", "$os"], "breakdown_type": "event"},
    {"breakdown": "price", "breakdown_type": "event", "breakdown_histogram_bin_count": 4},
    {"breakdown": "$current_url", "breakdown_type": "event", "breakdown_normalize_url": True},
    {"breakdown": "$pathname", "breakdown_type": "event", "breakdown_path_cleaning": True},
    {"breakdown": "$browser", "breakdown_type": "event", "breakdown_hide_other_aggregation": True, "breakdown_limit": 1},
    {"breakdowns": [{"property": "$browser", "type": "event"}]}, {"breakdowns": [{"property": "$browser", "type": "event"}, {"property": "email", "type": "person"}]},
    {"breakdowns": [{"property": "price", "type": "event", "histogram_bin_count": 3}]}, {"breakdowns": [{"property": 1, "type": "cohort"}]},
    {"breakdowns": [{"property": "plan", "type": "group", "group_type_index": 0}]}, {"breakdowns": [{"property": "properties.$os", "type": "hogql"}]},
]


def variants():
    for kind, base in BASES.items():
        base = {"kind": kind, **base}
        for path, item in options(kind):
            yield view(companions(put(base, path, item)))
        if kind in ("TrendsQuery", "FunnelsQuery", "RetentionQuery"):
            for breakdown in BREAKDOWNS:
                yield view(put(base, ("breakdownFilter",), breakdown))
        if "series" in base:
            for more in maths():
                query = copy.deepcopy(base)
                query["series"][-1].update(more)
                yield view(query)
            yield view(put(base, ("series",), [{"kind": "ActionsNode", "id": 1, "name": "An action"}] * len(base["series"])))
            yield view(put(base, ("series",), series(*[None] * len(base["series"]))))
            group = {"kind": "GroupNode", "operator": "OR", "name": "Either", "nodes": series("$pageview", "paid")}
            yield view(put(base, ("series",), [group] * len(base["series"])))
        for item in filters() if kind == "TrendsQuery" else ():
            query = copy.deepcopy(base)
            query["series"][0]["properties"] = [item]
            yield view(query)
        for item in [prop("event", "$browser", ["Firefox"]), prop("person", "email", "example.com", "icontains"), prop("cohort", "id", 1, "in")]:
            yield view(put(base, ("properties",), [item]))
            group = {"type": "OR", "values": [{"type": "AND", "values": [item]}, {"type": "OR", "values": [prop("event", "$os", ["Mac OS X"])]}]}
            yield view(put(base, ("properties",), group))
    funnel = {"kind": "FunnelsQuery", **BASES["FunnelsQuery"]}
    for way in SCHEMA["FunnelPathType"]["enum"]:
        path = {"funnelPathType": way, "funnelStep": 2, "funnelSource": funnel}
        yield view({"kind": "PathsQuery", **BASES["PathsQuery"], "funnelPathsFilter": path})
    yield from sql()


def sql():
    query = {"kind": "HogQLQuery", "query": "SELECT toDate(timestamp) AS day, count() AS visits FROM events WHERE {filters} GROUP BY day ORDER BY day"}
    filters = {"dateRange": {"date_from": "-14d"}, "properties": [prop("event", "$browser", ["Firefox"])]}
    for display in SCHEMA["ChartDisplayType"]["enum"]:
        settings = {"xAxis": {"column": "day"}, "yAxis": [{"column": "visits", "settings": {"formatting": {"prefix": "", "suffix": ""}}}]}
        yield {"kind": "DataVisualizationNode", "source": {**query, "filters": filters}, "display": display, "chartSettings": settings}
    yield {"kind": "DataTableNode", "source": {**query, "filters": filters}, "full": True}


def old_variants():
    page = {"id": "$pageview", "name": "$pageview", "type": "events", "order": 0}
    paid = {"id": "paid", "name": "paid", "type": "events", "order": 1}
    act = {"id": 1, "name": "An action", "type": "actions", "order": 0}
    trends = {"insight": "TRENDS", "events": [page], "date_from": "-14d"}
    funnel = {"insight": "FUNNELS", "events": [page, paid], "date_from": "-14d"}
    retention = {"insight": "RETENTION", "period": "Day", "target_entity": page, "returning_entity": paid}
    paths = {"insight": "PATHS", "include_event_types": ["$pageview"], "date_from": "-14d"}
    lists = [
        (trends, {
            "display": [d for d in SCHEMA["ChartDisplayType"]["enum"] if d not in ("Auto", "BoxPlot", "Metric", "CalendarHeatmap", "TwoDimensionalHeatmap", "SlopeGraph", "ScatterPlot")] + ["ActionsBar"],
            "interval": ["hour", "day", "week", "month", "minute"], "compare": [True, False, "true"], "formula": ["A * 2"], "actions": [[act]], "breakdown_limit": [5],
            "date_from": SAMPLES["date_from"], "date_to": SAMPLES["date_to"], "smoothing_intervals": [1, 7], "filter_test_accounts": [True, "false"],
            "show_values_on_series": [True], "show_legend": [True], "hidden_legend_keys": [{"0": True}], "aggregation_axis_format": ["duration", "percentage"],
            "aggregation_axis_prefix": ["$"], "sampling_factor": [0.1, None], "shown_as": ["Volume", "Stickiness", "Lifecycle"], "y_axis_scale_type": ["log10"],
            "entity_type": ["events"], "new_entity": [[]], "show_percent_stack_view": [True], "decimal_places": [1],
            "properties": [[prop("event", "$browser", ["Firefox"])], {"$browser": "Firefox"}, {"$browser__icontains": "Fire"}, [prop("person", "email", "example.com", "icontains")],
                           {"type": "AND", "values": [{"type": "OR", "values": [prop("event", "$browser", "Firefox"), prop("cohort", "id", 1, None)]}]},
                           [{"key": "id", "type": "precalculated-cohort", "value": 1}], json.dumps([prop("event", "$browser", ["Firefox"])])],
        }),
        (funnel, {
            "funnel_viz_type": ["steps", "trends", "time_to_convert"], "funnel_order_type": ["ordered", "strict", "unordered"], "layout": ["horizontal", "vertical"],
            "funnel_window_days": [7], "funnel_window_interval": [3], "funnel_window_interval_unit": ["hour", "week", "month"], "bin_count": [5, "auto"],
            "funnel_step_reference": ["previous"], "funnel_from_step": [0], "funnel_to_step": [1], "exclusions": [[{"id": "left", "type": "events", "funnel_from_step": 0, "funnel_to_step": 1}]],
            "breakdown_attribution_type": ["first_touch", "last_touch", "all_events", "step"], "funnel_aggregate_by_hogql": ["properties.$session_id"], "aggregation_group_type_index": [0],
            "interval": ["day", "week"], "hidden_legend_keys": [{"Firefox": True}],
        }),
        (retention, {
            "period": ["Hour", "Day", "Week", "Month"], "total_intervals": [4], "retention_type": ["retention_recurring", "retention_first_time"], "retention_reference": ["total", "previous"],
            "display": ["ActionsTable", "ActionsLineGraph"], "show_mean": [True], "date_from": ["-7d"], "date_to": ["-1d"], "actions": [[]], "cumulative": [True], "aggregation_group_type_index": [0],
            "returning_entity": [act, json.dumps(paid)],
        }),
        (paths, {
            "include_event_types": [["$screen"], ["custom_event"], ["$pageview", "custom_event"], ["hogql"]], "start_point": ["/"], "end_point": ["/pricing"], "step_limit": [3, "4"], "edge_limit": [20],
            "path_groupings": [["/blog/*"]], "exclude_events": [["/docs"]], "min_edge_weight": [1], "path_type": ["$pageview"], "local_path_cleaning_filters": [[{"alias": "/<id>", "regex": "/\\d+"}]],
            "path_replacements": [True], "paths_hogql_expression": ["event"], "funnel_paths": ["funnel_path_after_step"],
        }),
        ({**trends, "insight": "STICKINESS"}, {"interval": ["week"], "display": ["ActionsBar"], "compare": [True], "stickiness_days": [2]}),
        ({**trends, "insight": "LIFECYCLE"}, {"interval": ["week"], "toggledLifecycles": [["new"]], "show_values_on_series": [True]}),
    ]
    for base, table in lists:
        yield base
        for key, items in table.items():
            for item in items:
                yield {**base, key: item}
    for breakdown in BREAKDOWNS:
        for base in (trends, funnel, retention):
            yield {**base, **breakdown}
    for more in maths():
        yield {**trends, "events": [{**page, **more}]}
    yield {**trends, "events": [{**page, "properties": [prop("event", "$browser", ["Firefox"])]}, paid], "formula": "A / B"}
    yield {"events": [page]}
    yield {"insight": "TRENDS", "events": ["$pageview"]}


def of(stored):
    kind = (stored.get("source") or stored).get("kind") if "kind" in stored else stored.get("insight", "TRENDS")
    return kind if isinstance(kind, str) else "other"


def unfinished(stored):
    """What it lacks to be calculated, or None if it is not even that."""
    kind, query = of(stored), stored.get("source") or stored
    if "kind" not in stored:
        lists = [stored.get(key) or [] for key in ("events", "actions", "new_entity", "data_warehouse")]
        if kind in ("RETENTION", "PATHS") or not all(isinstance(items, list) for items in lists):
            return ""
        return "" if sum(map(len, lists)) else f"{kind} without series"
    if kind == "HogQLQuery":
        return "" if (query.get("query") or "").strip() else "no SQL"
    if kind in ("RetentionQuery", "PathsQuery"):
        return ""
    series = query.get("series") or []
    if any(not isinstance(node, dict) or not node.get("kind") or isinstance(node.get("event"), int) for node in series):
        return None
    return f"{kind} without series" if len(series) < (2 if kind == "FunnelsQuery" else 1) else ""


def main():
    sys.stdout.reconfigure(newline="\n")
    found = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
    everything = [(entry["form"], entry["stored"], len(entry["places"]), "found") for entry in found]
    for name in ("filter_to_query", "filters_to_query_node"):
        for pair in json.loads((ORACLE / f"{name}.json").read_text(encoding="utf-8"))["pairs"]:
            if pair["filters"]:
                everything.append(("filters", pair["filters"], 1, "found"))
    everything += [("query", stored, 0, "schema") for stored in variants()]
    everything += [("filters", stored, 0, "schema") for stored in old_variants()]
    known = collections.OrderedDict()
    for form, stored, places, origin in everything:
        # Tests have hundreds of parts of insights. One of each says what happens to those.
        lacks = "" if origin == "schema" else unfinished(stored)
        if lacks is None:
            continue
        stored = distinct(clean(stored))
        # What was found counts by its shape. A variant differs in a value that a shape hides.
        text = json.dumps([form, lacks or (shape(stored) if origin == "found" else stored)], sort_keys=True)
        entry = known.setdefault(text, {"form": form, "origin": origin, "seen": 0, "stored": stored})
        entry["seen"] += places
    result = {}
    for entry in known.values():
        text = json.dumps(entry["stored"], sort_keys=True)
        key = f"{of(entry['stored']).removesuffix('Query').lower()}-{hashlib.sha256((entry['form'] + text).encode()).hexdigest()[:8]}"
        if key in result:
            result[key]["seen"] += entry["seen"]
        else:
            result[key] = entry
    print("{")
    print(",\n".join(f"{json.dumps(key)}: {json.dumps(entry)}" for key, entry in sorted(result.items())))
    print("}")


if __name__ == "__main__":
    main()
