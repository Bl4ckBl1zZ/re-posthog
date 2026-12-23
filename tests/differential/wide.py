"""Questions for the fourth snapshot: what definitions.py leaves out, web analytics,
experiments, the people behind data points, and random combinations of options.

`Ids` holds the numbers of the cohorts and actions, which differ between two sides.
"""

import dataclasses
import random

from mixed import FLAG, Mixed

START, END = Mixed.window
RANDOM = 50   # per kind and setting
SETTINGS = {  # name -> time zone, first day of the week
    "utc": ("UTC", 0), "berlin monday": ("Europe/Berlin", 1), "new york": ("America/New_York", 0)}
BASE = "https://shop.example.com"


@dataclasses.dataclass
class Ids:
    ns: str
    cohorts: dict
    actions: dict


NO_IDS = Ids("x~", dict.fromkeys(("payers", "beta or large", "ünïcode", "no ratio", "nobody"), 0), dict.fromkeys(("docs", "buy", "expensive"), 0))

TEAM = {
    "path_cleaning_filters": [{"regex": r"\/items\/\d+", "alias": "/items/<id>"}, {"regex": r"\/$", "alias": ""}],
    "test_account_filters": [{"key": "plan", "type": "person", "operator": "is_not", "value": ["enterprise"]}],
}


def actions(ns):
    return {
        "docs": [{"event": "$pageview", "url": "/docs", "url_matching": "contains"}],
        "buy": [{"event": "$autocapture", "selector": "button.btn-primary", "text": "Buy", "text_matching": "exact"}],
        "expensive": [{"event": "purchase"}, {"event": "item viewed", "properties": [event("price", 500, "gt")]}],
    }


def filter_of(kind, key, value, operator="exact", **extra):
    return {"key": key, "type": kind, "operator": operator, "value": value, **extra}


def event(key, value, operator="exact"):
    return filter_of("event", key, value, operator)


def person(key, value, operator="exact"):
    return filter_of("person", key, value, operator)


def node(name, **extra):
    if isinstance(name, tuple):   # ("action", id, its name)
        return {"kind": "ActionsNode", "id": name[1], "name": name[2], **extra}
    return {"kind": "EventsNode", "event": name, "name": name or "All events", **extra}


def query(kind, *series, start=START, end=END, **fields):
    made = [one if isinstance(one, dict) else node(one) for one in series]
    return {"kind": kind, "dateRange": {"date_from": start, "date_to": end}, **({"series": made} if made else {}), **fields}


def by(name, kind="event", **options):
    return {"breakdown": name, "breakdown_type": kind, **options}


