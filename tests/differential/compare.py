"""Compare two collected answers. Every difference has a path like
`events/12 $pageview/properties/$browser`. A difference is a failure unless
accepted.toml names its path and says why it is fine.
"""

import collections
import copy
import datetime
import fnmatch
import hashlib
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
    null    optional: true if a has nothing there, which TOML cannot say
    cut     optional, for times: true if a is b without its fraction of a second, or with .000
    lost_hour     optional, for the rows of retention: see `is_lost_hour`
    only_zeros    optional, for the rows of retention: see `has_only_more_zeros`
    ranked_by_all optional, for the rows of retention: see `is_ranked_by_all`. The name of
                  the same question without a limit, in the same section
    ours    optional, for all `rows` or `people` of an answer: the `fingerprint` of what b
            must have, or a list of them for several questions. `more` and `lost_hour` must
            hold too. For answers of ours that somebody has counted again. The failure
            of the comparison names the new one, count again before you take it over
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
            if unknown := rule.keys() - {"path", "reason", "a", "b", "sent", "near", "null", "cut", "within", "more", "lost_hour", "only_zeros", "ranked_by_all", "ours"}:
                raise ValueError(f"unknown fields {unknown}")
            if "ours" in rule and parts[-1] not in ("rows", "people"):
                raise ValueError(f"`ours` is for rows or people: {rule['path']}")
        self.used = collections.Counter()
        self.where = collections.defaultdict(set)   # question -> the rules it needed
        self.reordered = set()   # questions with equal numbers in another order
        self.keys = set()   # questions of `sql` with JSON whose keys come in another order

    def use(self, index, path):
        self.used[index] += 1
        self.where["/".join(path.split("/")[:2])].add(index)

    def find(self, path, a, b, person_ids=()):
        if has_error(a) or has_error(b) or is_refused(b):
            return None
        for index, rule in enumerate(self.rules):
            if "ranked_by_all" in rule or "ours" in rule or not same_path(path, rule["path"]) or any(side in rule and rule[side] != value for side, value in (("a", a), ("b", b))):
                continue
            if "near" in rule and not (is_number(a) and is_number(b) and math.isclose(a, b, rel_tol=rule["near"])):
                continue
            if "within" in rule and not (is_number(a) and is_number(b) and abs(a - b) <= rule["within"]):
                continue
            if rule.get("more") and not has_all(a, b):
                continue
            if rule.get("null") and a is not None:
                continue
            if rule.get("cut") and not (isinstance(a, str) and isinstance(b, str) and a in (re.sub(r"\.\d+", ".000", b), re.sub(r"\.\d+", "", b))):
                continue
            if rule.get("lost_hour") and not is_lost_hour(a, b):
                continue
            if rule.get("only_zeros") and not has_only_more_zeros(a, b):
                continue
            if rule.get("sent"):
                key = rule["path"].rsplit("/", 1)[1]
                if not self.expected or not all(self.expected.was_sent(person_ids, key, value) for value in (a, b)):
                    continue
            self.use(index, path)
            return rule
        return None

    def take_rows(self, path, a, b, answers):
        """For rules about all rows together: b gets those of a if a rule accepts them.
        `answers` are all of a in this section."""
        if not (isinstance(a, dict) and isinstance(b, dict)) or has_error(a) or has_error(b):
            return 0
        for index, rule in enumerate(self.rules):
            field = rule["path"].rsplit("/", 1)[1]
            if "ours" in rule and field in a and field in b and a[field] != b[field] and same_path(f"{path}/{field}", rule["path"]) \
                    and fingerprint(b[field]) in ([rule["ours"]] if isinstance(rule["ours"], str) else rule["ours"]) \
                    and (not rule.get("more") or has_all(a[field], b[field])) and (not rule.get("lost_hour") or is_lost_hour(a[field], b[field])):
                self.use(index, path)
                b[field] = a[field]
                return 1
        if a.get("rows") == b.get("rows"):
            return 0
        for index, rule in enumerate(self.rules):
            if "ranked_by_all" not in rule or not same_path(f"{path}/rows", rule["path"]):
                continue
            if is_ranked_by_all(a.get("rows"), b.get("rows"), (answers.get(rule["ranked_by_all"]) or {}).get("rows")):
                self.use(index, path)
                b["rows"] = a["rows"]
                return 1
        return 0


def has_all(a, b):
    return isinstance(a, list) and isinstance(b, list) and not collections.Counter(map(str, b)) - collections.Counter(map(str, a))


