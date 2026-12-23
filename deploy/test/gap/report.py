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
for index, (action, begin, end) in enumerate(actions):
    # Until the next action begins.
    limit = min(end + 15000, actions[index + 1][1] - 500 if index + 1 < len(actions) else 1 << 62)
    print(f"\n{action}, {(end - begin) / 1000:.1f} s")
    print(f"{'way':16} {'failed':>6} {'for s':>6} {'slowest':>8}  {'node':>9} {'python':>9} {'js':>9}  answers")
    for name in names:
        here = [p for p in probes[name] if begin - 500 <= p[0] <= limit]
        bad = [p for p in here if p[1] != "200"]
        gap = (max(p[0] + p[2] for p in bad) - min(p[0] for p in bad)) / 1000 if bad else 0
        lost, when = [], []
        for sdk in ("node", "python", "js"):
            of = [n for n, at in sent[f"{name}-{sdk}"] if begin - 5000 <= at <= limit]
            lost.append(f"{sum(n not in stored[f'{name}-{sdk}'] for n in of)}/{len(of)}")
            missing = [at for n, at in sent[f"{name}-{sdk}"] if n in of and n not in stored[f"{name}-{sdk}"]]
            if missing: when.append(f"{sdk}: lost those of {(min(missing) - begin) / 1000:.1f} to {(max(missing) - begin) / 1000:.1f} s")
        kinds = collections.Counter(p[1] for p in bad)
        print(f"{name:16} {len(bad):6} {gap:6.1f} {max((p[2] for p in here), default=0) / 1000:8.1f}  {lost[0]:>9} {lost[1]:>9} {lost[2]:>9}  {dict(kinds)} {' '.join(when)}")
for way, rows in sorted(sent.items()):
    if not way.endswith("-closing"): continue
    missing = [at for n, at in rows if n not in stored[way]]
    print(f"\npages left right after an event, {way[:-8]}: {len(missing)} of {len(rows)} lost;", *[f"{name}: {sum(begin - 5000 <= at <= end + 15000 for at in missing)}" for name, begin, end in actions])
    if missing: print("  lost at, seconds after the first action began:", " ".join(f"{second}:{count}" for second, count in sorted(collections.Counter(int((at - actions[0][1]) // 1000) for at in missing).items())))
    print("  actions:", " ".join(f"{name} {(begin - actions[0][1]) // 1000}-{(end - actions[0][1]) // 1000}" for name, begin, end in actions))
lost = {way: sum(n not in stored[way] for n, _ in rows) for way, rows in sorted(sent.items()) if not way.endswith("-closing")}
print("\nlost in all:", {way: count for way, count in lost.items() if count} or "nothing")
print("stored twice:", dict(doubled) or "nothing")