def wide(ids):
    """Each option at least once."""
    action = {name: ("action", number, f"{ids.ns}{name}") for name, number in ids.actions.items()}
    cohort = ids.cohorts
    steps = ("$pageview", "item viewed", "purchase")

    def trends(*series, interval="week", **fields):
        return query("TrendsQuery", *series, interval=interval, **fields)

    def shown(display, *series, **fields):
        return trends(*series, trendsFilter={"display": display}, **fields)

    def funnel(*series, **options):
        outer = {key: options.pop(key) for key in ("breakdownFilter", "interval", "aggregation_group_type_index", "compareFilter", "start", "end", "properties") if key in options}
        return query("FunnelsQuery", *series, funnelsFilter=options, **outer)

    def entity(name):
        if isinstance(name, tuple):
            return {"id": name[1], "name": name[2], "type": "actions", "kind": "ActionsNode"}
        return {"id": name, "name": name, "type": "events", "kind": "EventsNode"}

    def retention(first="$pageview", back="$pageview", period="Day", count=7, kind="retention_first_time", outer=(), **options):
        return query("RetentionQuery", retentionFilter={
            "period": period, "totalIntervals": count, "retentionType": kind, "targetEntity": entity(first), "returningEntity": entity(back), **options},
            **dict(outer))

    def paths(**options):
        outer = {key: options.pop(key) for key in ("start", "end", "properties") if key in options}
        return query("PathsQuery", pathsFilter={"edgeLimit": 1000, **options}, **outer)

    def lifecycle(*series, interval="day", **fields):
        return query("LifecycleQuery", *series, interval=interval, **fields)

    def sticky(*series, interval="day", options=None, **fields):
        return query("StickinessQuery", *series, interval=interval, stickinessFilter=options or {}, **fields)

    price = {"math_property": "price"}
    exclusion = {"kind": "EventsNode", "event": "$autocapture", "name": "$autocapture"}
    return {
        "trends actions": trends(action["docs"], action["buy"], action["expensive"], interval="day"),
        "trends action users": trends(node(action["docs"], math="dau"), node(action["expensive"], math="weekly_active"), interval="day"),
        "trends cohorts": trends("$pageview", breakdownFilter=by([cohort["payers"], cohort["ünïcode"]], "cohort")),
        "trends cohorts and all": trends("$pageview", "purchase", breakdownFilter=by(["all", cohort["payers"]], "cohort")),
        "trends cohort filter": trends("$pageview", properties=[{"key": "id", "type": "cohort", "value": cohort["beta or large"], "operator": "in"}]),
        "trends without cohort": trends("$pageview", properties=[{"key": "id", "type": "cohort", "value": cohort["payers"], "operator": "not_in"}]),
        "trends without tests": trends("$pageview", interval="day", filterTestAccounts=True),
        "trends group breakdown": trends("purchase", breakdownFilter=by("industry", "group", breakdown_group_type_index=0)),
        "trends session breakdown": trends("$pageview", breakdownFilter=by("$entry_utm_source", "session")),
        "trends session filter": trends("$pageview", properties=[filter_of("session", "$session_duration", 60, "gt")]),
        "trends group filter": trends("purchase", properties=[filter_of("group", "size", 500, "gt", group_type_index=0)]),
        "trends element filter": trends("$autocapture", properties=[filter_of("element", "text", ["Buy"])]),
        "trends expression filter": trends("$pageview", properties=[{"type": "hogql", "key": "properties.$browser = 'Chrome' AND toHour(timestamp) < 12", "value": None}]),
        "trends expression": trends(node("item viewed", math="hogql", math_hogql="round(sum(toFloat(properties.price)) / count(), 3)")),
        "trends boolean breakdown": trends("$pageview", breakdownFilter=by("beta", "person")),
        "trends number breakdown": trends("$pageview", breakdownFilter=by("mixed_number", breakdown_limit=20)),
        "trends list breakdown": trends("item viewed", breakdownFilter=by("mixed_text", breakdown_limit=30)),
        "trends mixed boolean breakdown": trends("item viewed", breakdownFilter=by("mixed_bool", breakdown_limit=30)),
        "trends mixed day breakdown": trends("item viewed", breakdownFilter=by("mixed_day", breakdown_limit=30)),
        "trends mixed sum": trends(*(node("item viewed", math=math, math_property="mixed_number") for math in ("sum", "avg", "min", "max"))),
        "trends mixed text sum": trends(node("item viewed", math="sum", math_property="mixed_text")),
        "trends person mixed breakdown": trends("$pageview", breakdownFilter=by("mixed_text", "person", breakdown_limit=30)),
        "trends clean paths": trends("$pageview", breakdownFilter=by("$pathname", breakdown_path_cleaning=True, breakdown_limit=30)),
        "trends normal urls": trends("$pageview", breakdownFilter=by("$current_url", breakdown_normalize_url=True, breakdown_limit=40)),
        "trends three breakdowns": trends("$pageview", breakdownFilter={"breakdowns": [
            {"property": "$browser", "type": "event"}, {"property": "plan", "type": "person"}, {"property": "$device_type", "type": "event"}], "breakdown_limit": 8}),
        "trends two bins": trends("item viewed", breakdownFilter=by("price", breakdown_histogram_bin_count=4)),
        "trends first matching": trends(node("$pageview", math="first_matching_event_for_user", properties=[event("$pathname", "/docs")]), interval="day"),
        "trends first purchase": trends(node("purchase", math="first_time_for_user"), interval="day", breakdownFilter=by("currency")),
        "trends first of groups": trends(node("purchase", math="first_time_for_group", math_group_type_index=0), interval="day"),
        "trends groups by day": trends(node("purchase", math="dau", math_group_type_index=0), interval="day"),
        "trends per group": trends(node("purchase", math="p90_count_per_actor", math_group_type_index=0)),
        "trends session numbers": trends(*(node("$pageview", math="sum", math_property=name, math_property_type="session_properties") for name in ("$pageview_count", "$num_uniq_urls"))),
        "trends quarter": trends("$pageview", interval="month", start="2026-10-20"),
        "trends weekdays": trends("$pageview", interval="day", dateRange={"date_from": START, "date_to": END, "daysOfWeek": [1, 2, 3]}),
        "trends minutes": trends("$pageview", interval="minute", start="2026-10-20T10:00:00", end="2026-10-20T12:00:00"),
        "trends compare month": trends("$pageview", interval="day", start="2026-10-26", end="2026-11-01", compareFilter={"compare": True, "compare_to": "-2w"}),
        "trends compare breakdown": trends("$pageview", interval="day", start="2026-10-26", end="2026-11-01", compareFilter={"compare": True}, breakdownFilter=by("$browser")),
        "trends formula nodes": trends("purchase", node("$pageview", math="dau"), breakdownFilter=by("$browser"), trendsFilter={"formulaNodes": [{"formula": "A / B"}, {"formula": "(A + 1) * 2 - B"}]}),
        "trends formula number": shown("BoldNumber", "purchase", "$pageview", compareFilter={"compare": True}, start="2026-10-26", end="2026-11-01"),
        "trends pie": shown("ActionsPie", "$pageview", "purchase"),
        "trends pie breakdown": shown("ActionsPie", "$pageview", breakdownFilter=by("$pathname", breakdown_limit=4)),
        "trends table": shown("ActionsTable", node("$pageview", math="dau"), "purchase", breakdownFilter=by("country", "person")),
        "trends map": shown("WorldMap", node("$pageview", math="dau"), breakdownFilter=by("$geoip_country_code")),
        "trends metric": shown("Metric", node("$pageview", math="dau"), interval="day", start="2026-10-26", end="2026-11-01"),
        "trends slope": shown("SlopeGraph", "$pageview", breakdownFilter=by("$browser")),
        "trends cumulative users": shown("ActionsLineGraphCumulative", node("$pageview", math="dau"), interval="day", breakdownFilter=by("$browser")),
        "trends all events": trends(None, interval="day"),
        **{f"trends active total {math}": shown("BoldNumber", node("$pageview", math=math)) for math in ("weekly_active", "monthly_active", "unique_session")},
        "box plot": shown("BoxPlot", node("item viewed", math="total", **price), interval="week"),
        "box plot breakdown": shown("BoxPlot", node("item viewed", math="total", **price), node("purchase", math="total", math_property="amount"), interval="day"),
        "calendar": query("CalendarHeatmapQuery", "$pageview"),
        "calendar users": query("CalendarHeatmapQuery", node("$pageview", math="dau")),
        "currency of the event": trends(node("purchase", math="sum", math_property="amount", math_property_revenue_currency={"property": "currency"})),
        "currency always": trends(node("purchase", math="sum", math_property="amount", math_property_revenue_currency={"static": "JPY"}), interval="day"),

        **{f"funnel {kind} by browser": funnel(*steps, breakdownFilter=by("$browser"), breakdownAttributionType=kind)
           for kind in ("first_touch", "last_touch", "all_events")},
        **{f"funnel step {step} by path": funnel(*steps, breakdownFilter=by("$pathname"), breakdownAttributionType="step", breakdownAttributionValue=step) for step in range(3)},
        "funnel by two": funnel(*steps, breakdownFilter=by(["$browser", "$device_type"])),
        "funnel by cohort": funnel(*steps, breakdownFilter=by([cohort["payers"], cohort["no ratio"]], "cohort")),
        "funnel by group": funnel(*steps, breakdownFilter=by("industry", "group", breakdown_group_type_index=0)),
        "funnel of groups": funnel("$feature_flag_called", "purchase", aggregation_group_type_index=0),
        "funnel of sessions": funnel(*steps, funnelAggregateByHogQL="properties.$session_id"),
        "funnel actions": funnel(action["docs"], action["buy"], action["expensive"]),
        "funnel strict three": funnel("$pageview", "$pageview", "item viewed", funnelOrderType="strict"),
        "funnel unordered breakdown": funnel(*steps, funnelOrderType="unordered", breakdownFilter=by("$browser")),
        "funnel optional": funnel("$pageview", node("item viewed", optionalInFunnel=True), "purchase"),
        "funnel exclusions": funnel(*steps, exclusions=[{**exclusion, "funnelFromStep": 0, "funnelToStep": 1}, {**exclusion, "event": "$screen", "funnelFromStep": 1, "funnelToStep": 2}]),
        "funnel exclusion late": funnel(*steps, exclusions=[{**exclusion, "event": "$pageleave", "funnelFromStep": 1, "funnelToStep": 2}]),
        "funnel over time weekly": funnel("$pageview", "purchase", funnelVizType="trends", interval="week", funnelWindowInterval=3, funnelWindowIntervalUnit="day"),
        "funnel over time breakdown": funnel("$pageview", "purchase", funnelVizType="trends", interval="day", breakdownFilter=by("$browser")),
        "funnel over time unordered": funnel("$pageview", "purchase", funnelVizType="trends", interval="day", funnelOrderType="unordered"),
        "funnel over time steps": funnel(*steps, funnelVizType="trends", interval="day", funnelFromStep=1, funnelToStep=2),
        "funnel times in bins": funnel(*steps, funnelVizType="time_to_convert", binCount=7, funnelFromStep=0, funnelToStep=2),
        "funnel first time": funnel(node("$pageview", math="first_time_for_user"), "purchase"),
        "funnel first with filters": funnel(node("$pageview", math="first_time_for_user_with_filters", properties=[event("$browser", "Chrome")]), "purchase"),
        "funnel compare": funnel(*steps, start="2026-10-26", end="2026-11-01", compareFilter={"compare": True}),
        "funnel step filters": funnel(node("$pageview", properties=[event("$pathname", "/docs", "icontains")]), node("purchase", properties=[event("amount", 10_000, "gt")])),

        **{f"retention {kind} {mode}": retention(kind=f"retention_{kind}", **options) for kind in ("first_time", "recurring", "first_ever_occurrence")
           for mode, options in (("plain", {}), ("cumulative", {"cumulative": True}), ("24 hours", {"timeWindowMode": "24_hour_windows"}))},
        "retention twice": retention(minimumOccurrences=2),
        "retention brackets": retention(count=4, retentionCustomBrackets=[1, 3, 7]),
        "retention hours": retention(period="Hour", count=12, outer={"start": "2026-10-20", "end": "2026-10-20"}),
        "retention weeks recurring": retention(period="Week", count=4, kind="retention_recurring"),
        "retention by browser": retention(outer={"breakdownFilter": {"breakdowns": [{"property": "$browser", "type": "event"}]}}),
        # Who never starts must not decide which browsers become "Other".
        **{f"retention limit {name}": retention("$rageclick", kind="retention_recurring", outer={
            "dateRange": {"date_from": "2026-10-13", "date_to": "2026-11-02"},
            "breakdownFilter": {"breakdowns": [{"property": "$browser", "type": "event"}], "breakdown_limit": limit}}, **options)
           for name, limit, options in (("24 hours", 2, {"timeWindowMode": "24_hour_windows"}), ("24 hours all", 25, {"timeWindowMode": "24_hour_windows"}), ("days", 2, {}))},
        "retention by plan": retention(period="Week", count=4, outer={"breakdownFilter": {"breakdowns": [{"property": "plan", "type": "person"}]}}),
        "retention by cohort": retention(outer={"breakdownFilter": {"breakdowns": [{"property": cohort["payers"], "type": "cohort"}]}}),
        "retention of groups": retention("$feature_flag_called", "purchase", outer={"aggregation_group_type_index": 0}),
        "retention actions": retention(action["docs"], action["expensive"]),
        "retention sum": retention("$pageview", "purchase", aggregationType="sum", aggregationProperty="amount"),
        "retention average": retention("$pageview", "purchase", aggregationType="avg", aggregationProperty="amount", kind="retention_recurring"),

        "paths all": paths(),
        "paths screens": paths(includeEventTypes=["$screen"]),
        "paths custom": paths(includeEventTypes=["custom_event"], stepLimit=3),
        "paths pages and custom": paths(includeEventTypes=["$pageview", "custom_event"], excludeEvents=["purchase"]),
        "paths groups": paths(includeEventTypes=["$pageview"], pathGroupings=["*/items/*", "*/docs*"]),
        "paths clean": paths(includeEventTypes=["$pageview"], pathReplacements=True),
        "paths own cleaning": paths(includeEventTypes=["$pageview"], localPathCleaningFilters=[{"regex": r"\/docs.*", "alias": "/help"}]),
        "paths both cleanings": paths(includeEventTypes=["$pageview"], pathReplacements=True, localPathCleaningFilters=[{"regex": r"\/docs.*", "alias": "/help"}]),
        "paths start": paths(includeEventTypes=["$pageview"], startPoint=f"{BASE}/docs", stripQueryString=True),
        "paths end": paths(includeEventTypes=["$pageview"], endPoint=f"{BASE}/pricing", stripQueryString=True),
        "paths start and end": paths(includeEventTypes=["$pageview"], startPoint=f"{BASE}/docs", endPoint=f"{BASE}/app", stripQueryString=True, stepLimit=6),
        "paths heavy": paths(minEdgeWeight=3, maxEdgeWeight=20),
        "paths expression": paths(includeEventTypes=["hogql"], pathsHogQLExpression="concat(event, ' ', properties.$browser)"),

        "lifecycle groups": lifecycle("purchase", interval="week", aggregation_group_type_index=0),
        "lifecycle hours": lifecycle("$pageview", interval="hour", start="2026-10-20", end="2026-10-21"),
        "lifecycle month": lifecycle("$pageview", interval="month"),
        "lifecycle action": lifecycle(action["docs"]),
        "lifecycle filters": lifecycle(node("$pageview", properties=[event("$browser", ["Chrome", "Safari"])]), properties=[person("plan", ["pro"])]),
        "stickiness groups": sticky(node("purchase", math="unique_group", math_group_type_index=0)),
        "stickiness action": sticky(action["docs"], "purchase"),
        "stickiness compare": sticky("$pageview", start="2026-10-26", end="2026-11-01", compareFilter={"compare": True}),
        "stickiness two days": sticky("$pageview", intervalCount=2),
        "stickiness expression": sticky(node("$pageview", math="hogql", math_hogql="properties.$session_id"), interval="hour", start="2026-10-20", end="2026-10-21"),
        "stickiness exactly": sticky("$pageview", options={"stickinessCriteria": {"operator": "exact", "value": 2}}),
        "stickiness at most": sticky("$pageview", options={"stickinessCriteria": {"operator": "lte", "value": 3}, "computedAs": "cumulative"}),
    }


