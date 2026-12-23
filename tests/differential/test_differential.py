"""Tests of the tools themselves, without a PostHog. About 5 s:

    python3 -I -m unittest discover -s tests/differential
"""

import collections
import gzip
import http.server
import json
import pathlib
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import compare
from collect import load
from diff import recognised
from faulty_proxy import Proxy
from traffic import Barrier, Traffic, iso


def batches(*args):
    return [item for item in Traffic(*args).requests() if not isinstance(item, Barrier)]


def events(*args):
    return [event for batch in batches(*args) for event in batch.events]


class TrafficTest(unittest.TestCase):
    def test_same_seed_same_requests(self):
        self.assertEqual(batches(1, 1500), batches(1, 1500))
        self.assertNotEqual(events(1, 1500), events(2, 1500))

    def test_size_and_numbers(self):
        for size in (1000, 5000):
            numbers = {event["properties"]["n"] for event in events(1, size)}
            self.assertEqual(numbers, set(range(size)))

    def test_only_the_repeated_batch_has_equal_uuids(self):
        count = collections.Counter(event["uuid"] for event in events(1, 1000))
        twice = {event["uuid"] for event in events(1, 1000) if event["event"] == "sent twice"}
        self.assertTrue(twice)
        self.assertEqual({uuid for uuid, times in count.items() if times > 1}, twice)

    def test_a_user_stays_in_one_stream_between_barriers(self):
        streams = collections.defaultdict(set)
        part = 0
        for item in Traffic(1, 5000).requests():
            if isinstance(item, Barrier):
                part += 1
                continue
            for event in item.events:
                streams[part, event["distinct_id"]].add(item.stream)
        self.assertFalse([key for key, used in streams.items() if len(used) > 1])

    def test_covers_what_it_promises(self):
        names = {event["event"] for event in events(1, 1000)}
        self.assertLessEqual({"$identify", "$create_alias", "$merge_dangerously", "$groupidentify", "$autocapture", "late",
                              "sent twice", "wrong clock", "far future", "long ago", "$set"}, names)
        text = json.dumps(events(1, 1000), ensure_ascii=False)
        for part in ("$process_person_profile", "$unset", "$set_once", "🦔", "日本語", "x" * 220):
            self.assertIn(part, text)

    def test_a_group_changes_once_between_barriers(self):
        seen = collections.Counter()
        part = 0
        for item in Traffic(1, 5000).requests():
            if isinstance(item, Barrier):
                part += 1
                continue
            seen.update((part, event["properties"]["$group_key"]) for event in item.events if event["event"] == "$groupidentify")
        self.assertEqual(set(seen.values()), {1})

    def test_a_merged_person_has_one_active_id(self):
        traffic = Traffic(1, 5000)
        gone, seen = set(), []
        for item in traffic.requests():
            if isinstance(item, Barrier):
                continue
            for event in item.events:
                if event["event"] == "$merge_dangerously":
                    gone.add(event["properties"]["alias"])
                elif event["distinct_id"] in gone:
                    seen.append(event)
        self.assertTrue(gone)
        self.assertEqual(seen, [])

    def test_time(self):
        self.assertEqual(iso(1_793_491_200_123), "2026-11-01T00:00:00.123Z")


def answers(**sections):
    return {"meta": {"seed": 1, "events": 10, "namespace": "r~", "sections": list(sections)}, **sections}


