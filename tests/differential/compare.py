"""Compare two collected answers. Every difference has a path like
`events/12 $pageview/properties/$browser`. A difference is a failure unless
accepted.toml names its path and says why it is fine.
"""

import collections
import fnmatch
import json
import math
import re
import tomllib

MISSING = "(missing)"
SECONDS = 5        # between reading the clock here and receiving there
RELATIVE = 1e-11   # floating point sums depend on the order of rows


def is_refused(value):
    """PostHog, or our app, does not answer this question."""
    return isinstance(value, dict) and value.keys() == {"refused"}


def differences(a, b, path=""):
    if is_refused(a):
        return   # nothing to compare with
    if is_refused(b):
        yield path, a, b
        return
    if path.endswith("/has_more"):
        a, b = a or False, b or False   # PostHog leaves it out if there cannot be more
    if is_error(a) or is_error(b):
        yield path, a, b   # also when both fail the same way
    elif isinstance(a, dict) and isinstance(b, dict):
        if a.keys() == b.keys() == {"after_sending"}:
            if abs(a["after_sending"] - b["after_sending"]) > SECONDS:
                yield path, a, b
            return
        for key in sorted(a.keys() | b.keys(), key=natural):
            yield from differences(a.get(key, MISSING), b.get(key, MISSING), f"{path}/{key}" if path else str(key))
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for index, (left, right) in enumerate(zip(a, b)):
            yield from differences(left, right, f"{path}/{index}")
    elif is_number(a) and is_number(b) and (isinstance(a, float) or isinstance(b, float)):
        # JSON does not tell 1 from 1.0.
        if not math.isclose(a, b, rel_tol=RELATIVE):
            yield path, a, b
    elif a != b or type(a) is not type(b):
        yield path, a, b


def is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def is_error(value):
    return isinstance(value, dict) and value.keys() == {"error"}


def has_error(value):
    if is_error(value):
        return True
    children = value.values() if isinstance(value, dict) else value if isinstance(value, list) else ()
    return any(has_error(child) for child in children)


def errors(answers, path=""):
    if is_error(answers):
        yield path, answers["error"]
    elif isinstance(answers, (dict, list)):
        for key, value in answers.items() if isinstance(answers, dict) else enumerate(answers):
            yield from errors(value, f"{path}/{key}".strip("/"))


def natural(text):
    return [(0, int(part), "") if part.isdigit() else (1, 0, part) for part in re.split(r"(\d+)", str(text)) if part]


class Accepted:
    """Entries of accepted.toml:

    path    parts between "/" are matched one by one, * and ? inside a part.
            The first and the last part must be written out.
    reason  why it is fine
    a, b    optional: only for exactly these values
    sent    optional, for a person's property: true if each side has some value
            that this person really sent for it
    near    optional, for numbers: the largest relative difference
    within  optional, for numbers: the largest difference
    more    optional, for lists: true if a has all that b has, and more
    cut     optional, for times: true if a is b without its fraction of a second
    """

    def __init__(self, text="", expected=None):
        self.rules = tomllib.loads(text).get("accept", [])
        self.expected = expected
        for rule in self.rules:
            parts = rule.get("path", "").split("/")
            if len(rule.get("reason", "")) < 15:
                raise ValueError(f"an accepted difference needs a real reason: {rule}")
            if len(parts) < 2 or not parts[0] or not parts[-1] or any(re.search(r"[*?\[]", part) for part in (parts[0], parts[-1])):
                raise ValueError(f"too wide, name the section and the field: {rule.get('path')}")
            if unknown := rule.keys() - {"path", "reason", "a", "b", "sent", "near", "cut", "within", "more"}:
                raise ValueError(f"unknown fields {unknown}")
        self.used = collections.Counter()

    def find(self, path, a, b, person_ids=()):
        if has_error(a) or has_error(b) or is_refused(b):
            return None
        for index, rule in enumerate(self.rules):
            if not same_path(path, rule["path"]) or any(side in rule and rule[side] != value for side, value in (("a", a), ("b", b))):
                continue
            if "near" in rule and not (is_number(a) and is_number(b) and math.isclose(a, b, rel_tol=rule["near"])):
                continue
            if "within" in rule and not (is_number(a) and is_number(b) and abs(a - b) <= rule["within"]):
                continue
            if rule.get("more") and not (isinstance(a, list) and isinstance(b, list) and not collections.Counter(map(str, b)) - collections.Counter(map(str, a))):
                continue
            if rule.get("cut") and not (isinstance(a, str) and isinstance(b, str) and a == re.sub(r"\.\d+", ".000", b)):
                continue
            if rule.get("sent"):
                key = rule["path"].rsplit("/", 1)[1]
                if not self.expected or not all(self.expected.was_sent(person_ids, key, value) for value in (a, b)):
                    continue
            self.used[index] += 1
            return rule
        return None


def same_path(path, pattern):
    parts, wanted = path.split("/"), pattern.split("/")
    return len(parts) == len(wanted) and all(map(fnmatch.fnmatchcase, parts, wanted))


def without_namespace(answers):
    """For runs in different namespaces: the same names on both sides."""
    ns = answers["meta"]["namespace"]
    return {**json.loads(json.dumps({**answers, "meta": None}, ensure_ascii=False).replace(ns, "")), "meta": answers["meta"]}