def fingerprint(value):
    """Of an answer, without the last digits of its numbers."""
    def plain(one):
        if isinstance(one, dict):
            return {key: plain(inner) for key, inner in one.items()}
        if isinstance(one, list):
            return [plain(inner) for inner in one]
        # First without the noise of floating point, or 1.00000000499999 and 1.000000005 are two.
        return f"{float(f'{one:.13g}'):.9g}" if is_number(one) else one

    return hashlib.sha256(json.dumps(plain(value), sort_keys=True, ensure_ascii=False).encode()).hexdigest()[:16]


def by_breakdown(rows):
    """The rows of a retention for each value, or None if these are not such rows."""
    if not isinstance(rows, list) or not all(isinstance(row, dict) and isinstance(row.get("values"), list) for row in rows):
        return None
    tables = {}
    for row in rows:
        tables.setdefault(row.get("breakdown_value"), []).append(row)
    return tables


def is_lost_hour(a, b):
    """Retention by hour over the end of summer time: b has one hour more, the last one.
    All numbers are equal by place. The dates are equal up to the hour that comes twice;
    from its second time on, a is an hour ahead."""
    left, right = by_breakdown(a), by_breakdown(b)
    if not left or not right or list(left) != list(right):
        return False
    for value, rows in left.items():
        ours = right[value]
        dates = [row.get("date") for row in ours]
        if len(ours) != len(rows) + 1 or not all(isinstance(date, str) and len(date) == 25 for date in dates):
            return False
        # 01:00-04:00 and then 01:00-05:00
        again = [place for place in range(1, len(dates)) if dates[place][:19] == dates[place - 1][:19] and dates[place] != dates[place - 1]]
        if len(again) != 1:
            return False
        for place, row in enumerate(rows):
            wanted = {**ours[place], "date": dates[place if place < again[0] else place + 1]}
            if not str(row.get("label")).startswith("Hour ") or any(differences(row, wanted)):
                return False
    return True


OTHER = "$$_posthog_breakdown_other_$$"


def has_only_more_zeros(a, b):
    """Retention with a breakdown: a has more values than b, and nothing but zeros for
    them. What both have is equal. The value for all others is never one of these."""
    left, right = by_breakdown(a), by_breakdown(b)
    if left is None or right is None:
        return False
    more = [value for value in left if value not in right]
    if not more or any(value is None or value == OTHER for value in more):
        return False
    for value in more:
        cells = [cell for row in left[value] for cell in row["values"]]
        numbers = [cell.get(name, 0) for cell in cells for name in ("count", "aggregation_value")]
        if not cells or not all("count" in cell for cell in cells) or not all(is_number(one) and one == 0 for one in numbers):
            return False
    return not any(differences([row for row in a if row.get("breakdown_value") not in more], b))


def is_ranked_by_all(a, b, full):
    """Retention with a breakdown, where a and b choose the values that get a table by
    different people. Tables that both have are equal. With the same values only their
    order differs. With others, both have as many and put the rest together, and each cell
    has the same sum over all tables.

    `full` is the answer of a with the tables of all values. By it b must be right: b shows
    those with the most people who begin, the largest first, with exactly those numbers, and
    the rest is the sum of all others."""
    left, right, every = by_breakdown(a), by_breakdown(b), by_breakdown(full)
    if not left or not right or not every or len(left) != len(right) or any(None in tables for tables in (left, right, every)) or OTHER in every:
        return False
    def frame(rows):
        return [[row.get("label"), row.get("date"), [{key: one for key, one in cell.items() if key != "count"} for cell in row["values"]]] for row in rows]
    def sums(tables):
        cells = [[cell.get("count") for row in rows for cell in row["values"]] for rows in tables.values()]
        return [sum(column) for column in zip(*cells)] if all(is_number(one) for cell in cells for one in cell) else None
    frames = [frame(rows) for rows in (*left.values(), *right.values(), *every.values())]
    if any(one != frames[0] for one in frames):
        return False
    is_same = left.keys() == right.keys()
    if is_same and list(left) == list(right):
        return False
    if not is_same and not (list(left)[-1] == list(right)[-1] == OTHER):
        return False
    both = [value for value in left if value in right and (is_same or value != OTHER)]
    if any(any(differences(left[value], right[value])) for value in both):
        return False
    totals = sums(left), sums(right)
    if None in totals or any(differences(*totals)):
        return False

    def began(value):
        return sum(row["values"][0]["count"] for row in every[value])
    shown = [value for value in right if value != OTHER]
    if sums(every) is None or shown != sorted(every, key=lambda value: (-began(value), value))[:len(shown)]:
        return False
    if any(any(differences(every[value], right[value])) for value in shown):
        return False
    rest = {value: rows for value, rows in every.items() if value not in shown}
    return bool(rest) == (OTHER in right) and (not rest or not any(differences(sums(rest), sums({OTHER: right[OTHER]}))))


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
                if in_order_of(sides[0][name], sides[1][name]):
                    accepted.reordered.add(f"{section}/{name}")
        if section in PAGES:
            sides = [tidy_page(side) for side in sides]
            if section == "asked":
                sides = [{name: tidy_people(answer) for name, answer in side.items()} for side in sides]
            if section == "errors":
                sides = [{name: tidy_shares(answer) if name == "each issue" else answer for name, answer in side.items()} for side in sides]
            for name in sides[0].keys() & sides[1].keys():
                name_like(sides[0][name], sides[1][name])
        if section == "sql" or section in PAGES:
            sides = [sides[0], copy.deepcopy(sides[1])]
            for name in sides[0].keys() & sides[1].keys():
                if keys_in_order_of(sides[0][name], sides[1][name]):
                    accepted.keys.add(f"{section}/{name}")
        if section in ("wide", "random", "web", "people", "sql"):
            sides = [sides[0], {name: dict(answer) if isinstance(answer, dict) else answer for name, answer in sides[1].items()}]
            for name in sides[0].keys() & sides[1].keys():
                fine += accepted.take_rows(f"{section}/{name}", sides[0][name], sides[1][name], sides[0])
        if section == "people":   # behind an answer that a does not have
            without = {name for name in sides[1].keys() - sides[0].keys() if any(is_refused(a.get(other, {}).get(name)) for other in ("wide", "random"))}
            sides = [sides[0], {name: answer for name, answer in sides[1].items() if name not in without}]
            if without:
                notes.append(f"people: a refused the question itself for {', '.join(sorted(without))}, not compared")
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