BREAKDOWNS = (
    "Page", "InitialPage", "ExitPage", "ExitClick", "PreviousPage", "ScreenName", "InitialChannelType", "InitialReferringDomain", "InitialReferringURL",
    "InitialUTMSource", "InitialUTMCampaign", "InitialUTMMedium", "InitialUTMTerm", "InitialUTMContent", "InitialUTMSourceMediumCampaign",
    "FirstPageviewChannelType", "FirstPageviewReferringDomain", "FirstPageviewUTMSource", "Browser", "OS", "Viewport", "DeviceType", "Country",
    "Timezone", "Language", "FrustrationMetrics")


def web(ids):
    def ask(kind, start=START, end=END, **fields):
        return {"kind": kind, "dateRange": {"date_from": start, "date_to": end}, "properties": [], **fields}

    def stats(name, **fields):
        return ask("WebStatsTableQuery", breakdownBy=name, limit=500, **fields)

    chrome = [event("$browser", "Chrome")]
    bought = {"customEventName": "purchase"}
    last_week = {"start": "2026-10-26", "end": "2026-11-01"}
    return {
        "overview": ask("WebOverviewQuery"),
        "overview compare": ask("WebOverviewQuery", **last_week, compareFilter={"compare": True}),
        "overview goal": ask("WebOverviewQuery", conversionGoal=bought),
        "overview action goal": ask("WebOverviewQuery", conversionGoal={"actionId": ids.actions["buy"]}),
        "overview filters": ask("WebOverviewQuery", properties=[*chrome, person("plan", ["pro"])]),
        "overview page": ask("WebOverviewQuery", properties=[event("$pathname", "/docs")]),
        "overview session": ask("WebOverviewQuery", properties=[filter_of("session", "$channel_type", ["Direct"])]),
        "overview without tests": ask("WebOverviewQuery", filterTestAccounts=True),
        **{f"stats {name}": stats(name) for name in BREAKDOWNS},
        **{f"stats {name} bounce": stats(name, includeBounceRate=True) for name in ("Page", "InitialPage", "Browser")},
        "stats Page scroll": stats("Page", includeBounceRate=True, includeScrollDepth=True),
        "stats Page time": stats("Page", includeAvgTimeOnPage=True),
        "stats Page host": stats("Page", includeHost=True),
        "stats Page clean": stats("Page", doPathCleaning=True, includeBounceRate=True),
        "stats Page filtered": stats("Page", properties=chrome),
        "stats compare": stats("DeviceType", **last_week, compareFilter={"compare": True}),
        "stats goal": stats("InitialChannelType", conversionGoal=bought),
        "stats Page goal": stats("Page", conversionGoal=bought),
        "stats action goal": stats("Browser", conversionGoal={"actionId": ids.actions["docs"]}),
        "goals": ask("WebGoalsQuery"),
        "goals compare": ask("WebGoalsQuery", **last_week, compareFilter={"compare": True}),
        "external clicks": ask("WebExternalClicksTableQuery", limit=100),
        "external clicks short": ask("WebExternalClicksTableQuery", limit=100, stripQueryParams=True),
        "vitals": ask("WebVitalsPathBreakdownQuery", percentile="p75", metric="LCP", thresholds=[2500, 4000]),
        "vitals clean": ask("WebVitalsPathBreakdownQuery", percentile="p90", metric="CLS", thresholds=[0.1, 0.25], doPathCleaning=True),
    }