def compare(a, b, accepted=None, sections=None):
    """Returns (failures, accepted count, notes). Without `sections`, both sides
    must have the same ones."""
    accepted = accepted or Accepted()
    notes, failures, fine = [], [], 0
    for name in ("seed", "events"):
        if a["meta"][name] != b["meta"][name]:
            raise ValueError(f"not comparable: {name} is {a['meta'][name]} and {b['meta'][name]}")
    same_namespace = a["meta"]["namespace"] == b["meta"]["namespace"]
    if not same_namespace:
        notes.append("rollout flags: not compared, the namespaces differ")
        a, b = without_namespace(a), without_namespace(b)
    elif a["meta"].get("traffic") != b["meta"].get("traffic"):
        failures.append(("meta/traffic", a["meta"].get("traffic"), b["meta"].get("traffic")))
    for section in sections or sorted({*a["meta"]["sections"], *b["meta"]["sections"]}):
        if section not in a or section not in b:
            failures.append((f"section {section}", *("answers" if section in side else MISSING for side in (a, b))))
            continue
        made = [side["meta"].get("definitions", {}).get(section) for side in (a, b)]
        if same_namespace and made[0] != made[1]:
            failures.append((f"meta/definitions of {section}", *made))
        if refused := [name for name, answer in a[section].items() if is_refused(answer)]:
            notes.append(f"{section}: a refused {len(refused)} questions, not compared")
        sides = [side[section] for side in (a, b)]
        if section in ("wide", "random", "web"):
            sides = [tidy_rows(side) for side in sides]
            for name in sides[0].keys() & sides[1].keys():
                in_order_of(sides[0][name], sides[1][name])
        for path, left, right in differences(*sides, section):
            parts = path.split("/")
            if not same_namespace and section == "flags" and parts[2:] and parts[2].startswith("rollout"):
                continue
            person = [name for side in (a, b) if section == "persons" for name in (side[section].get(parts[1]) or {}).get("distinct_ids", [])]
            if accepted.find(path, left, right, person):
                fine += 1
            else:
                failures.append((path, left, right))
    return failures, fine, notes


def tidy_rows(value):
    """A field that is null and one that is not there are the same to every client.
    And without the column of the tables of web analytics that is always empty: the web
    app of PostHog shows a button there."""
    if isinstance(value, list):
        return [tidy_rows(one) for one in value]
    if not isinstance(value, dict):
        return value
    kept = {key: tidy_rows(one) for key, one in value.items() if one is not None and (key, one) != ("has_more", False)}
    if isinstance(kept.get("columns"), list) and kept["columns"][-1:] == ["context.columns.cross_sell"]:
        kept["columns"] = kept["columns"][:-1]
        kept["rows"] = [row[:-1] if row[-1:] == [""] else row for row in kept["rows"]]
    return kept


def in_order_of(a, b):
    """PostHog lists breakdown values with the same number in any order. Puts the rows of
    b in the order of a if they are for the same values, and the numbers they are sorted
    by come in the same order on both sides. So only equal ones can change places."""
    rows = [side.get("rows") for side in (a, b) if isinstance(side, dict)]
    if len(rows) != 2 or not all(isinstance(side, list) and side for side in rows):
        return
    steps = [[row if isinstance(row, list) else [row] for row in side] for side in rows]
    if not all(row and isinstance(row[0], dict) and "breakdown_value" in row[0] for side in steps for row in side):
        return
    names = [[json.dumps([row[0].get(key) for key in ("breakdown_value", "compare_label", "order", "status", "date", "label")]) if len(row) == 1
              else json.dumps(row[0]["breakdown_value"]) for row in side] for side in steps]
    sizes = [[(row[-1].get("count"), row[-1].get("aggregated_value")) for row in side] for side in steps]
    if len(set(names[0])) == len(names[0]) and sorted(names[0]) == sorted(names[1]) and sizes[0] == sizes[1]:
        found = dict(zip(names[1], rows[1]))
        b["rows"] = [found[name] for name in names[0]]


def report(failures, limit=5):
    """Differences of the same kind together, a few examples of each."""
    kinds = collections.defaultdict(list)
    for path, a, b in failures:
        section, _, rest = path.partition("/")
        subject, _, field = rest.partition("/")
        if section in ("queries", "insights", "dashboards", "more", "zone", "meta", "wide", "random", "people", "web", "experiments"):
            kind = f"{section}: {subject}"
        elif not rest:
            kind = section
        elif a == MISSING and not field:
            kind = f"{section}: only in b"
        elif b == MISSING and not field:
            kind = f"{section}: only in a"
        else:
            kind = f"{section}: {field}"
        kinds[kind].append((path, a, b))
    lines = []
    for kind, found in sorted(kinds.items(), key=lambda pair: pair[0]):
        lines.append(f"{kind}  ({len(found)})")
        for path, a, b in found[:limit]:
            lines.append(f"    {short(path, 90)}")
            lines.append(f"        a: {short(a)}")
            lines.append(f"        b: {short(b)}")
        if len(found) > limit:
            lines.append(f"    ... and {len(found) - limit} more")
    return "\n".join(lines)


def short(value, length=110):
    text = value if isinstance(value, str) else repr(value)
    text = text.replace("\n", "\\n")
    return text if len(text) <= length else text[: length - 1] + "…"
