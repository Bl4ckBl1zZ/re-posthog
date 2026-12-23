"""Collects the insights that a checkout of PostHog has in its tests, stories, templates and mocks.

    python -I tools/stored-insights/collect.py <posthog> [<from collect.ts>] > found.json

Reads files, and runs nothing of them. Never looks into a folder named `ee`. Values that a test
only knows while it runs, such as the id of a person, become a fitting constant, or the insight is
left out. See README.md.
"""

import ast
import json
import multiprocessing
import os
import pathlib
import re
import sys

ROOT = pathlib.Path(sys.argv[1])
SKIP = {"ee", "node_modules", ".git", "migrations_archive", "dist", "build"}
INSIGHTS = {"TrendsQuery", "FunnelsQuery", "RetentionQuery", "PathsQuery", "StickinessQuery", "LifecycleQuery"}
WRAPPERS = {"InsightVizNode", "DataVisualizationNode", "DataTableNode"}
TYPES = {"TRENDS", "FUNNELS", "RETENTION", "PATHS", "STICKINESS", "LIFECYCLE", "SESSIONS"}


class Unknown(Exception):
    pass


def files():
    """Every Python and JSON file, without going into the folders that are left out."""
    for folder, folders, names in os.walk(ROOT):
        folders[:] = sorted(set(folders) - SKIP)
        for name in sorted(names):
            if name.endswith((".py", ".json")):
                yield str(pathlib.Path(folder, name))


def read(path):
    return path.read_text(encoding="utf-8", errors="replace")


# --- What PostHog's names stand for -----------------------------------------------------

enums = {}
kinds = {}
fields = {}
constants = {}


def learn():
    for name in ("schema_enums.py", "schema.py"):
        for node in ast.parse(read(ROOT / "posthog" / name)).body:
            if not isinstance(node, ast.ClassDef):
                continue
            members = {
                item.targets[0].id: item.value.value
                for item in node.body
                if isinstance(item, ast.Assign) and isinstance(item.targets[0], ast.Name) and isinstance(item.value, ast.Constant)
            }
            if members:
                enums[node.name] = members
            own = {}
            for item in node.body:
                if isinstance(item, ast.AnnAssign) and isinstance(item.target, ast.Name):
                    alias = next(
                        (word.value.value for word in getattr(item.value, "keywords", []) if word.arg == "alias"), item.target.id
                    )
                    own[item.target.id] = alias
                    if item.target.id == "kind" and isinstance(item.value, ast.Constant):
                        kinds[node.name] = item.value.value
                    if item.target.id == "type" and isinstance(item.value, ast.Constant):
                        kinds[node.name + ".type"] = item.value.value
            if own:
                fields[node.name] = own
    for node in ast.parse(read(ROOT / "posthog" / "constants.py")).body:
        if isinstance(node, ast.Assign) and isinstance(node.value, ast.Constant) and isinstance(node.targets[0], ast.Name):
            constants[node.targets[0].id] = node.value.value
        if isinstance(node, ast.ClassDef):
            enums.setdefault(
                node.name,
                {
                    item.targets[0].id: item.value.value
                    for item in node.body
                    if isinstance(item, ast.Assign) and isinstance(item.targets[0], ast.Name) and isinstance(item.value, ast.Constant)
                },
            )


# A test makes these while it runs. 1 stands for the action, cohort or person of ours.
MADE = {"id": 1, "value": 1, "breakdown": 1, "date_from": "-7d", "date_to": None}


def value(node, names, key=None):
    if isinstance(node, ast.Constant):
        if isinstance(node.value, (str, int, float, bool, type(None))):
            return node.value
        raise Unknown
    if isinstance(node, ast.Dict):
        result = {}
        for name, item in zip(node.keys, node.values):
            if name is None:
                inner = value(item, names)
                if not isinstance(inner, dict):
                    raise Unknown
                result.update(inner)
                continue
            name = value(name, names)
            result[str(name)] = value(item, names, str(name))
        return result
    if isinstance(node, (ast.List, ast.Tuple)):
        return [value(item, names, key) for item in node.elts]
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.USub):
        return -value(node.operand, names)
    if isinstance(node, ast.Name):
        if node.id in names:
            found = names[node.id]
            if isinstance(found, ast.AST):
                return value(found, {name: item for name, item in names.items() if name != node.id}, key)
            return found
        if node.id in constants:
            return constants[node.id]
    if isinstance(node, ast.Attribute):
        owner = node.value.id if isinstance(node.value, ast.Name) else None
        if node.attr == "value" and isinstance(node.value, ast.Attribute):
            return value(node.value, names, key)
        if owner in enums and node.attr in enums[owner]:
            return enums[owner][node.attr]
        if node.attr in ("pk", "id") and key in ("id", "value", "breakdown", "properties"):
            return 1
    if isinstance(node, ast.Call):
        name = node.func.id if isinstance(node.func, ast.Name) else getattr(node.func, "attr", None)
        if name in fields and name[0].isupper():
            result = {}
            if name in kinds:
                result["kind"] = kinds[name]
            if name + ".type" in kinds:
                result["type"] = kinds[name + ".type"]
            for word in node.keywords:
                if word.arg is None:
                    inner = value(word.value, names)
                    if not isinstance(inner, dict):
                        raise Unknown
                    result.update(inner)
                else:
                    alias = fields[name].get(word.arg, word.arg)
                    result[alias] = value(word.value, names, alias)
            return result
        if name in ("dumps", "str", "cast", "deepcopy") and node.args:
            inner = value(node.args[-1], names, key)
            return json.dumps(inner) if name == "dumps" else str(inner) if name == "str" else inner
        if name in ("model_dump", "to_dict") and isinstance(node.func, ast.Attribute):
            return value(node.func.value, names, key)
    if key in MADE and not isinstance(node, (ast.Dict, ast.List)):
        return MADE[key]
    raise Unknown