def experiments(ns):
    """Name -> the fields of an experiment. All look at the same flag."""
    first = {"start_date": "2026-10-14T00:00:00Z", "end_date": "2026-11-05T00:00:00Z", "exposure_criteria": {}, "stats_config": {"method": "bayesian"},
             "excluded_variants": [], "only_count_matured_users": False}
    frequentist = {"method": "frequentist"}
    return {name: {**first, **own} for name, own in {
        "bayesian": {},
        "bayesian absolute": {"stats_config": {"method": "bayesian", "bayesian": {"ci_level": 0.9, "difference_type": "ABSOLUTE"}}},
        "frequentist": {"stats_config": frequentist},
        "frequentist absolute": {"stats_config": {**frequentist, "frequentist": {"alpha": 0.1, "difference_type": "ABSOLUTE"}}},
        "frequentist sequential": {"stats_config": {**frequentist, "frequentist": {"sequential_testing_enabled": True, "sequential_tuning_parameter": 5000}}},
        "first seen": {"exposure_criteria": {"multiple_variant_handling": "first_seen", "filterTestAccounts": True}, "stats_config": frequentist},
        "own exposure": {"exposure_criteria": {"exposure_config": {"kind": "ExperimentEventExposureConfig", "event": "$pageview", "properties": [event("$pathname", "/pricing")]}}},
        "less noise": {"stats_config": {**frequentist, "cuped": {"enabled": True, "lookback_days": 7}}},
        "matured": {"only_count_matured_users": True, "excluded_variants": ["third"], "stats_config": frequentist},
    }.items()}


