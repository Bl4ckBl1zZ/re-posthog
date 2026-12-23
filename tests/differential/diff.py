"""Compare two PostHog-like installations, or one with a stored snapshot.

    diff.py collect --to c.json -o answers.json.gz     send the traffic, read the answers
    diff.py compare a.json.gz b.json.gz                compare stored answers, a is the reference
    diff.py both --a a.json --b b.json                 both at once
    diff.py faults --to c.json                         prove that the runner finds faults

--to, --a and --b take a credentials file: base_url, project_id, token, api_key.
The addresses must be on this machine, or be named with --allow-remote. `collect`
needs a project without events; --shared-project allows other namespaces.
Exit code 1: differences found, or answers missing. Both files of `compare` must
have all sections, or those named with --sections, and are also checked against
what traffic.py sends.
"""

import argparse
import concurrent.futures
import json
import pathlib
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))   # python3 -I leaves it out

import check
import compare as comparing
from collect import ALL, SECTIONS, Gone, Run, Side, load, save
from compare import errors
from faulty_proxy import FAULTS, Proxy

HERE = pathlib.Path(__file__).resolve().parent


def read(path):
    return json.loads(pathlib.Path(path).read_text())


def make_run(credentials, args, ns=None, base_url=None, label="", sections=None, shared=None):
    return Run(Side(credentials, base_url, args.allow_remote), args.seed, args.events, ns or args.ns,
               sections or args.sections or SECTIONS, args.users,
               log=lambda text: print(f"{label}{text}", flush=True), shared=args.shared_project if shared is None else shared, kind=args.kind, parts=args.parts, loaded=args.loaded)


def collect(credentials, args, label=""):
    return make_run(credentials, args, label=label).run(args.stage)


def judge(a, b, accepted_text, sections=None):
    """(failures, accepted count, notes, questions counted): each side against what was
    sent, then both against each other."""
    sections = sections or SECTIONS
    seed, events, kind = a["meta"]["seed"], a["meta"]["events"], a["meta"].get("kind", "plain")
    spaces = [side["meta"]["namespace"] for side in (a, b)]
    accepted = comparing.Accepted(accepted_text, check.Expected(seed, events, spaces[0], strip=spaces[0] != spaces[1], kind=kind))
    failures, fine, notes = comparing.compare(a, b, accepted, sections)
    counted = comparing.tally({name: a[name] for name in sections if name in a}, failures, accepted)
    sent = {ns: check.Expected(seed, events, ns, kind=kind) for ns in set(spaces)}
    failures += [found for side, label in ((a, "a"), (b, "b")) for found in check.problems(side, sent[side["meta"]["namespace"]], sections, label)]
    notes += [f"accepted difference not seen: {rule['path']}" for index, rule in enumerate(accepted.rules)
              if not accepted.used[index] and rule["path"].split("/")[0] in sections]
    return failures, fine, notes, counted


def show(a, b, args):
    if a["meta"].get("run") == b["meta"].get("run"):
        print("both are the same recording, that proves nothing")
        return True
    if a["meta"].get("kind", "plain") != "plain":   # its sections are never the usual ones
        args.sections = args.sections or a["meta"]["sections"]
    failures, fine, notes, counted = judge(a, b, pathlib.Path(args.accepted).read_text(encoding="utf-8"), args.sections)
    if args.only:
        failures = [found for found in failures if any(word in found[0] for word in args.only)]
        notes.append(f"only {', '.join(args.only)}")
    for note in notes:
        print(f"note: {note}")
    if failures:
        print(comparing.report(failures))
    print("\n".join(counted))
    print(f"{len(failures)} differences, {fine} accepted, in {', '.join(args.sections or SECTIONS)}")
    return failures


