"""Writes metrics.json: what PostHog's own converter makes of made-up old metrics.

    python generate.py <a checkout of PostHog>

It runs PostHog's functions from that checkout. Nothing of them is stored here.
`ours` says what `migrate copy` does: `same`, `same and <field>` when we keep one more, or
`stays` with the reason, when the conversion would count something else.
"""

import ast
import json
import pathlib
import sys

source = pathlib.Path(sys.argv[1], "posthog/models/utils.py").read_text(encoding="utf-8")
wanted = {"convert_funnel_query", "convert_trends_query", "convert_legacy_metric"}
tree = ast.parse(source)
tree.body = [node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name in wanted]
posthog: dict = {}
exec(compile(tree, "utils.py", "exec"), posthog)


def event(name="purchase", **more):
    return {"kind": "EventsNode", "event": name, "name": name, **more}


def trends(*series, **more):
    query = {"kind": "TrendsQuery", "series": list(series) or [event()]}
    query.update(more.pop("query", {}))
    return {"kind": "ExperimentTrendsQuery", "count_query": query, **more}


def funnel(*series, **more):
    steps = list(series) or [event("$pageview"), event()]
    query = {"kind": "FunnelsQuery", "series": steps}
    query.update(more.pop("query", {}))
    return {"kind": "ExperimentFunnelsQuery", "funnels_query": query, **more}


CASES = [
    ("a count", trends(name="Buys", uuid="00000000-0000-4000-8000-000000000001"), "same"),
    ("a count that says so", trends(event(math="total")), "same"),
    ("a sum", trends(event(math="sum", math_property="price", math_property_type="event_properties")), "same"),
    ("people", trends(event(math="dau")), "same"),
    ("sessions", trends(event(math="unique_session")), "same"),
    ("an action", trends({"kind": "ActionsNode", "id": 1, "name": "Buys"}), "same"),
    ("a step with a filter", trends(event(properties=[{"key": "plan", "value": "pro", "type": "event"}])), "same"),
    ("an empty exposure query", trends(exposure_query=None), "same"),
    ("an own exposure query", trends(exposure_query={"kind": "TrendsQuery", "series": [event("seen")]}), "stays"),
    ("an average", trends(event(math="avg", math_property="price")), "stays"),
    ("several series", trends(event(), event("refund")), "stays"),
    ("a formula", trends(query={"trendsFilter": {"formula": "A * 2"}}), "stays"),
    ("a breakdown", trends(query={"breakdownFilter": {"breakdown": "$browser"}}), "stays"),
    ("filters of the whole insight", trends(query={"properties": [{"key": "a", "value": "b", "type": "event"}]}), "stays"),
    ("a warehouse", trends({"kind": "DataWarehouseNode", "id": "t", "table_name": "t"}), "stays"),
    ("a funnel", funnel(name="Checkout"), "same"),
    ("a funnel with a window", funnel(query={"funnelsFilter": {"funnelWindowInterval": 7, "funnelWindowIntervalUnit": "day"}}), "same"),
    ("a funnel in any order", funnel(query={"funnelsFilter": {"funnelOrderType": "unordered"}}), "same and funnel_order_type"),
    ("a funnel with exclusions", funnel(query={"funnelsFilter": {"exclusions": [event("logout", funnelFromStep=0, funnelToStep=1)]}}), "stays"),
    ("a funnel by group", funnel(query={"aggregation_group_type_index": 0}), "stays"),
    ("a funnel with a breakdown", funnel(query={"breakdownFilter": {"breakdowns": [{"property": "$browser"}]}}), "stays"),
    ("a funnel with a warehouse", funnel(event(), {"kind": "DataWarehouseNode", "id": "t", "table_name": "t"}), "stays"),
]

out = [
    {"name": name, "old": old, "posthog": posthog["convert_legacy_metric"](json.loads(json.dumps(old))), "ours": ours}
    for name, old, ours in CASES
]
path = pathlib.Path(__file__).with_name("metrics.json")
path.write_text(json.dumps(out, indent=1) + "\n", encoding="utf-8", newline="\n")
print(len(out), "metrics")