def tally(a, failures, accepted):
    """For each section of answers: how many questions are plainly equal, equal by a rule
    (and by which), refused by a, or different. Equal ones whose rows with the same number
    came in another order are named too."""
    different = {"/".join(path.split("/")[:2]) for path, *_ in failures}
    lines = []
    for section, answers in a.items():
        if section == "meta" or not isinstance(answers, dict):
            continue
        names = {f"{section}/{name}": answer for name, answer in answers.items()}
        refused = {name for name, answer in names.items() if is_refused(answer)}
        other = (accepted.reordered & names.keys()) - different - accepted.where.keys()
        keys = (accepted.keys & names.keys()) - different - accepted.where.keys()
        order = f"{len(other)} but for the order of ties" + (f", {len(keys)} but for the order of JSON keys" if keys else "")
        wrong = {name for name in different if name.split("/")[0] == section} - refused
        ruled = {name for name in names if accepted.where.get(name)} - wrong - refused
        lines.append(f"{section}: {len(names)} questions, {len(names) - len(wrong & names.keys()) - len(ruled) - len(refused)} equal ({order}), "
                     f"{len(ruled)} equal by a rule, {len(refused)} refused by a, {len(wrong)} different")
        by = collections.Counter(index for name in ruled for index in accepted.where[name])
        lines += [f"    {count:4} by {accepted.rules[index]['path']}" for index, count in by.most_common()]
    return lines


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


PAGES = ("ai", "errors", "bots", "replays", "asked")
NOTHING = "$$_posthog_breakdown_null_$$"


def tidy_page(value):
    """As `tidy_rows`. And times that are written in two ways are the same."""
    if isinstance(value, list):
        return [tidy_page(one) for one in value]
    if isinstance(value, dict):
        return {key: tidy_page(one) for key, one in tidy_rows(value).items()}
    if isinstance(value, str) and re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)", value):
        return datetime.datetime.fromisoformat(value).astimezone(datetime.timezone.utc).isoformat()
    return value


def tidy_shares(answer):
    """The values of the properties of each issue, without the number of events that have
    none, which our app leaves out. Of the ten most frequent ones, those with the smallest
    number are left out: which of the equal ones are among the ten is chance."""
    def tidy(shares):
        least = min(count for _, count in shares) if len(shares) >= 9 else 0
        return [one for one in shares if one[0] != NOTHING and one[1] > least]
    if not isinstance(answer, dict) or not isinstance(answer.get("rows"), list):
        return answer
    return {**answer, "rows": [{key: tidy(one) if isinstance(one, list) else one for key, one in row.items()} for row in answer["rows"]]}