# --- Which of the values are insights ---------------------------------------------------


def is_query(item):
    if not isinstance(item, dict):
        return False
    kind = item.get("kind")
    if not isinstance(kind, str):
        return False
    if kind in INSIGHTS:
        return True
    source = item.get("source")
    return kind in WRAPPERS and isinstance(source, dict) and (source.get("kind") in INSIGHTS or source.get("kind") == "HogQLQuery")


def is_filters(item):
    if not isinstance(item, dict) or "kind" in item:
        return False
    if str(item.get("insight", "")).upper() in TYPES:
        return True
    entities = item.get("events") or item.get("actions")
    looks = {"display", "interval", "date_from", "breakdown", "breakdown_type", "shown_as", "funnel_window_days", "formula"}
    return isinstance(entities, list) and bool(entities) and all(isinstance(e, dict) and "id" in e for e in entities) and bool(looks & set(item))


found = {}


def keep(item, place):
    form = "query" if "kind" in item else "filters"
    text = json.dumps(item, sort_keys=True, ensure_ascii=True)
    if len(text) > 40_000:
        return
    entry = found.setdefault(text, {"form": form, "stored": item, "places": []})
    if place not in entry["places"]:
        entry["places"].append(place)


def search(item, place):
    """The outermost insights in a value."""
    if is_query(item) or is_filters(item):
        keep(item, place)
    elif isinstance(item, dict):
        for inner in item.values():
            search(inner, place)
    elif isinstance(item, list):
        for inner in item:
            search(inner, place)


def templates(item):
    """Fills in the variables of a dashboard template, as someone who uses it would."""
    names = {}
    for variable in item.get("variables") or []:
        if isinstance(variable, dict) and "id" in variable:
            default = variable.get("default") or {}
            names["{%s}" % variable["id"]] = {"kind": "EventsNode", "event": default.get("id") or "$pageview", **{k: v for k, v in default.items() if k not in ("id", "type")}} if default.get("type", "events") == "events" else {"kind": "EventsNode", "event": "$pageview"}

    def fill(node):
        if isinstance(node, str) and re.fullmatch(r"\{[A-Z_0-9]+\}", node):
            return names.get(node, {"kind": "EventsNode", "event": "$pageview"})
        if isinstance(node, dict):
            return {key: fill(inner) for key, inner in node.items()}
        return [fill(inner) for inner in node] if isinstance(node, list) else node

    return fill(item)


class Python(ast.NodeVisitor):
    def __init__(self, place, names):
        self.place, self.names = place, dict(names)

    def visit_FunctionDef(self, node):
        inner = Python(self.place, self.names)
        for item in ast.walk(node):
            if isinstance(item, ast.Assign) and len(item.targets) == 1 and isinstance(item.targets[0], ast.Name):
                name = item.targets[0].id
                # A name with two values could be either.
                inner.names[name] = object if name in inner.names and inner.names[name] is not item.value else item.value
        inner.names = {name: item for name, item in inner.names.items() if item is not object}
        for item in node.body:
            inner.visit(item)

    visit_AsyncFunctionDef = visit_FunctionDef

    def attempt(self, node):
        try:
            item = value(node, self.names)
        except (Unknown, RecursionError, TypeError):
            return False
        if isinstance(item, dict) and "tiles" in item:
            item = templates(item)
        search(item, self.place)
        return True

    def visit_Dict(self, node):
        if not self.attempt(node):
            self.generic_visit(node)

    def visit_Call(self, node):
        name = node.func.id if isinstance(node.func, ast.Name) else getattr(node.func, "attr", None)
        if name in INSIGHTS | WRAPPERS and self.attempt(node):
            return
        self.generic_visit(node)


def from_file(path):
    """What one file has, as a list of entries."""
    if not enums:
        learn()
    found.clear()
    path = pathlib.Path(path)
    place = path.relative_to(ROOT).as_posix()
    if path.stat().st_size > 5_000_000:
        return []
    text = read(path)
    if path.suffix == ".json":
        if '"kind"' in text or '"insight"' in text or '"events"' in text:
            try:
                item = json.loads(text)
            except ValueError:
                return []
            for part in item if isinstance(item, list) else [item]:
                search(templates(part) if isinstance(part, dict) and "tiles" in part else part, place)
    elif any(name in text for name in INSIGHTS | WRAPPERS) or re.search(r"[\"'](insight|events|actions)[\"']: ", text):
        try:
            tree = ast.parse(text)
        except SyntaxError:
            return []
        names = {
            node.targets[0].id: node.value
            for node in tree.body
            if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name)
        }
        Python(place, names).visit(tree)
    return list(found.values())


def main():
    everything = {}
    with multiprocessing.Pool(4) as pool:
        lists = pool.map(from_file, files(), chunksize=200)
    for extra in sys.argv[2:]:
        found.clear()
        for entry in json.loads(pathlib.Path(extra).read_text(encoding="utf-8")):
            search(entry["value"], entry["place"])
        lists.append(list(found.values()))
    for entries in lists:
        for entry in entries:
            text = json.dumps(entry["stored"], sort_keys=True)
            known = everything.setdefault(text, {**entry, "places": []})
            known["places"] += [place for place in entry["places"] if place not in known["places"]]
    result = sorted(everything.values(), key=lambda entry: (entry["places"][0], json.dumps(entry["stored"], sort_keys=True)))
    json.dump(result, sys.stdout, indent=1)


if __name__ == "__main__":
    main()
