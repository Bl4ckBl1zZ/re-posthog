"""SQL that people write, asked of both sides: the section `sql`.

The queries in sql_questions.json come from PostHog's documentation, templates, examples
and tests (MIT licence, Copyright (c) 2020-2026 PostHog Inc.), without `ee/`. They were
adapted to the events of mixed.py: other names of events and properties, fixed dates
in place of now(), only the events of this traffic, and an order without ties. Fields:

    from      the file that has the query
    sql       the query. {payers} is the number of that cohort, {action} the name of an action
    empty     optional: why the right answer has no rows
    unordered optional: the rows are compared as a set
    only_runs optional: as it was written, except that gaps such as {days} may have a sample
              value. Only whether it has an answer is kept

    python3 -I tests/differential/sql_questions.py --to FILE -o answers.json.gz

asks a project that has the traffic already, and stores a recording for `diff.py compare`.
"""

import argparse
import concurrent.futures
import functools
import json
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
AT_ONCE = 4
BLOCK = 50   # questions that a stop can cost


@functools.cache
def questions():
    return json.loads((HERE / "sql_questions.json").read_text(encoding="utf-8"))


def ask(side, question, names):
    sql = question["sql"]
    for name, value in names.items():
        sql = sql.replace(f"{{{name}}}", str(value))
    try:
        found = side.query({"kind": "HogQLQuery", "query": sql}, tries=2)
    except RuntimeError as error:
        side.check()   # raises if the server is gone, then this says nothing about the question
        return {"refused": re.sub(r"^\w+ \S+ ", "", str(error))[:600]}
    if question.get("only_runs"):
        return {"answered": True}
    rows = found["results"]
    if question.get("unordered"):
        rows = sorted(rows, key=lambda row: json.dumps(row, ensure_ascii=False))
    # Names in `types` are internal ones in PostHog; `columns` has the real ones.
    return {"columns": found["columns"], "types": [kind for _, kind in found["types"]], "rows": rows,
            "count": len(rows), "has_more": bool(found.get("hasMore"))}


def action(run):
    """The name of an action. The project may have it, also from an earlier stop."""
    name = f"{run.ns}bought"
    if name not in {found["name"] for found in run.side.api("GET", "/actions/?limit=500")["results"]}:
        run.side.api("POST", "/actions/", {"name": name, "steps": [{"event": "purchase"}, {"event": "$rageclick"}]})
    return name


def answers(run):
    values = {**run.cohort_ids, "action": run.parts.get("sql action", lambda: action(run))}
    names, found = list(questions()), {}
    with concurrent.futures.ThreadPoolExecutor(AT_ONCE) as pool:
        for start in range(0, len(names), BLOCK):
            block = names[start:start + BLOCK]
            found.update(run.parts.get(f"sql {start // BLOCK:02}", lambda block=block: dict(
                zip(block, pool.map(lambda name: ask(run.side, questions()[name], values), block)))))
    refused = [name for name, answer in found.items() if "refused" in answer]
    run.log(f"  sql: {len(found)}, {len(refused)} refused, {sum(answer.get('rows') == [] for answer in found.values())} without rows")
    return found


def main():
    sys.path.insert(0, str(HERE))   # python3 -I leaves it out
    import uuid

    from collect import Run, Side, commit, save

    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--to", required=True)
    parser.add_argument("-o", "--output", required=True)
    parser.add_argument("--seed", type=int, default=4)
    parser.add_argument("--events", type=int, default=10_000)
    parser.add_argument("--ns", default="u~")
    parser.add_argument("--parts", metavar="FOLDER", help="keep each block here, and go on with those that are there")
    args = parser.parse_args()
    side = Side(json.loads(pathlib.Path(args.to).read_text()))
    run = Run(side, args.seed, args.events, args.ns, ["sql"], kind="mixed", parts=args.parts)
    if not (stored := run.count()):
        raise SystemExit("the project has none of these events")
    print(f"{stored} events are there")
    meta = {"run": str(uuid.uuid4()), "commit": commit(), "from": side.base, "stored_twice": 0, **run.identity()}
    save({"meta": meta, "sql": answers(run)}, args.output)


if __name__ == "__main__":
    main()