def tidy_people(answer):
    """Who is behind a number, in one order: the question names none. Of somebody without a
    profile there is only an id, which is another one in each project. What a person has is
    compared in `persons`."""
    if not isinstance(answer, dict) or answer.get("columns") != ["person"]:
        return answer
    return {**answer, "rows": sorted(["nobody known"] if one.get("is_unresolved") else sorted(one["distinct_ids"]) for one, *_ in answer["rows"])}


def name_like(a, b):
    """For SQL. PostHog names a column without a name by its own way to write the formula.
    Ours is as it was asked. And whole numbers are of another size. Neither changes a
    value: a column with a name, and all other types, stay as they are."""
    if not all(isinstance(side, dict) and isinstance(side.get("columns"), list) for side in (a, b)):
        return
    for place, (left, right) in enumerate(zip(a["columns"], b["columns"])):
        if isinstance(right, str) and not re.fullmatch(r"[\w$.]+", right) and len(a["columns"]) == len(b["columns"]):
            b["columns"][place] = left
    def plain(kind):
        return re.sub(r"\bU?Int\d+\b", "Int64", re.sub(r"Nullable\(([^()]*)\)", r"\1", kind))
    kinds = [side.get("types") for side in (a, b)]
    if all(isinstance(one, list) for one in kinds) and len(kinds[0]) == len(kinds[1]):
        b["types"] = [left if plain(left) == plain(right) else right for left, right in zip(*kinds)]


def in_order_of(a, b):
    """PostHog lists breakdown values with the same number in any order. Puts the rows of
    b in the order of a if they are for the same values, and the numbers they are sorted
    by come in the same order on both sides. So only equal ones can change places.
    Retention is left as it is: equal values come by name there, on both sides.
    True if some did."""
    rows = [side.get("rows") for side in (a, b) if isinstance(side, dict)]
    if len(rows) != 2 or not all(isinstance(side, list) and side for side in rows) or all(by_breakdown(side) for side in rows):
        return False
    steps = [[row if isinstance(row, list) else [row] for row in side] for side in rows]
    if not all(row and isinstance(row[0], dict) and "breakdown_value" in row[0] for side in steps for row in side):
        return False
    names = [[json.dumps([row[0].get(key) for key in ("breakdown_value", "compare_label", "order", "status", "date", "label")]) if len(row) == 1
              else json.dumps(row[0]["breakdown_value"]) for row in side] for side in steps]
    sizes = [[(row[-1].get("count"), row[-1].get("aggregated_value")) for row in side] for side in steps]
    if len(set(names[0])) == len(names[0]) and sorted(names[0]) == sorted(names[1]) and sizes[0] == sizes[1] \
            and all(size != (None, None) for size in sizes[0]):   # else nothing says what the order is by
        found = dict(zip(names[1], rows[1]))
        b["rows"] = [found[name] for name in names[0]]
        return names[0] != names[1]
    return False


def same_json(a, b):
    """Two texts with the same object or list, whatever the order of the keys. Not for 1
    and "1" or true, nor for null and a key that is not there."""
    def pairs(found):
        keys = [key for key, _ in found]
        if len(set(keys)) < len(keys):
            raise ValueError("a key is there twice")
        return dict(found)

    def same(left, right):
        if type(left) is not type(right):
            return is_number(left) and is_number(right) and left == right
        if isinstance(left, dict):
            return left.keys() == right.keys() and all(same(left[key], right[key]) for key in left)
        if isinstance(left, list):
            return len(left) == len(right) and all(map(same, left, right))
        return left == right

    if not (isinstance(a, str) and isinstance(b, str) and a[:1] in ("{", "[") and b[:1] == a[:1]):
        return False
    try:
        return same(*(json.loads(text, object_pairs_hook=pairs) for text in (a, b)))
    except ValueError:
        return False


def keys_in_order_of(a, b):
    """For answers to SQL: cells of b that differ from those of a only in the order of
    JSON keys become the same. True if there were some."""
    rows = [side.get("rows") for side in (a, b) if isinstance(side, dict)]
    if len(rows) != 2 or not all(isinstance(side, list) for side in rows):
        return False
    changed = False
    for left, right in zip(*rows):
        if isinstance(left, list) and isinstance(right, list):
            for index, (one, other) in enumerate(zip(left, right)):
                if one != other and same_json(one, other):
                    right[index], changed = one, True
    return changed


def report(failures, limit=5):
    """Differences of the same kind together, a few examples of each."""
    kinds = collections.defaultdict(list)
    for path, a, b in failures:
        section, _, rest = path.partition("/")
        subject, _, field = rest.partition("/")
        if section in ("queries", "insights", "dashboards", "more", "zone", "meta", "wide", "random", "people", "web", "experiments", "sql"):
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
