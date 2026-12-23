"""Compare two PostHog-like installations, or one with a stored snapshot.

    diff.py collect --to c.json -o answers.json.gz     send the traffic, read the answers
    diff.py compare a.json.gz b.json.gz                compare stored answers, a is the reference
    diff.py both --a a.json --b b.json                 both at once
    diff.py faults --to c.json                         prove that the runner finds faults

--to, --a and --b take a credentials file: base_url, project_id, token, api_key.
`collect` needs a project without earlier traffic of the same namespace.
Exit code 1: differences found.
"""

import argparse
import concurrent.futures
import json
import pathlib
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))   # python3 -I leaves it out

import compare as comparing
from collect import SECTIONS, Run, Side, load, save
from compare import errors
from faulty_proxy import FAULTS, Proxy

HERE = pathlib.Path(__file__).resolve().parent


def read(path):
    return json.loads(pathlib.Path(path).read_text())


def make_run(credentials, args, ns=None, base_url=None, label="", sections=None):
    return Run(Side(credentials, base_url), args.seed, args.events, ns or args.ns, sections or args.sections, args.users,
               log=lambda text: print(f"{label}{text}", flush=True))


def collect(credentials, args, label=""):
    return make_run(credentials, args, label=label).run()


def show(a, b, args):
    accepted = comparing.Accepted(pathlib.Path(args.accepted).read_text(encoding="utf-8"))
    failures, fine, notes = comparing.compare(a, b, accepted)
    for note in notes:
        print(f"note: {note}")
    for index, rule in enumerate(accepted.rules):
        if not accepted.used[index]:
            print(f"note: accepted difference not seen: {rule['path']}")
    if failures:
        print(comparing.report(failures))
    print(f"{len(failures)} differences, {fine} accepted")
    return failures


def recognised(fault, broken, failures):
    """Whether the differences are those of this fault, and not just any."""
    if any(comparing.is_error(side) for _, *sides in failures for side in sides):
        return False
    events = [(path.split("/", 2)[1:], a, b) for path, a, b in failures if path.startswith("events/")]
    numbers = {int(where[0].split()[0]) for where, _, _ in events}
    fields = {where[1] if len(where) > 1 else "" for where, _, _ in events}
    sections = {path.split("/")[0] for path, _, _ in failures}
    if fault == "none":
        return not failures
    if not broken:
        return False
    if fault == "swap":
        return any(path.startswith("persons/") and path.endswith("/distinct_ids") for path, _, _ in failures)
    if fault == "flag":
        return sections == {"flags"} and all(path.split("/")[2] == "pro" for path, _, _ in failures)
    whole = {"drop": "", "duplicate": "", "timestamp": "timestamp"}
    return numbers == set(broken) and (fields == {whole[fault]} if fault in whole else "properties/$browser" in fields)


def faults(args):
    """Each fault gets its own namespace in one project, next to a clean run."""
    credentials = read(args.to)
    sections = [name for name in args.sections if name in ("events", "persons", "groups", "flags", "queries")]
    wanted = [fault for fault in FAULTS if not args.only or fault == "none" or fault in args.only]
    proxies = [Proxy(credentials["base_url"], fault).__enter__() for fault in wanted]
    runs = [make_run(credentials, args, f"{index}~", proxy.url, f"  {proxy.fault}: ", sections) for index, proxy in enumerate(proxies, 1)]
    first = make_run(credentials, args, "0~", label="  ", sections=sections)
    for run in (first, *runs):
        run.flag_cohort   # before anything asks for a flag
    print("clean run")
    clean = first.run()
    missed = []

    def attempt(proxy, run):
        began = time.monotonic()
        answers = run.run()
        proxy.__exit__()
        return proxy.fault, proxy.broken, comparing.compare(clean, answers, comparing.Accepted(pathlib.Path(args.accepted).read_text(encoding="utf-8")))[0], time.monotonic() - began

    # They mostly wait, so a few at a time. The clean run came first, because it
    # creates the group types in a fixed order.
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        for fault, broken, failures, seconds in pool.map(attempt, proxies, runs):
            good = recognised(fault, broken, failures)
            if not good:
                missed.append(fault)
            print(f"{fault}: broke {len(broken)}, {len(failures)} differences, "
                  f"{'as it should be' if good else 'WRONG'}, {seconds:.0f} s", flush=True)
            if failures:
                print("    " + comparing.report(failures, 1).replace("\n", "\n    "), flush=True)
    print("every fault was found" if not missed else f"NOT as expected: {missed}")
    return missed


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("collect", "compare", "both", "faults"))
    parser.add_argument("files", nargs="*")
    parser.add_argument("--to")
    parser.add_argument("--a")
    parser.add_argument("--b")
    parser.add_argument("-o", "--output")
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--events", type=int, default=2000)
    parser.add_argument("--ns", default="r~", help="namespace, 2 characters; the first a letter or digit")
    parser.add_argument("--users", type=int, default=200, help="for how many users flags are asked")
    parser.add_argument("--sections", type=lambda text: text.split(","), default=list(SECTIONS), help=",".join(SECTIONS))
    parser.add_argument("--accepted", default=str(HERE / "accepted.toml"))
    parser.add_argument("--only", type=lambda text: text.split(","), help="faults to try")
    args = parser.parse_args()
    if unknown := set(args.sections) - set(SECTIONS):
        parser.error(f"unknown sections {unknown}")
    if args.command == "collect":
        if not (args.to and args.output):
            parser.error("collect needs --to and -o")
        answers = collect(read(args.to), args)
        save(answers, args.output)
        for path, text in errors(answers):
            print(f"could not ask {path}: {text}")
        return bool(list(errors(answers)))
    if args.command == "compare":
        if len(args.files) != 2:
            parser.error("compare needs two files")
        return bool(show(load(args.files[0]), load(args.files[1]), args))
    if args.command == "both":
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            sides = [pool.submit(collect, read(path), args, label=name) for path, name in ((args.a, "a"), (args.b, "b"))]
        return bool(show(*(side.result() for side in sides), args))
    return bool(faults(args))


if __name__ == "__main__":
    sys.exit(main())
