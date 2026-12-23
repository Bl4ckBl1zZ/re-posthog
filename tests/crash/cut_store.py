"""Cuts the disks while the app stores a batch of recordings.

The app writes down durably that a batch begins, and at its end that it is stored: see
crates/capture/src/disk_log/positions.rs. That tells from outside when a store runs.

cut_store.py read <positions>
cut_store.py cut <positions> <files> <delay in s> <frozen 0|1> <3 cgroups> <3 disks>
"""
import fcntl
import json
import os
import random
import struct
import sys
import time


def state(path):
    """Of the reader that stores: where it is, and the end of the batch that it has begun."""
    with open(path, "rb") as file:
        data = file.read()
    best = None
    for start in (0, 16384):
        copy = data[start : start + 4096]
        if copy[:8] != b"logpos01":
            continue
        at, found = 34, {}
        for _ in range(copy[33]):
            name = copy[at + 1 : at + 1 + copy[at]].decode()
            end = at + 1 + copy[at]
            committed, has, prepared = struct.unpack_from("<QBQ", copy, end)
            found[name] = (committed, prepared if has else None)
            at = end + 18 + copy[end + 17]
        sequence = struct.unpack_from("<Q", copy, 8)[0]
        if "ingest" in found and (best is None or sequence > best[0]):
            best = (sequence, *found["ingest"])
    return best and best[1:]


def files(folder, since):
    """Names of the files that were made after this time."""
    names = []
    for root, _, inside in os.walk(folder):
        for name in inside:
            try:
                if os.stat(os.path.join(root, name)).st_mtime >= since:
                    names.append(name)
            except FileNotFoundError:
                pass
    return names


if sys.argv[1] == "read":
    print(json.dumps({"durable": state(sys.argv[2])}))
    sys.exit()

positions, folder, delay, frozen = sys.argv[2], sys.argv[3], float(sys.argv[4]), sys.argv[5] == "1"
groups, disks = sys.argv[6:9], [os.open(path, os.O_RDONLY) for path in sys.argv[9:12]]
began = time.monotonic()
# A batch that runs already does not count: its beginning is unknown.
before = state(positions)
while True:
    now = state(positions)
    if now and now[1] is not None and (before is None or before[1] is None or now != before):
        break
    before = now
    if time.monotonic() - began > 90:
        sys.exit("no store of recordings began within 90 s")
    time.sleep(0.0005)
start, wall, batch = time.monotonic(), time.time(), now
took = None
while (left := start + delay - time.monotonic()) > 0:
    if took is None and state(positions) != batch:
        took = time.monotonic() - start
    time.sleep(min(left, 0.001))
if frozen:
    for path in groups:
        with open(path + "/cgroup.freeze", "w") as file:
            file.write("1")
    time.sleep(0.001)
# Before the cut, since a dead disk lists nothing.
names = files(folder, wall - 0.01)
cut, at = state(positions), time.monotonic() - start
if not frozen:
    random.shuffle(disks)
for disk in disks:
    fcntl.ioctl(disk, 0x8004587D, struct.pack("I", 2))
    if not frozen:
        time.sleep(random.random() * 0.01)
print(json.dumps({"batch": batch, "at_cut": cut, "after": at, "stored_after": took, "files": names}))
