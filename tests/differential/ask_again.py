"""Asks the questions of the pages of logs, traces and recordings again that the reference
refused in tests/reference/window, and puts the answers into its files.

    python3 -I ask_again.py CREDENTIALS FOLDER

FOLDER is that of the window. The other answers stay. Exit code 1: one is still refused.
"""

import json
import pathlib
import sys
import types

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))   # python3 -I leaves it out

import logs_section
import pages
from collect import Side, load, save
from compare import is_refused


def fill(answers, ask, log=print):
    """`ask` has a function for each name. Returns the names that are still refused."""
    left = []
    for name in [name for name, answer in answers.items() if is_refused(answer)]:
        try:
            answers[name] = ask[name]()
            log(f"  {name}: answered")
        except Exception as error:
            answers[name], left = {"refused": f"{type(error).__name__}: {error}"[:500]}, [*left, name]
            log(f"  {name}: refused, {answers[name]['refused'][:300]}")
    return left


def main(credentials, folder):
    side, folder, left = Side(json.loads(pathlib.Path(credentials).read_text(encoding="utf-8"))), pathlib.Path(folder), []
    logs = load(folder / "logs.json.gz")
    asker = logs_section.Ask(side, load(folder / "logs" / "logs-sent.json.gz"))
    left += fill(logs["logs"], {name: lambda question=question: question(asker) for name, question in logs_section.questions().items()})
    save(logs, folder / "logs.json.gz")
    full = load(folder / "full.json.gz")
    page = pages.Pages(types.SimpleNamespace(side=side, ns=full["meta"]["namespace"]), None)
    left += fill(full["replays"], {f"list by {order}": lambda order=order: page.recordings(order) for order in pages.ORDERS})
    save(full, folder / "full.json.gz")
    print(f"ASKED AGAIN, still refused: {left}")
    return 1 if left else 0


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