def metrics(ids):
    def metric(kind, **fields):
        return {"kind": "ExperimentMetric", "metric_type": kind, **fields}

    def of(name, math="total", **extra):
        return node(name, math=math, **extra)

    amount = of("purchase", "sum", math_property="amount")
    days = {"conversion_window": 5, "conversion_window_unit": "day"}
    docs = ("action", ids.actions["docs"], f"{ids.ns}docs")
    return {
        "count": metric("mean", source=of("$pageview")),
        "sum": metric("mean", source=amount),
        "sum in window": metric("mean", source=amount, **days),
        "sum without outliers": metric("mean", source=amount, lower_bound_percentile=0.05, upper_bound_percentile=0.9, ignore_zeros=True),
        "average": metric("mean", source=of("item viewed", "avg", math_property="price")),
        "largest": metric("mean", source=of("item viewed", "max", math_property="price")),
        "sessions": metric("mean", source=of("$pageview", "unique_session")),
        "reached": metric("mean", source=of("$pageview"), threshold=3),
        "action": metric("mean", source=of(docs)),
        "less is better": metric("mean", source=of("$rageclick"), goal="decrease"),
        "mean by browser": metric("mean", source=of("$pageview"), breakdownFilter={"breakdowns": [{"property": "$browser", "type": "event"}]}),
        "bought": metric("funnel", series=[node("purchase")]),
        "steps": metric("funnel", series=[node("$pageview"), node("item viewed"), node("purchase")]),
        "steps in window": metric("funnel", series=[node("item viewed"), node("purchase")], **days),
        "steps in any order": metric("funnel", series=[node("item viewed"), node("purchase")], funnel_order_type="unordered"),
        "steps by browser": metric("funnel", series=[node("purchase")], breakdownFilter={"breakdowns": [{"property": "$browser", "type": "event"}]}),
        "amount per purchase": metric("ratio", numerator=amount, denominator=of("purchase")),
        "purchases per view": metric("ratio", numerator=of("purchase"), denominator=of("$pageview"), **days),
        "came back": metric("retention", start_event=node("$pageview"), completion_event=node("$pageview"), retention_window_start=1, retention_window_end=7,
                            retention_window_unit="day", start_handling="first_seen"),
        "came back late": metric("retention", start_event=node("$pageview"), completion_event=node("purchase"), retention_window_start=0, retention_window_end=5,
                                 retention_window_unit="day", start_handling="last_seen"),
    }


