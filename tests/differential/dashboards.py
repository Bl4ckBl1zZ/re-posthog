"""Opens every saved dashboard at PostHog and at our server after a move, and compares
what its tiles show, as somebody sees it who opens the same address before and after.

    python3 -I dashboards.py OLD.json NEW.json [--report FILE]

Both files are credentials as for diff.py. A move keeps ids, so they are the names here.
Exit code 1: something differs or is missing.
"""

import argparse
import concurrent.futures
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))   # python3 -I leaves it out

import collect
from collect import Side
from compare import differences

FIELDS = ("name", "description", "pinned", "tags")


def listed(side):
    found, offset = {}, 0
    while True:
        page = side.api("GET", f"/dashboards/?limit=100&offset={offset}")
        found.update({one["id"]: one["name"] for one in page["results"]})
        offset += 100
        if not page.get("next"):
            return found


def source(query):
    """The query inside of what draws it."""
    while isinstance(query, dict) and isinstance(query.get("source"), dict) and query.get("kind") in ("InsightVizNode", "DataTableNode", "DataVisualizationNode"):
        query = query["source"]
    return query or {}


def shown(tile):
    """What somebody sees of a tile."""
    if tile.get("text"):
        return {"text": tile["text"].get("body")}
    insight = tile.get("insight")
    if not insight:
        return {"other": sorted(key for key in ("button_tile", "widget") if tile.get(key))}
    kind = source(insight.get("query")).get("kind")
    try:
        result = collect.tidy(kind, insight.get("result"))
    except (ValueError, TypeError, KeyError, AttributeError):
        result = insight.get("result")   # a kind that tidy does not know is compared as it is
    return {"name": insight.get("name"), "description": insight.get("description"), "query": kind, "result": result,
            **({"error": tile["error"]} if tile.get("error") else {})}


def opened(side, number):
    answer = side.api("GET", f"/dashboards/{number}/?refresh=force_blocking")
    tiles = {str(tile["id"]): {**shown(tile), "color": tile.get("color") or None, "layouts": tile.get("layouts") or {}} for tile in answer["tiles"]}
    return {**{field: answer.get(field) for field in FIELDS}, "tiles": tiles}


def compare(old, new, log=print):
    """(differences, tiles compared, tiles with something in them)"""
    wanted, there = listed(old), listed(new)
    found = [(f"dashboard {number} {name}", "there", "missing") for number, name in wanted.items() if number not in there]
    tiles = filled = 0

    def one(number):
        return [collect.attempt(lambda side=side: opened(side, number)) for side in (old, new)]

    numbers = [number for number in wanted if number in there]
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        for number, (before, after) in zip(numbers, pool.map(one, numbers)):
            title, here = f"dashboard {number} {wanted[number]}", list(differences(before, after))
            found += [(f"{title}: {path}", a, b) for path, a, b in here]
            tiles += len(before.get("tiles", ()))
            filled += sum(bool(tile.get("result") or tile.get("text")) for tile in before.get("tiles", {}).values())
            log(f"  {title}: {len(before.get('tiles', ()))} tiles, {len(here)} differences")
    return found, tiles, filled


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("old")
    parser.add_argument("new")
    parser.add_argument("--report", help="all differences as JSON")
    args = parser.parse_args()
    old, new = (Side(json.loads(pathlib.Path(path).read_text())) for path in (args.old, args.new))
    found, tiles, filled = compare(old, new)
    if args.report:
        pathlib.Path(args.report).write_text(json.dumps(found, ensure_ascii=False, indent=1), encoding="utf-8")
    for path, a, b in found[:40]:
        print(f"    {path}: {str(a)[:120]} | {str(b)[:120]}")
    print(f"DASHBOARDS {tiles} tiles compared, {filled} not empty, {len(found)} differences")
    # Nothing compared proves nothing.
    return bool(found) or not filled


if __name__ == "__main__":
    sys.exit(main())
