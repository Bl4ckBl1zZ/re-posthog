"""Lines of the clients, then what ClickHouse has. Usage: report.py <actions> <stored> <clients>...
Per action (`name begin end` in ms) and way: failed requests of the probe, the time
from the first to the last of them, the slowest answer, and events that were lost."""
import collections, sys

actions = [(name, int(begin), int(end)) for name, begin, end in (line.split() for line in open(sys.argv[1]))]
stored, doubled = collections.defaultdict(set), collections.Counter()
for line in open(sys.argv[2]):
    way, n, rows = line.split()
    stored[way].add(int(n))
    if int(rows) > 1: doubled[way] += 1
sent, probes, errors = collections.defaultdict(list), collections.defaultdict(list), collections.defaultdict(list)
for path in sys.argv[3:]:
    for line in open(path):
        kind, way, *rest = line.split()
        if kind == "sent": sent[way].append((int(rest[0]), int(rest[1])))
        elif kind == "probe": probes[way].append((int(rest[0]), rest[1], int(rest[2])))
        else: errors[way].append(int(rest[0]))
names = sorted(probes)
for action, begin, end in actions:
    print(f"\n{action}, {(end - begin) / 1000:.1f} s")
    print(f"{'way':16} {'failed':>6} {'for s':>6} {'slowest':>8}  {'node':>9} {'python':>9} {'js':>9}  answers")
    for name in names:
        # Until the next action would begin.
        here = [p for p in probes[name] if begin - 500 <= p[0] <= end + 15000]
        bad = [p for p in here if p[1] != "200"]
        gap = (max(p[0] + p[2] for p in bad) - min(p[0] for p in bad)) / 1000 if bad else 0
        lost, when = [], []
        for sdk in ("node", "python", "js"):
            of = [n for n, at in sent[f"{name}-{sdk}"] if begin - 5000 <= at <= end + 15000]
            lost.append(f"{sum(n not in stored[f'{name}-{sdk}'] for n in of)}/{len(of)}")
            missing = [at for n, at in sent[f"{name}-{sdk}"] if n in of and n not in stored[f"{name}-{sdk}"]]
            if missing: when.append(f"{sdk}: lost those of {(min(missing) - begin) / 1000:.1f} to {(max(missing) - begin) / 1000:.1f} s")
        kinds = collections.Counter(p[1] for p in bad)
        print(f"{name:16} {len(bad):6} {gap:6.1f} {max((p[2] for p in here), default=0) / 1000:8.1f}  {lost[0]:>9} {lost[1]:>9} {lost[2]:>9}  {dict(kinds)} {' '.join(when)}")
print("\nlost in all:", {way: sum(n not in stored[way] for n, _ in rows) for way, rows in sorted(sent.items()) if any(n not in stored[way] for n, _ in rows)} or "nothing")
print("stored twice:", dict(doubled) or "nothing")