class Dice:
    """Random insights. The same seed gives the same ones, on both sides."""

    def __init__(self, seed, ids):
        self.rng, self.ids = random.Random(seed), ids

    def maybe(self, chance):
        return self.rng.random() < chance

    def one(self, *choices):
        return self.rng.choice(choices)

    def name(self):
        if self.maybe(0.15):
            name = self.one(*self.ids.actions)
            return ("action", self.ids.actions[name], f"{self.ids.ns}{name}")
        return self.one("$pageview", "$pageview", "purchase", "item viewed", "$autocapture", "$screen")

    def filter(self):
        one = self.one
        return self.rng.choice([
            lambda: event("$browser", one(["Chrome"], ["Chrome", "Safari"], []), one("exact", "is_not")),
            lambda: event("$pathname", one("/docs", "app", "É", "/items/3"), one("icontains", "not_icontains")),
            lambda: event("$pathname", one("^/docs", r"\d$", "a|b"), one("regex", "not_regex")),
            lambda: event("price", one(100, 500.5, "250"), one("gt", "gte", "lt", "lte")),
            lambda: event("mixed_number", one(1, "1", 2.5, ["1", "007"]), one("exact", "is_not")),
            lambda: event("mixed_number", one(0, 1, "2"), one("gt", "lt")),
            lambda: event("mixed_text", one(["1"], ["true"], ["abc", ""], ["null"]), one("exact", "is_not")),
            lambda: event("mixed_bool", one(["true"], ["false"], [True]), one("exact", "is_not")),
            lambda: event(one("mixed_text", "mixed_number", "utm_source", "currency"), one("is_set", "is_not_set"), one("is_set", "is_not_set")),
            lambda: event("mixed_day", "2026-10-21", one("is_date_before", "is_date_after")),
            lambda: person("plan", one(["pro"], ["free", "pro"]), one("exact", "is_not")),
            lambda: person("seats", one(50, 120), one("gt", "lt")),
            lambda: person("beta", one(["true"], ["false"]), one("exact", "is_not")),
            lambda: person("bio", one("ü", "🦔", "b>"), one("icontains", "not_icontains")),
            lambda: person(one("ratio", "vip", "mixed_text"), one("is_set", "is_not_set"), one("is_set", "is_not_set")),
            lambda: {"key": "id", "type": "cohort", "value": self.ids.cohorts[one("payers", "beta or large", "ünïcode", "no ratio")], "operator": one("in", "not_in")},
            lambda: filter_of("session", "$session_duration", one(10, 100), one("gt", "lt")),
            lambda: filter_of("session", "$entry_utm_source", one(["google"], ["newsletter"]), one("exact", "is_not")),
            lambda: {"type": "hogql", "key": one("toHour(timestamp) >= 12", "properties.price > 300", "person.properties.country = 'DE' OR event = 'purchase'"), "value": None},
        ])()

    def filters(self, chance=0.3):
        """A list, or groups with AND and OR."""
        if not self.maybe(chance):
            return []
        if self.maybe(0.3):
            return {"type": self.one("AND", "OR"), "values": [
                {"type": self.one("AND", "OR"), "values": [self.filter() for _ in range(self.rng.randrange(1, 3))]} for _ in range(self.rng.randrange(1, 3))]}
        return [self.filter() for _ in range(self.rng.randrange(1, 3))]

    def node(self, **extra):
        own = self.filters(0.2)
        return node(self.name(), **({"properties": own} if isinstance(own, list) and own else {}), **extra)

    def dates(self, longest=28):
        first = self.rng.randrange(21)
        last = min(28, first + self.rng.randrange(longest))
        day = lambda number: f"2026-10-{12 + number:02}" if number < 20 else f"2026-11-{number - 19:02}"
        if self.maybe(0.1):
            return {"date_from": f"{day(first)}T{self.rng.randrange(24):02}:30:00", "date_to": f"{day(last)}T23:15:00", "explicitDate": True}
        return {"date_from": day(first), "date_to": day(last)}

    def time(self, *intervals):
        interval = self.one(*intervals)
        return {"interval": interval, "dateRange": self.dates(4 if interval == "hour" else 28)}

    def shared(self):
        return {"properties": self.filters(), **({"filterTestAccounts": True} if self.maybe(0.1) else {})}

    def breakdown(self, cohorts=True):
        limit = {"breakdown_limit": self.rng.randrange(1, 12)} if self.maybe(0.5) else {}
        hide = {"breakdown_hide_other_aggregation": True} if self.maybe(0.2) else {}
        kinds = [
            lambda: by(self.one("$browser", "$pathname", "currency", "mixed_text", "mixed_bool", "mixed_number", "$device_type"), **limit, **hide),
            lambda: by(self.one("plan", "country", "beta", "seats", "bio"), "person", **limit, **hide),
            lambda: by(self.one("$entry_pathname", "$entry_utm_medium", "$is_bounce"), "session", **limit, **hide),
            lambda: by(self.one("toHour(timestamp)", "concat(properties.$browser, '-', event)"), "hogql", **limit, **hide),
            lambda: by(self.one("industry", "name"), "group", breakdown_group_type_index=0, **limit, **hide),
        ]
        if cohorts:
            kinds.append(lambda: by([self.ids.cohorts["payers"], self.ids.cohorts["beta or large"]], "cohort"))
            kinds.append(lambda: {"breakdowns": [{"property": "$browser", "type": "event"}, {"property": self.one("plan", "country"), "type": "person"}], **limit, **hide})
        return {"breakdownFilter": self.rng.choice(kinds)()}

    def trends(self):
        def measured():
            pick = self.rng.random()
            if pick < 0.35:
                return self.node(math="total")
            if pick < 0.7:
                return self.node(math=self.one("dau", "dau", "weekly_active", "monthly_active", "unique_session", "first_time_for_user", "avg_count_per_actor", "max_count_per_actor"))
            if pick < 0.9:
                return self.node(math=self.one("sum", "avg", "min", "max", "median", "p90"), math_property=self.one("price", "amount", "mixed_number"))
            return self.node(math="unique_group", math_group_type_index=0)

        series = [measured() for _ in range(self.one(1, 1, 1, 2, 2, 3))]
        options = {}
        if self.maybe(0.4):
            options["display"] = self.one("ActionsLineGraphCumulative", "BoldNumber", "ActionsPie", "ActionsBarValue", "ActionsTable", "ActionsBar")
        if self.maybe(0.25):
            options["formula"] = self.one("A * 2", "A / 3 + 1") if len(series) == 1 else self.one("A / B", "A + B * 2", "(A - B) / (A + B)")
        if self.maybe(0.1):
            options["smoothingIntervals"] = self.one(3, 7)
        time = self.time("hour", "day", "day", "week", "month")
        return {"kind": "TrendsQuery", "series": series, "trendsFilter": options, **time, **self.shared(), **(self.breakdown() if self.maybe(0.4) else {}),
                **({"compareFilter": {"compare": True, **({"compare_to": self.one("-1w", "-1m", "-3d")} if self.maybe(0.4) else {})}} if self.maybe(0.2) else {})}

    def funnels(self):
        series = [self.node() for _ in range(self.one(2, 2, 3, 3, 4))]
        size, unit = self.one((30, "second"), (5, "minute"), (6, "hour"), (2, "day"), (14, "day"), (1, "week"))
        order = self.one("ordered", "ordered", "ordered", "strict", "unordered")
        options = {"funnelOrderType": order, "funnelWindowInterval": size, "funnelWindowIntervalUnit": unit,
                   "funnelVizType": self.one("steps", "steps", "steps", "trends", "time_to_convert")}
        extra = {}
        if options["funnelVizType"] != "time_to_convert" and self.maybe(0.4):
            extra = self.breakdown(cohorts=False)
            attribution = self.one("first_touch", "last_touch", "all_events", "step")
            if order == "unordered" and attribution == "all_events":
                attribution = "first_touch"
            options["breakdownAttributionType"] = attribution
            if attribution == "step":
                options["breakdownAttributionValue"] = self.rng.randrange(len(series))
        if order != "unordered" and self.maybe(0.25):
            low = self.rng.randrange(len(series) - 1)
            options["exclusions"] = [{"kind": "EventsNode", "event": "$pageleave", "name": "$pageleave", "funnelFromStep": low, "funnelToStep": self.rng.randrange(low + 1, len(series))}]
        if self.maybe(0.1):
            options["funnelAggregateByHogQL"] = "properties.$session_id"
        elif self.maybe(0.1):
            extra["aggregation_group_type_index"] = 0
        return {"kind": "FunnelsQuery", "series": series, "funnelsFilter": options, **extra, **self.time("day", "week"), **self.shared()}

    def retention(self):
        def entity():
            name = self.name()
            made = {"id": name[1], "name": name[2], "type": "actions", "kind": "ActionsNode"} if isinstance(name, tuple) else {"id": name, "name": name, "type": "events", "kind": "EventsNode"}
            return {**made, **({"properties": [self.filter()]} if self.maybe(0.2) else {})}

        period = self.one("Day", "Day", "Day", "Week", "Month", "Hour")
        options = {"period": period, "totalIntervals": self.rng.randrange(2, 10), "targetEntity": entity(), "returningEntity": entity(),
                   "retentionType": self.one("retention_first_time", "retention_recurring", "retention_first_ever_occurrence")}
        if self.maybe(0.2):
            options["cumulative"] = True
        if self.maybe(0.2):
            options["timeWindowMode"] = "24_hour_windows"
        if self.maybe(0.15):
            options["minimumOccurrences"] = 2
        if self.maybe(0.15):
            options["retentionCustomBrackets"] = [1, 2, 4]
        if self.maybe(0.15):
            options.update(aggregationType=self.one("sum", "avg"), aggregationProperty=self.one("price", "amount"))
        extra = {}
        if self.maybe(0.25):
            extra["breakdownFilter"] = {"breakdowns": [{"property": self.one("$browser", "$device_type"), "type": "event"} if self.maybe(0.5) else {"property": self.one("plan", "country"), "type": "person"}]}
        elif self.maybe(0.1):
            extra["aggregation_group_type_index"] = 0
        return {"kind": "RetentionQuery", "retentionFilter": options, "dateRange": self.dates(3 if period == "Hour" else 28), **extra, **self.shared()}

    def paths(self):
        kinds = self.one(["$pageview"], ["$pageview"], ["$screen"], ["custom_event"], ["$pageview", "custom_event"], ["$pageview", "$screen"], [])
        options = {"includeEventTypes": kinds, "edgeLimit": 1000, "stepLimit": self.rng.randrange(2, 9)}
        for name, chance, value in (
                ("pathReplacements", 0.3, True), ("stripQueryString", 0.5, True), ("minEdgeWeight", 0.15, 2), ("excludeEvents", 0.2, [self.one("purchase", f"{BASE}/docs", "$pageleave")]),
                ("pathGroupings", 0.25, self.one(["*/items/*"], ["*docs*", "*app*"], [f"{BASE}/*"])),
                ("localPathCleaningFilters", 0.2, [{"regex": r"\/items\/\d+\/?", "alias": "/thing"}])):
            if self.maybe(chance):
                options[name] = value
        if self.maybe(0.25):
            options["startPoint"] = self.one(f"{BASE}/docs", f"{BASE}/", "purchase", "Home")
        if self.maybe(0.2):
            options["endPoint"] = self.one(f"{BASE}/pricing", f"{BASE}/app", "purchase", "Cart")
        return {"kind": "PathsQuery", "pathsFilter": options, "dateRange": self.dates(), **self.shared()}

    def lifecycle(self):
        return {"kind": "LifecycleQuery", "series": [self.node()], **self.time("hour", "day", "day", "week", "month"), **self.shared(),
                **({"aggregation_group_type_index": 0} if self.maybe(0.1) else {})}

    def stickiness(self):
        def counted():
            pick = self.rng.random()
            if pick < 0.7:
                return self.node()
            return self.node(math="unique_group", math_group_type_index=0) if pick < 0.85 else self.node(math="dau")

        options = {}
        if self.maybe(0.3):
            options["computedAs"] = "cumulative"
        if self.maybe(0.3):
            options["stickinessCriteria"] = {"operator": self.one("gte", "lte", "exact"), "value": self.rng.randrange(1, 4)}
        return {"kind": "StickinessQuery", "series": [counted() for _ in range(self.one(1, 1, 2))], "stickinessFilter": options, **self.time("hour", "day", "day", "week"),
                **self.shared(), **({"compareFilter": {"compare": True}} if self.maybe(0.2) else {}), **({"intervalCount": 2} if self.maybe(0.15) else {})}