class CompareTest(unittest.TestCase):
    def check(self, a, b, rules=""):
        return compare.compare(answers(**a), answers(**b), compare.Accepted(rules))

    def test_equal(self):
        self.assertEqual(self.check({"events": {"1": {"a": [1, None, "ü"]}}}, {"events": {"1": {"a": [1, None, "ü"]}}})[0], [])

    def test_finds_each_kind(self):
        cases = [({"1": 1}, {}), ({}, {"1": 1}), ({"1": 1}, {"1": "1"}), ({"1": True}, {"1": 1}), ({"1": None}, {"1": ""}),
                 ({"1": [1, 2]}, {"1": [1, 3]}), ({"1": [1, 2]}, {"1": [1]}), ({"1": 0.1}, {"1": 0.2}), ({"1": {"x": 1}}, {"1": {"x": 1, "y": None}})]
        for a, b in cases:
            with self.subTest(a=a, b=b):
                self.assertEqual(len(self.check({"events": a}, {"events": b})[0]), 1)

    def test_tolerances(self):
        self.assertEqual(self.check({"q": {"1": 0.1 + 0.2}}, {"q": {"1": 0.3}})[0], [])
        near, far = {"after_sending": -60.0}, {"after_sending": -3600.0}
        self.assertEqual(self.check({"e": {"1": near}}, {"e": {"1": {"after_sending": -58.0}}})[0], [])
        self.assertEqual(len(self.check({"e": {"1": near}}, {"e": {"1": far}})[0]), 1)

    def test_accepted(self):
        rule = '[[accept]]\npath = "events/*/$lib"\na = "x"\nreason = "a long enough reason"'
        failures, fine, _ = self.check({"events": {"1": {"$lib": "x"}, "2": {"$lib": "z"}}}, {"events": {"1": {}, "2": {}}}, rule)
        self.assertEqual((len(failures), fine), (1, 1))

    def test_accepted_only_when_present(self):
        rule = '[[accept]]\npath = "p/*/$url"\npresent = true\nreason = "a long enough reason"'
        self.assertEqual(self.check({"p": {"1": {"$url": "x"}}}, {"p": {"1": {"$url": "y"}}}, rule)[:2], ([], 1))
        self.assertEqual(len(self.check({"p": {"1": {"$url": "x"}}}, {"p": {"1": {}}}, rule)[0]), 1)

    def test_an_error_never_passes(self):
        error = {"queries": {"x": {"error": "404"}}}
        rule = '[[accept]]\npath = "queries/x"\nreason = "a long enough reason"'
        self.assertEqual(len(self.check(error, error, rule)[0]), 1)
        self.assertEqual(len(self.check(error, {"queries": {"x": [1]}}, rule)[0]), 1)

    def test_refuses_careless_rules(self):
        for rule in ('path = "*"\nreason = "a long enough reason"', 'path = "events/1"\nreason = "ok"', 'path = "e"\nreason = "a long enough reason"\ntypo = 1'):
            with self.assertRaises(ValueError):
                compare.Accepted("[[accept]]\n" + rule)

    def test_refuses_different_traffic(self):
        other = answers(events={})
        other["meta"]["seed"] = 2
        with self.assertRaises(ValueError):
            compare.compare(answers(events={}), other)

    def test_report_is_small(self):
        failures = [(f"events/{n} x/properties/$browser", "a" * 500, "b") for n in range(1000)]
        text = compare.report(failures)
        self.assertLess(len(text), 2500)
        self.assertIn("995 more", text)


class RecognisedTest(unittest.TestCase):
    def test_only_the_right_differences_count(self):
        drop = [("events/97 $pageview", {}, compare.MISSING), ("queries/x/0/1", 1, 2)]
        self.assertTrue(recognised("drop", [97], drop))
        self.assertFalse(recognised("drop", [97, 194], drop))          # one was not found
        self.assertFalse(recognised("drop", [97], drop + [("events/98 $pageview", {}, compare.MISSING)]))
        self.assertFalse(recognised("drop", [97], [("queries/x/0/1", 1, 2)]))
        self.assertFalse(recognised("timestamp", [97], drop))
        self.assertTrue(recognised("none", [], []))
        self.assertFalse(recognised("none", [], drop))
        self.assertTrue(recognised("flag", ["7_pro"], [("flags/user-1/pro/0", True, False)]))
        self.assertFalse(recognised("flag", ["7_pro"], [("flags/user-1/regex/0", True, False)]))
        self.assertFalse(recognised("flag", ["7_pro"], [("flags", {"error": "x"}, {"error": "x"})]))


class AcceptedFileTest(unittest.TestCase):
    def test_the_real_file_is_valid(self):
        compare.Accepted(pathlib.Path(__file__).with_name("accepted.toml").read_text(encoding="utf-8"))