def recognised(fault, broken, failures):
    """Whether the differences are those of this fault, and not just any."""
    if any(comparing.has_error(side) for _, *sides in failures for side in sides):
        return False
    events = [(path.split("/", 2)[1:], a, b) for path, a, b in failures if path.startswith("events/") and path[7].isdigit()]
    numbers = {int(where[0].split()[0]) for where, _, _ in events}
    fields = {where[1] if len(where) > 1 else "" for where, _, _ in events}
    sections = {path.split("/")[0] for path, _, _ in failures}
    if fault == "none":
        return not failures
    if not broken:
        return False
    if fault == "swap":
        return any(path.startswith("persons/") and "/distinct_ids" in path for path, _, _ in failures)
    if fault == "flag":
        return sections == {"flags"} and all(path.split("/")[2] == "pro" for path, _, _ in failures)
    whole = {"drop": "", "duplicate": "", "timestamp": "timestamp"}
    return numbers == set(broken) and (fields == {whole[fault]} if fault in whole else "properties/$browser" in fields)


def faults(args):
    """Each fault gets its own namespace in one project, next to a clean run."""
    credentials = read(args.to)
    sections = [name for name in args.sections or SECTIONS if name in ("events", "persons", "groups", "flags", "queries")]
    wanted = [fault for fault in FAULTS if not args.only or fault == "none" or fault in args.only]
    proxies = [Proxy(credentials["base_url"], fault).__enter__() for fault in wanted]
    runs = [make_run(credentials, args, f"{index}~", proxy.url, f"  {proxy.fault}: ", sections, True) for index, proxy in enumerate(proxies, 1)]
    first = make_run(credentials, args, "0~", label="  ", sections=sections, shared=True)
    for run in (first, *runs):
        run.flag_cohort   # before anything asks for a flag
    print("clean run")
    clean = first.run()
    if found := list(check.problems(clean, check.Expected(args.seed, args.events, "0~"), sections, "clean run")):
        print(comparing.report(found))
        return ["clean run"]
    expected = check.Expected(args.seed, args.events, "0~", strip=True)
    missed = []

    def attempt(proxy, run):
        began = time.monotonic()
        answers = run.run()
        proxy.__exit__()
        accepted = comparing.Accepted(pathlib.Path(args.accepted).read_text(encoding="utf-8"), expected)
        return proxy.fault, proxy.broken, comparing.compare(clean, answers, accepted, sections)[0], time.monotonic() - began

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
    parser.add_argument("--kind", choices=("plain", "mixed", "full"), default="plain", help="traffic.py, mixed.py or full.py")
    parser.add_argument("--sections", type=lambda text: text.split(","), help=f"{','.join(SECTIONS)}, and only when named: more,zone,wide,random,people,web,experiments,sql,ai,errors,bots,replays,asked,logs")
    parser.add_argument("--allow-remote", metavar="HOST", help="send to this host although it is not this machine")
    parser.add_argument("--shared-project", action="store_true", help="the project has events of other namespaces")
    parser.add_argument("--parts", metavar="FOLDER", help="collect: keep each part here, and go on with those that are there")
    parser.add_argument("--stage", choices=("load", "prepare", "ask"), help="collect --parts: only so far; the last one writes the output")
    parser.add_argument("--loaded", action="store_true", help="collect: the events are in the project already, only ask")
    parser.add_argument("--like", help="collect: seed, events, namespace and sections of this recording")
    parser.add_argument("--accepted", default=str(HERE / "accepted.toml"))
    parser.add_argument("--only", type=lambda text: text.split(","), help="faults: which to try; compare: only paths with one of these words, like funnel")
    args = parser.parse_args()
    if unknown := set(args.sections or ()) - set(ALL):
        parser.error(f"unknown sections {unknown}")
    if args.parts and args.command != "collect" or args.stage and not args.parts:
        parser.error("--parts is for collect, and --stage needs --parts")
    if args.command == "collect":
        if not (args.to and args.output):
            parser.error("collect needs --to and -o")
        if args.like:
            like = load(args.like)["meta"]
            args.seed, args.events, args.ns, args.users = like["seed"], like["events"], like["namespace"], like["users"]
            args.kind = like.get("kind", "plain")
            args.sections = args.sections or like["sections"]
        pathlib.Path(args.output).unlink(missing_ok=True)   # an old answer must not pass for a new one
        try:
            answers = collect(read(args.to), args)
        except Gone as error:
            print(f"stopped: {error}")
            return 3
        if answers is None:
            return 0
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
