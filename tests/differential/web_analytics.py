"""Asks web analytics twice, before and after the server has its table of sessions, and compares.

    python3 -I web_analytics.py ask CREDENTIALS FILE      # CREDENTIALS as for diff.py
    python3 -I web_analytics.py same BEFORE AFTER

It only asks. All questions of `wide.web`, for the days of mixed.py and of full.py. Exit code 1:
one was refused, nothing had an answer, or the two differ.
"""

import concurrent.futures
import json
import pathlib
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))   # python3 -I leaves it out

import wide
from collect import Side
from full import Full
from mixed import Mixed

NAMESPACE = "u~"   # of the actions, made for the fourth snapshot


def questions(actions):
    found, before = {}, (wide.START, wide.END)
    ids = wide.Ids(NAMESPACE, {}, {name: actions[NAMESPACE + name] for name in wide.NO_IDS.actions})
    try:
        for days, (wide.START, wide.END) in (("mixed", Mixed.window), ("full", Full.window)):
            found.update({f"{days}: {name}": query for name, query in wide.web(ids).items()})
    finally:
        wide.START, wide.END = before
    return found


def ask(side):
    actions = {one["name"]: one["id"] for one in side.api("GET", "/actions/?limit=500")["results"]}

    def one(item):
        started = time.monotonic()
        try:
            answer = side.query(item[1])
            kept = {"columns": answer.get("columns"), "rows": answer["results"]}
        except Exception as error:
            kept = {"refused": f"{type(error).__name__}: {error}"[:500]}
        return item[0], {**kept, "seconds": round(time.monotonic() - started, 3)}

    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        return dict(pool.map(one, questions(actions).items()))


def is_empty(rows):
    """No rows, or an overview of nothing but zeros."""
    return not rows or (isinstance(rows, list) and all(isinstance(row, dict) and not any(row.get(key) for key in ("value", "previous")) and "value" in row for row in rows))


def same(before, after):
    """What is wrong, and what was compared."""
    wrong, counted = [], {"compared": 0, "not empty": 0, "other order": []}
    for name in sorted(before.keys() | after.keys()):
        sides = [side.get(name, {"refused": "not asked"}) for side in (before, after)]
        if refused := [side["refused"] for side in sides if "refused" in side]:
            wrong.append(f"{name}: {refused[0]}")
            continue
        counted["compared"] += 1
        counted["not empty"] += not is_empty(sides[0]["rows"])
        a, b = ({"columns": side["columns"], "rows": side["rows"]} for side in sides)
        if a == b:
            continue
        lists = [sorted(json.dumps(row, sort_keys=True) for row in side["rows"]) if isinstance(side["rows"], list) else None for side in (a, b)]
        if a["columns"] == b["columns"] and lists[0] is not None and lists[0] == lists[1]:
            counted["other order"].append(name)
            continue
        rows = [(x, y) for x, y in zip(a["rows"], b["rows"]) if x != y] if None not in lists else [(a, b)]
        first = rows[0] if rows else (f"{len(lists[0])} rows", f"{len(lists[1])} rows")
        wrong.append(f"{name}:\n    before: {json.dumps(first[0])[:300]}\n    after:  {json.dumps(first[1])[:300]}")
    if not counted["not empty"]:
        wrong.append("no question had an answer that proves something")
    return wrong, counted


def seconds(answers):
    slowest = max(answers, key=lambda name: answers[name]["seconds"])
    return f"{sum(one['seconds'] for one in answers.values()):.1f} s for {len(answers)} questions, the slowest {answers[slowest]['seconds']} s ({slowest})"


def main(command, first, second):
    first, second = pathlib.Path(first), pathlib.Path(second)
    if command == "ask":
        answers = ask(Side(json.loads(first.read_text(encoding="utf-8"))))
        second.write_text(json.dumps(answers), encoding="utf-8")
        refused = [name for name, answer in answers.items() if "refused" in answer]
        print(f"WEB ANALYTICS asked: {seconds(answers)}, refused: {refused}")
        return 1 if refused else 0
    before, after = (json.loads(path.read_text(encoding="utf-8")) for path in (first, second))
    wrong, counted = same(before, after)
    print(f"WEB ANALYTICS before and after: {counted['compared']} compared, {counted['not empty']} not empty, {len(wrong)} wrong,"
          f" other order of the same rows: {counted['other order']}")
    print(*wrong, sep="\n")
    print(f"before: {seconds(before)}\nafter: {seconds(after)}")
    return 1 if wrong else 0


if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in ("ask", "same"):
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