class CommandTest(unittest.TestCase):
    """The command as it is really called."""

    def test_compare(self):
        with tempfile.TemporaryDirectory() as folder:
            for name, value in (("a", 1), ("b", 2)):
                pathlib.Path(folder, name).write_text(json.dumps(answers(events={"1 x": {"timestamp": value}})))
            run = lambda a, b: subprocess.run([sys.executable, "-I", str(pathlib.Path(__file__).with_name("diff.py")), "compare",
                                               f"{folder}/{a}", f"{folder}/{b}"], capture_output=True, text=True)
            self.assertEqual(run("a", "a").returncode, 0, run("a", "a").stderr)
            different = run("a", "b")
            self.assertEqual(different.returncode, 1, different.stderr)
            self.assertIn("events: timestamp  (1)", different.stdout)


class ProxyTest(unittest.TestCase):
    def setUp(self):
        received = self.received = []

        class Sink(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"]))
                if self.headers.get("Content-Encoding") == "gzip":
                    body = gzip.decompress(body)
                received.extend(json.loads(body)["batch"])
                self.send_response(200)
                self.send_header("Content-Length", "2")
                self.end_headers()
                self.wfile.write(b"{}")

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Sink)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def send(self, fault, wanted=lambda event: True):
        self.received.clear()
        with Proxy(f"http://127.0.0.1:{self.server.server_address[1]}", fault) as proxy:
            proxy.wait_and_send = lambda body: self.received.extend(body["batch"])
            for batch in batches(1, 1000):
                if batch.clock_error is not None:
                    continue
                body = gzip.compress(json.dumps({"api_key": "t", "batch": list(filter(wanted, batch.events))}).encode())
                request = urllib.request.Request(proxy.url + batch.path, data=body, headers={"Content-Encoding": "gzip"})
                urllib.request.urlopen(request).read()
            return list(self.received), proxy.broken

    def test_faults(self):
        clean, broken = self.send("none")
        self.assertEqual(broken, [])
        self.assertEqual(clean, [event for batch in batches(1, 1000) if batch.clock_error is None for event in batch.events])
        numbers = lambda sent: [event["properties"]["n"] for event in sent]

        sent, broken = self.send("drop")
        self.assertTrue(broken)
        self.assertEqual(numbers(sent), [n for n in numbers(clean) if n not in broken])

        sent, broken = self.send("duplicate")
        self.assertEqual(len(sent), len(clean) + len(broken))
        self.assertEqual(len({event["uuid"] for event in sent}), len({event["uuid"] for event in clean}) + len(broken))

        for fault, field in (("timestamp", "timestamp"), ("property", "properties")):
            sent, broken = self.send(fault)
            self.assertEqual([a["properties"]["n"] for a, b in zip(clean, sent) if a[field] != b[field]], broken)

    def test_swap(self):
        shared = lambda event: "~shared-" in str(event["properties"].get("$anon_distinct_id"))
        clean, _ = self.send("none", shared)
        sent, broken = self.send("swap", shared)
        order = lambda sent, anon: [event["distinct_id"] for event in sent if event["properties"]["$anon_distinct_id"] == anon]
        self.assertTrue(broken)
        for anon in {event["properties"]["$anon_distinct_id"] for event in clean}:
            self.assertEqual(order(sent, anon), order(clean, anon)[::-1])


class SnapshotTest(unittest.TestCase):
    def test_stored_snapshots_are_readable_and_equal_themselves(self):
        found = sorted((pathlib.Path(__file__).parent / "snapshots").glob("*.json.gz"))
        for path in found:
            with self.subTest(path.name):
                stored = load(path)
                self.assertEqual(compare.compare(stored, stored)[0], [])
                self.assertNotIn('{"error": "', json.dumps(stored))
                self.assertTrue(all(stored[section] for section in stored["meta"]["sections"]))
                # The traffic must still be the one the snapshot was made with.
                traffic = Traffic(stored["meta"]["seed"], stored["meta"]["events"], stored["meta"]["namespace"])
                names = {f"{event['properties']['n']} {event['event']}" for batch in traffic.requests()
                         if not isinstance(batch, Barrier) for event in batch.events}
                self.assertEqual(set(stored["events"]), names)


if __name__ == "__main__":
    unittest.main()
