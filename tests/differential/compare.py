"""Compare two collected answers. Every difference has a path like
`events/12 $pageview/properties/$browser`. A difference is a failure unless
accepted.toml names its path and says why it is fine.
"""

import collections
import fnmatch
import math
import re
import tomllib

MISSING = "(missing)"
SECONDS = 60       # clocks and delays between sending and receiving
RELATIVE = 1e-9    # floating point sums depend on the order of rows


def differences(a, b, path=""):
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
    elif isinstance(a, float) and isinstance(b, (int, float)) or isinstance(b, float) and isinstance(a, (int, float)):
        if not math.isclose(a, b, rel_tol=RELATIVE):
            yield path, a, b
    elif a != b or type(a) is not type(b):
        yield path, a, b


def is_error(value):
    return isinstance(value, dict) and value.keys() == {"error"}


def errors(answers, path=""):
    if path == "" and "error" in answers.get("meta", {}):
        yield "persons", answers["meta"]["error"]
    if is_error(answers):
        yield path, answers["error"]
    elif isinstance(answers, dict):
        for key, value in answers.items():
            yield from errors(value, f"{path}/{key}".strip("/"))


def natural(text):
    return [(0, int(part), "") if part.isdigit() else (1, 0, part) for part in re.split(r"(\d+)", str(text)) if part]


class Accepted:
    """Entries of accepted.toml: path (with * and ?), reason, and optionally the
    exact values `a` and `b` for which it holds, or `present = true`: both sides
    must have a value, whatever it is."""

    def __init__(self, text=""):
        self.rules = tomllib.loads(text).get("accept", [])
        for rule in self.rules:
            if not rule.get("path") or len(rule.get("reason", "")) < 15:
                raise ValueError(f"an accepted difference needs a path and a real reason: {rule}")
            if set(rule["path"]) <= set("*?/"):
                raise ValueError("a rule for every path would accept anything")
            if unknown := rule.keys() - {"path", "reason", "a", "b", "present"}:
                raise ValueError(f"unknown fields {unknown}")
        self.used = collections.Counter()

    def find(self, path, a, b):
        for index, rule in enumerate(self.rules):
            if (fnmatch.fnmatchcase(path, rule["path"]) and ("a" not in rule or rule["a"] == a) and ("b" not in rule or rule["b"] == b)
                    and not (rule.get("present") and MISSING in (a, b))):
                self.used[index] += 1
                return rule
        return None


def compare(a, b, accepted=None):
    """Returns (failures, accepted count, notes)."""
    accepted = accepted or Accepted()
    notes = []
    for name in ("seed", "events"):
        if a["meta"][name] != b["meta"][name]:
            raise ValueError(f"not comparable: {name} is {a['meta'][name]} and {b['meta'][name]}")
    sections = [name for name in a["meta"]["sections"] if name in b["meta"]["sections"]]
    for name in sorted(set(a["meta"]["sections"]) ^ set(b["meta"]["sections"])):
        notes.append(f"{name}: not compared, only one side has it")
    same_namespace = a["meta"]["namespace"] == b["meta"]["namespace"]
    if not same_namespace:
        notes.append("rollout flags: not compared, the namespaces differ")
    failures, fine = [("meta/error", *sides)] if any(sides := [side["meta"].get("error", "") for side in (a, b)]) else [], 0
    for section in sections:
        for path, left, right in differences(a[section], b[section], section):
            if not same_namespace and section == "flags" and path.split("/")[2:3] and path.split("/")[2].startswith("rollout"):
                continue
            if not is_error(left) and not is_error(right) and accepted.find(path, left, right):
                fine += 1
            else:
                failures.append((path, left, right))
    return failures, fine, notes


def report(failures, limit=5):
    """Differences of the same kind together, a few examples of each."""
    kinds = collections.defaultdict(list)
    for path, a, b in failures:
        section, _, rest = path.partition("/")
        subject, _, field = rest.partition("/")
        if section in ("queries", "insights", "dashboards"):
            kind = f"{section}: {subject}"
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