KINDS = ("trends", "funnels", "retention", "paths", "lifecycle", "stickiness")


def dice(setting, ids):
    """The random insights that are asked with this setting of the project."""
    return {f"{setting} {kind} {number:02}": getattr(Dice(f"{setting}:{kind}:{number}", ids), kind)() for kind in KINDS for number in range(RANDOM)}


# Some are asked again with each setting, because the days are others.
AGAIN = ("trends actions", "trends minutes", "trends compare month", "trends cumulative users", "trends cohorts", "calendar", "box plot", "funnel over time weekly",
         "retention first_time plain", "retention first_time 24 hours", "retention weeks recurring", "lifecycle hours", "lifecycle groups", "lifecycle month",
         "stickiness compare", "stickiness two days")


def names(section):
    if section == "random":
        return {name for setting in SETTINGS for name in dice(setting, NO_IDS)}
    if section == "wide":
        return {*wide(NO_IDS), *(f"{setting}: {name}" for setting in SETTINGS if setting != "utc" for name in AGAIN)}
    if section == "web":
        return {f"{setting}: {name}" for setting in ("utc", "berlin monday") for name in web(NO_IDS)}
    if section == "experiments":
        return {f"{name}: {metric}" for name in experiments("x~") for metric in metrics(NO_IDS)}
    raise ValueError(section)


def questions():
    """Everything, for the fingerprints."""
    return {
        "random": {setting: dice(setting, NO_IDS) for setting in SETTINGS},
        "wide": (SETTINGS, AGAIN, TEAM, actions("x~"), wide(NO_IDS)),
        "people": (AGAIN, wide(NO_IDS), {setting: dice(setting, NO_IDS) for setting in SETTINGS}),
        "web": (TEAM, web(NO_IDS)),
        "experiments": (FLAG, experiments("x~"), metrics(NO_IDS)),
    }


if __name__ == "__main__":   # shows questions: python3 wide.py "utc trends 45" "funnel by group"
    import json
    import sys

    named = Ids("u~", {name: f"cohort {name}" for name in NO_IDS.cohorts}, {name: f"action {name}" for name in NO_IDS.actions})
    asked = {**wide(named), **web(named), **{name: query for setting in SETTINGS for name, query in dice(setting, named).items()}}
    for name in sys.argv[1:]:
        print(name, json.dumps(asked[name], ensure_ascii=False, indent=1))
