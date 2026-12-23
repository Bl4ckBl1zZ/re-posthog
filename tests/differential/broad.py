"""Collects the answers to the questions of wide.py. Several settings of the project
are tried, so all of these sections are read in one pass and then given out.
"""

import collections
import concurrent.futures
import functools
import os
import re
import time

import wide
from mixed import FLAG, VARIANTS

BROAD = ("wide", "random", "people", "web", "experiments")
AT_ONCE = 4
BLOCK = 50   # questions that a stop can cost
# Addresses inside of one installation, and what only its web app needs.
NOISE = {"action", "filter", "persons_urls", "people_url", "people", "url", "converted_people_url", "dropped_people_url", "action_id",
         "link", "step_sessions", "clickhouse_sql", "hogql"}
MORE = ("boxplot_data", "columns", "samplingRate", "resolved_date_range", "resolved_compare_date_range")


def without_noise(value):
    if isinstance(value, dict):
        kept = {key: without_noise(inner) for key, inner in value.items() if key not in NOISE}
        action = value.get("action")
        if isinstance(action, dict) and "order" in action:
            kept.setdefault("order", action["order"])
        return kept
    return [without_noise(inner) for inner in value] if isinstance(value, list) else value


def without_none(value):
    if isinstance(value, dict):
        return {key: without_none(inner) for key, inner in value.items() if inner is not None}
    return [without_none(inner) for inner in value] if isinstance(value, list) else value


def in_order(kind, results):
    """Rows of which only the numbers have an order, in an order of their own."""
    if kind == "PathsQuery":
        return sorted(results, key=lambda row: (row["source"], row["target"]))
    if kind.startswith("Web") and isinstance(results, list) and results and isinstance(results[0], list):
        return sorted(results, key=lambda row: str(row[0]))
    return results


def largest(values):
    return max(range(len(values)), key=lambda index: abs(values[index] or 0)) if values else None


def point_of(query, results):
    """The data point with the most people: how to ask for them, or None."""
    kind, source = query["kind"], {"kind": "InsightActorsQuery", "source": query}
    if not results:
        return None
    if kind == "TrendsQuery":
        options = query.get("trendsFilter", {})
        if options.get("display") in ("BoxPlot", "CalendarHeatmap", "SlopeGraph", "Metric") or options.get("formula") or options.get("formulaNodes"):
            return None
        size = lambda row: abs(row.get("aggregated_value") or max(map(abs, row.get("data") or [0]), default=0))
        row = results[largest([size(row) for row in results])]
        if not size(row):
            return None
        order = row.get("order") if row.get("order") is not None else (row.get("action") or {}).get("order", 0)
        days = row.get("days")
        if row.get("compare_label") == "previous":
            # The API wants the day of the current line, and goes back from there itself.
            days = next((other["days"] for other in results if other.get("compare_label") == "current"), days)
        place = largest(row["data"]) if row.get("data") else None
        if place is not None and place >= len(days):
            return None
        return {**source, "series": order, **({"day": days[place]} if place is not None else {}),
                **({"breakdown": row["breakdown_value"]} if "breakdown_value" in row else {}),
                **({"compare": row["compare_label"]} if row.get("compare_label") else {})}
    if kind == "FunnelsQuery":
        shape = query["funnelsFilter"].get("funnelVizType", "steps")
        actors = {"kind": "FunnelsActorsQuery", "source": query}
        if shape == "steps":
            steps = results[0] if isinstance(results[0], list) else results
            chosen = {"funnelStepBreakdown": steps[0]["breakdown_value"]} if isinstance(results[0], list) and "breakdown_value" in steps[0] else {}
            # Who did not come further, if there is someone.
            for step in range(1, len(steps)):
                if steps[step - 1]["count"] > steps[step]["count"]:
                    return {**actors, "funnelStep": -(step + 1), **chosen}
            return {**actors, "funnelStep": 1, **chosen}
        if shape == "trends":
            row = results[0]
            place = largest(row["data"])
            if place is None or not row["data"][place]:
                return None
            day = str(row["days"][place]).replace("T", " ")[:19]
            return {**actors, "funnelTrendsDropOff": False, "funnelTrendsEntrancePeriodStart": day if " " in day else f"{day} 00:00:00",
                    **({"funnelStepBreakdown": row["breakdown_value"]} if "breakdown_value" in row else {})}
        return None
    if kind == "RetentionQuery":
        place = largest([row["values"][0]["count"] if row["values"] else 0 for row in results])
        if not results[place]["values"] or not results[place]["values"][0]["count"]:
            return None
        row = results[place]
        return {**source, "interval": [other for other in results if other.get("breakdown_value") == row.get("breakdown_value")].index(row),
                **({"breakdown": row["breakdown_value"]} if row.get("breakdown_value") is not None else {})}
    if kind == "LifecycleQuery":
        row = results[largest([max(map(abs, row["data"]), default=0) for row in results])]
        place = largest(row["data"])
        return None if place is None or not row["data"][place] else {**source, "day": row["days"][place], "status": row["status"]}
    if kind == "StickinessQuery":
        row = results[0]
        place = largest(row["data"])
        if place is None or not row["data"][place]:
            return None
        order = row.get("order") if row.get("order") is not None else (row.get("action") or {}).get("order", 0)
        return {**source, "kind": "StickinessActorsQuery", "day": row["days"][place], "series": order,
                **({"compare": row["compare_label"]} if row.get("compare_label") else {})}
    if kind == "PathsQuery":
        row = max(results, key=lambda row: (row["value"], row["source"], row["target"]))
        return {**source, "source": {**query, "pathsFilter": {**query["pathsFilter"], "pathStartKey": row["source"], "pathEndKey": row["target"]}}}
    return None


class Broad:
    def __init__(self, run, people):
        self.run, self.side, self.ns = run, run.side, run.ns
        self.only = set(filter(None, os.environ.get("QUESTIONS", "").split("|")))   # instead of all wide, random and web ones
        self.names = collections.defaultdict(list)
        for distinct_id, person_id in people.items():
            self.names[person_id].append(distinct_id)

    # What the questions need

    @functools.cached_property
    def ids(self):
        made = self.run.parts.get("actions", lambda: {
            name: self.make("/actions/", "name", f"{self.ns}{name}", steps=steps) for name, steps in wide.actions(self.ns).items()})
        # Always in the same order: the random questions choose by position.
        cohorts = self.run.cohort_ids
        return wide.Ids(self.ns, {name: cohorts[name] for name in wide.NO_IDS.cohorts}, {name: made[name] for name in wide.NO_IDS.actions})

    @functools.cached_property
    def without_profile(self):
        """Person ids that only events have. They depend on the project."""
        return dict(self.side.rows("SELECT toString(person_id) AS id, min(distinct_id) FROM events"
                                   f" WHERE properties.run = '{self.ns}' GROUP BY id LIMIT 50000"))

    def make(self, path, field, value, **fields):
        """The id of a new object, or of the one that a stopped recording made."""
        try:
            return self.side.api("POST", path, {field: value, **fields})["id"]
        except RuntimeError:
            if self.run.parts.folder:
                for found in self.side.api("GET", f"{path}?limit=500")["results"]:
                    if found[field] == value:
                        return found["id"]
            raise

    def prepare(self):
        """All that has to exist before the questions."""
        if self.ids and "experiments" in self.run.sections:
            try:
                self.experiment_ids
            except RuntimeError as error:   # the section shows it too
                self.run.log(f"  no experiments: {error}")

    def named(self, query, value):
        """Cohorts by name, their numbers differ."""
        if "cohort" not in str(query.get("breakdownFilter")):
            return value
        names = {str(number): f"cohort {name}" for name, number in self.ids.cohorts.items()}

        def rename(inner, is_value=False):
            if isinstance(inner, dict):
                return {key: rename(one, key in ("breakdown", "breakdown_value", "funnelStepBreakdown")) for key, one in inner.items()}
            if isinstance(inner, list):
                return [rename(one, is_value) for one in inner]
            return names.get(str(inner), inner) if is_value else inner

        return rename(value)

    def ask(self, query):
        """An answer, or that there is none: a random question may have no answer."""
        try:
            return self.side.query(query, tries=2)
        except RuntimeError as error:
            self.side.check()
            return {"refused": re.sub(r"^\w+ \S+ ", "", str(error))[:300]}

    def answer(self, query, with_people):
        found = self.ask(query)
        if "refused" in found:
            return {"refused": found["refused"]}, None
        results = found["results"] if "results" in found else None
        rows = without_noise(self.named(query, in_order(query["kind"], results)))
        kept = {name: without_noise(found[name]) for name in MORE if found.get(name) is not None}
        try:
            point = point_of(query, results) if with_people else None
        except (KeyError, TypeError, IndexError, AttributeError) as error:
            point = {"error": f"no data point: {type(error).__name__} {error}"}
        return {"rows": rows, "has_more": found.get("hasMore"), **kept}, point

    def behind(self, point):
        if point.keys() == {"error"}:
            return point
        query = point["source"]
        shown = {key: value for key, value in point.items() if key != "source"}
        if query["kind"] == "PathsQuery":
            shown.update({key: query["pathsFilter"][key] for key in ("pathStartKey", "pathEndKey")})
        shown = self.named(query, {**shown, "breakdownFilter": query.get("breakdownFilter")})
        shown.pop("breakdownFilter", None)
        found = self.ask({"kind": "ActorsQuery", "source": point, "select": ["actor"], "limit": 1000})
        if "refused" in found:
            return {"refused": found["refused"]}
        who = []
        for actor, *_ in found["results"]:
            # PostHog's sessions have no `id`.
            number = str(actor.get("id") or actor.get("session_id") if isinstance(actor, dict) else actor)
            names = self.names.get(number)
            who.append(min(names) if names else self.run.traffic.sessions.get(number) or self.without_profile.get(number, number))
        return {"point": shown, "people": sorted(who), "has_more": found.get("hasMore")}

    # Everything

    def all(self, label, questions, with_people=lambda name: False):
        """name -> answer, and name -> people, saved in blocks."""
        if self.only:
            questions, label = {name: query for name, query in questions.items() if name in self.only}, f"only {label}"
        names, answers, people = list(questions), {}, {}
        for start in range(0, len(names), BLOCK):
            block = {name: questions[name] for name in names[start:start + BLOCK]}
            found = self.run.parts.get(f"{label} {start // BLOCK:02}", lambda block=block: self.block(block, with_people))
            answers.update(found[0])
            people.update(found[1])
        return answers, people

    def block(self, questions, with_people):
        with concurrent.futures.ThreadPoolExecutor(AT_ONCE) as pool:
            def one(item):
                name, query = item
                answer, point = self.answer(query, with_people(name))
                return name, answer, self.behind(point) if point else None

            done = list(pool.map(one, questions.items()))
        return {name: answer for name, answer, _ in done}, {name: people for name, _, people in done if people}

    @functools.cached_property
    def passes(self):
        found = {name: {} for name in ("wide", "random", "people", "web")}
        wanted, ids = set(self.run.sections), self.ids
        self.side.set_team(**wide.TEAM)
        try:
            for setting, (zone, day) in wide.SETTINGS.items():
                began, is_first = time.monotonic(), setting == "utc"
                self.side.set_team(timezone=zone, week_start_day=day)
                if wanted & {"wide", "people"}:
                    asked = {name if is_first else f"{setting}: {name}": query for name, query in wide.wide(ids).items() if is_first or name in wide.AGAIN}
                    answers, people = self.all(f"wide {setting}", asked, lambda name: "people" in wanted)
                    found["wide"].update(answers)
                    found["people"].update(people)
                if wanted & {"random", "people"}:
                    answers, people = self.all(f"random {setting}", wide.dice(setting, ids), lambda name: "people" in wanted and int(name[-2:]) % 2 == 0)
                    found["random"].update(answers)
                    found["people"].update(people)
                if "web" in wanted and setting != "new york":
                    found["web"].update(self.all(f"web {setting}", {f"{setting}: {name}": query for name, query in wide.web(ids).items()})[0])
                self.run.log(f"  {setting}: {time.monotonic() - began:.0f} s")
        finally:
            self.side.set_team(timezone="UTC", week_start_day=0)
        for section, answers in found.items():
            refused = collections.Counter(answer["refused"][:160] for answer in answers.values() if "refused" in answer)
            empty = sum(not answer.get("rows", True) for answer in answers.values())
            self.run.log(f"  {section}: {len(answers)}, {refused.total()} refused, {empty} without rows")
            for text, count in refused.most_common(25):
                self.run.log(f"    {count} times: {text}")
        return found

    def wide(self):
        return self.passes["wide"]

    def random(self):
        return self.passes["random"]

    def people(self):
        return self.passes["people"]

    def web(self):
        return self.passes["web"]

    @functools.cached_property
    def experiment_ids(self):
        return self.run.parts.get("experiments", self.make_experiments)

    def make_experiments(self):
        key, made = f"{self.ns[0]}_{FLAG}", {}
        flag = self.make("/feature_flags/", "key", key, name=key, active=True, filters={
            "groups": [{"properties": [], "rollout_percentage": 100}],
            "multivariate": {"variants": [{"key": name, "rollout_percentage": share} for name, share in zip(VARIANTS, (34, 33, 33))]}})
        for name, fields in wide.experiments(self.ns).items():
            if self.side.clickhouse:
                from reference import experiment   # only there: straight into its database

                made[name] = experiment(self.side.project.rsplit("/", 1)[1], flag, f"{self.ns}{name}", fields)
            else:
                made[name] = self.side.api("POST", "/experiments/", {"name": f"{self.ns}{name}", "feature_flag_key": key, **fields})["id"]
        return made

    def experiments(self):
        ids, made = self.ids, self.experiment_ids
        self.side.set_team(**wide.TEAM)   # also when no other section did

        def ask(item):
            name, query = item
            found = self.ask(query)
            if "refused" in found:
                return name, found
            return name, without_none(without_noise({key: found.get(key) for key in ("baseline", "variant_results", "breakdown_results")}))

        questions = {f"{name}: {metric}": {"kind": "ExperimentQuery", "experiment_id": number, "metric": fields}
                     for name, number in made.items() for metric, fields in wide.metrics(ids).items()}
        names, answers = list(questions), {}
        with concurrent.futures.ThreadPoolExecutor(AT_ONCE) as pool:
            for start in range(0, len(names), BLOCK):
                block = [(name, questions[name]) for name in names[start:start + BLOCK]]
                answers.update(self.run.parts.get(f"experiment answers {start // BLOCK:02}", lambda block=block: dict(pool.map(ask, block))))
        for text, count in collections.Counter(answer["refused"][:200] for answer in answers.values() if "refused" in answer).most_common(20):
            self.run.log(f"    {count} times refused: {text}")
        return answers
