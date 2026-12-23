"""Tests of the tools themselves, without a PostHog. About 20 s:

    python3 -I -m unittest discover -s tests/differential
"""

import collections
import copy
import gzip
import http.server
import itertools
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.request
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import ask_again
import check
import compare
import dashboards
from broad import Broad, point_of
import collect
from collect import Gone, Run, Side, load, save, tidy
from diff import judge, recognised
from faulty_proxy import Proxy
import full
import logs_section
import moved_issues
import pages
from traffic import DAY_MS, FULL, SAMPLE, Barrier, Traffic, iso, selected, traffic_of
import web_analytics
import wide
from wide import NO_IDS

HERE = pathlib.Path(__file__).resolve().parent
ACCEPTED = (HERE / "accepted.toml").read_text(encoding="utf-8")
SNAPSHOTS = sorted((HERE / "snapshots").glob("*.json.gz"))
LOCAL = {"base_url": "http://127.0.0.1:9", "project_id": 1, "token": "t", "api_key": "k"}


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

    def test_which_events_are_read_one_by_one(self):
        self.assertTrue(all(selected(n, 60_000) for n in range(60_000)))
        self.assertEqual(sum(selected(n, 1_000_000) for n in range(1_000_000)), FULL + (1_000_000 - FULL) // 20)
        self.assertLess(sum(selected(n, 1_000_000) for n in range(1_000_000)), FULL + SAMPLE)

    def test_time(self):
        self.assertEqual(iso(1_793_491_200_123), "2026-11-01T00:00:00.123Z")


def answers(**sections):
    return {"meta": {"seed": 1, "events": 10, "namespace": "r~", "sections": list(sections)}, **sections}


class FullTest(unittest.TestCase):
    """The traffic of full.py."""

    @classmethod
    def setUpClass(cls):
        cls.traffic = traffic_of("full", 5, 6000, "v~")
        cls.items = list(cls.traffic.requests())
        cls.events = [event for item in cls.items if not isinstance(item, Barrier) for event in item.events]

    def test_covers_what_it_promises(self):
        count = collections.Counter(event["event"] for event in self.events)
        for name in ("$ai_generation", "$ai_trace", "$ai_span", "$ai_embedding", "$ai_metric", "$ai_feedback", "$http_log", "$exception"):
            self.assertGreater(count[name], 20, name)
        self.assertEqual({event["properties"]["kind of error"] for event in self.events if event["event"] == "$exception"}, full.errors().keys())
        self.assertLessEqual({*full.BOT_AGENTS, ""}, {event["properties"].get("$raw_user_agent") for event in self.events})
        calls = [event["properties"] for event in self.events if event["event"] == "$ai_generation"]
        self.assertEqual({call["$ai_model"] for call in calls}, {model for _, model in full.MODELS})
        for name in ("$ai_is_error", "$ai_total_cost_usd", "$ai_input_token_price", "$ai_cache_read_input_tokens", "$ai_session_id"):
            self.assertTrue(any(name in call for call in calls), name)

    def test_old_texts_and_the_future_are_avoided(self):
        first, last = iso(self.traffic.start + full.LATER - DAY_MS), "2026-12-21"
        times = [check.in_utc(event["timestamp"]) for event in self.events if event["event"].startswith("$ai_") or event["event"] == "$exception"]
        self.assertTrue(times)
        self.assertFalse([time for time in times if not first <= time < last])

    def test_each_issue_begins_alone(self):
        seen = set()
        for item in self.items:
            if isinstance(item, Barrier):
                continue
            new = {event["properties"]["kind of error"] for event in item.events if event["event"] == "$exception"} - seen
            if new:
                self.assertEqual(len(item.events), 1, new)
            seen |= new

    def test_one_program_at_a_time_for_a_person(self):
        """AI events, exceptions and the others arrive at their own pace."""
        part, kinds = 0, collections.defaultdict(set)
        for item in self.items:
            if isinstance(item, Barrier):
                part += 1
                continue
            for event in item.events:
                kinds[part, event["distinct_id"]].add("ai" if event["event"].startswith("$ai_") else "error" if event["event"] == "$exception" else "event")
        self.assertFalse([key for key, found in kinds.items() if len(found) > 1])

    def test_recordings_are_the_same_but_for_their_time(self):
        recordings = self.traffic.recordings()
        self.assertGreater(len(recordings), 20)
        self.assertEqual([one.parts for one in recordings], [one.parts for one in traffic_of("full", 5, 6000, "v~").recordings()])
        self.assertLessEqual({one.user.id for one in recordings}, {event["distinct_id"] for event in self.events})
        now = 1_798_000_000_000
        for one in recordings:
            session, sent = one.requests(now)
            times = [item["timestamp"] for event in sent for item in event["properties"]["$snapshot_data"]]
            self.assertGreater(min(times), now - 6 * DAY_MS)
            self.assertLess(max(times), now)
            self.assertEqual({event["properties"]["$session_id"] for event in sent}, {session})


class PagesTest(unittest.TestCase):
    def make(self, posthog):
        side = Side({**LOCAL, "clickhouse_url": "http://127.0.0.1:9", **({"product": "posthog"} if posthog else {})})
        run = Run(side, 5, 6000, "v~", log=lambda _: None, sections=pages.PAGES, kind="full")
        side.check, side.set_team, side.call = lambda: None, lambda **_: None, lambda *_: {}
        return pages.Pages(run, Broad(run, {"v~a": "p-1", "v~b": "p-1"}))

    def test_names_are_those_of_the_answers(self):
        for posthog in (True, False):
            shown = self.make(posthog)

            def api(method, path, body=None, tries=5):
                if path.startswith("/session_recordings"):
                    return {"results": []}
                return {"results": [], "columns": [], "types": []}

            shown.side.api = api
            for section in pages.PAGES:
                self.assertEqual(getattr(shown, section)().keys(), pages.names(section), section)

    def test_issues_of_both_sides_have_one_form(self):
        counted = {"occurrences": 3, "users": 2, "sessions": 1, "volume_buckets": [{"label": "x", "value": 3}]}
        first = {"id": "1", "name": "A", "description": "b", "status": "active", "first_seen": "2026-12-06T00:00:00Z", "last_seen": "2026-12-07 01:00:00+01:00",
                 "library": "web", "source": "a.py", "function": "f", "aggregations": counted}
        second = {**first, "id": "2", "name": "C"}
        asked = []

        def api(method, path, body=None, tries=5):
            asked.append((path, body))
            if path.endswith("/numbers"):
                return {"breakdowns": {"$os": [{"value": "x", "count": 1}, {"value": "y", "count": 2}]}}
            if (body.get("query") or {}).get("kind") == "ErrorTrackingBreakdownsQuery":
                return {"results": {"$os": {"values": [{"value": "y", "count": 2}, {"value": "x", "count": 1}], "total_count": 3}}}
            return {"results": [first, second] if len(asked) % 2 else [second, first]}

        found = []
        for posthog in (True, False):
            shown = self.make(posthog)
            shown.side.api = api
            found.append((shown.issues(pages.issue_lists("v~")["active"]), shown.issue("1")))
        self.assertEqual(*found)
        self.assertEqual([row["issue"] for row in found[0][0][0]["rows"]], ["C: b", "A: b"])
        self.assertEqual(found[0][1]["$os"], [["y", 2], ["x", 1]])
        self.assertEqual({path for path, _ in asked}, {"/query/", "/error_tracking/issues/query", "/error_tracking/issues/1/numbers"})

    def test_people_have_their_name(self):
        shown = self.make(True)
        shown.broad.ask = lambda _: {"results": [{"id": "t", "person": {"uuid": "p-1", "distinct_id": "v~b"}, "events": [{"id": "e", "properties": {"x": 1}}]}]}
        self.assertEqual(shown.traces({})["rows"], [{"id": "t", "who": "v~a", "events": [{"id": "e", "properties": {"x": 1}}]}])


class AskAgainTest(unittest.TestCase):
    def test_only_what_was_refused(self):
        answers = {"a": {"refused": "x"}, "b": 1, "c": {"refused": "y"}}
        ask = {"a": lambda: 7, "b": lambda: self.fail("it has an answer"), "c": lambda: {}["nothing"]}
        self.assertEqual(ask_again.fill(answers, ask, log=lambda text: None), ["c"])
        self.assertEqual((answers["a"], answers["b"]), (7, 1))
        self.assertIn("KeyError", answers["c"]["refused"])

    def test_it_knows_every_question_that_was_refused(self):
        for name, section, known in (("seed5-6000-logs", "logs", logs_section.questions()), ("seed5-6000-full", "replays", pages.names("replays"))):
            answers = load(HERE / "snapshots" / f"{name}.json.gz")[section]
            self.assertLessEqual({one for one, answer in answers.items() if compare.is_refused(answer)}, set(known))


class MovedIssuesTest(unittest.TestCase):
    def test_another_issue_is_found(self):
        old = {name: [f"issue {name}", "a" * 128] for name in moved_issues.kinds()}
        self.assertEqual(list(moved_issues.problems(old, copy.deepcopy(old))), [])
        new = {**old, "browser": ["another", "b" * 128]}
        del new["chain"]
        found = list(moved_issues.problems(old, new))
        self.assertEqual(len(found), 2)
        self.assertIn("nothing arrived at the new server", " ".join(found))
        self.assertIn("another after", " ".join(found))

    def test_the_two_batches_differ_only_where_it_must_not_matter(self):
        (first, before), (second, after) = moved_issues.batch("before"), moved_issues.batch("after")
        self.assertNotEqual(first, second)
        lists = [{one["properties"]["kind of error"]: one["properties"]["$exception_list"] for one in events} for events in (before, after)]
        self.assertEqual(lists[0]["no stack, words"], lists[1]["no stack, words"])
        self.assertNotEqual(lists[0], lists[1])

    def test_the_uploaded_file(self):
        data = moved_issues.packed("a", "bc")
        self.assertTrue(data.startswith(b"posthog_error_tracking\x02\0\0\0\x02\0\0\0\x01\x28\xb5\x2f\xfd"))
        self.assertTrue(data.endswith(b"\x01" + bytes(7) + b"a\x02" + bytes(7) + b"bc"))


class DashboardsTest(unittest.TestCase):
    """Dashboards after a move."""

    def side(self, change=lambda tiles: None, there=(1, 2)):
        query = {"kind": "InsightVizNode", "source": {"kind": "TrendsQuery"}}
        tiles = [{"id": 7, "color": None, "layouts": {"sm": {"x": 1}}, "insight": {"id": 3, "name": "a", "query": query, "result": [{"label": "l", "data": [1, 2], "persons_urls": ["/x"]}]}},
                 {"id": 8, "text": {"body": "hello"}}, {"id": 9, "insight": {"name": "sql", "query": {"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery"}}, "result": [[1]]}}]
        change(tiles)

        def api(method, path, body=None, tries=5):
            if "limit" in path:
                return {"results": [{"id": number, "name": f"board {number}"} for number in there]}
            return {"name": "board", "tiles": tiles}

        side = Side(LOCAL)
        side.api = api
        return side

    def found(self, *sides):
        return dashboards.compare(*sides, log=lambda _: None)

    def test_equal(self):
        self.assertEqual(self.found(self.side(), self.side(lambda tiles: tiles[0]["insight"]["result"][0].pop("persons_urls"))), ([], 6, 6))

    def test_finds(self):
        cases = {"a number": lambda tiles: tiles[0]["insight"]["result"][0]["data"].__setitem__(1, 3), "a tile": lambda tiles: tiles.pop(), "a text": lambda tiles: tiles[1]["text"].update(body="x"),
                 "a name": lambda tiles: tiles[0]["insight"].update(name="b"), "a place": lambda tiles: tiles[0]["layouts"]["sm"].update(x=2),
                 "a table": lambda tiles: tiles[2]["insight"].update(result=[[2]]), "no answer": lambda tiles: tiles[0]["insight"].update(result=None)}
        for name, change in cases.items():
            with self.subTest(name):
                self.assertTrue(self.found(self.side(), self.side(change))[0])
        self.assertEqual(self.found(self.side(), self.side(there=(1,)))[0], [("dashboard 2 board 2", "there", "missing")])

    def test_both_failing_is_a_difference(self):
        def broken():
            side = self.side()
            whole = side.api
            side.api = lambda method, path, *more: whole(method, path) if "limit" in path else (_ for _ in ()).throw(RuntimeError("500"))
            return side
        self.assertTrue(self.found(broken(), broken())[0])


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
        for a, b in (({"after_sending": 0.0}, {"after_sending": 59.0}), (1793491200.0, 1793491201.5), (True, 1.0), (4739.1812563, 4739.181256)):
            self.assertEqual(len(self.check({"e": {"1": a}}, {"e": {"1": b}})[0]), 1, (a, b))

    def test_accepted(self):
        rule = '[[accept]]\npath = "events/*/$lib"\na = "x"\nreason = "a long enough reason"'
        failures, fine, _ = self.check({"events": {"1": {"$lib": "x"}, "2": {"$lib": "z"}}}, {"events": {"1": {}, "2": {}}}, rule)
        self.assertEqual((len(failures), fine), (1, 1))

    def test_accepted_numbers_and_times(self):
        rules = compare.Accepted('[[accept]]\npath = "more/*/n"\nnear = 1e-7\nreason = "a long enough reason"\n'
                                 '[[accept]]\npath = "persons/*/t"\ncut = true\nreason = "a long enough reason"')
        for path, a, b, fine in (("more/x/n", 40.75349998474121, 40.7535, True), ("more/x/n", 40.754, 40.7535, False),
                                 ("more/x/n", None, 40.7535, False),
                                 ("persons/x/t", "2026-11-10T17:21:12.000+00:00", "2026-11-10T17:21:12.860+00:00", True),
                                 ("persons/x/t", "2026-11-10T17:21:13.000+00:00", "2026-11-10T17:21:12.860+00:00", False),
                                 ("persons/x/t", "2026-11-10T17:21:12.860+00:00", "2026-11-10T17:21:12.000+00:00", False),
                                 ("persons/x/t", "2026-11-10T17:21:12Z", "2026-11-10T17:21:12.860000Z", True),
                                 ("persons/x/t", "2026-11-10T17:21:13Z", "2026-11-10T17:21:12.860000Z", False),
                                 ("persons/x/t", "2026-11-10T17:21:12.86Z", "2026-11-10T17:21:12.860000Z", False),
                                 ("persons/x/t", "2026-11-10T17:21:12.8Z", "2026-11-10T17:21:12.860000Z", False)):
            self.assertEqual(bool(rules.find(path, a, b)), fine, (path, a, b))
        self.assertFalse(list(compare.differences({"has_more": None}, {"has_more": False}, "more/x")))
        self.assertTrue(list(compare.differences({"has_more": None}, {"has_more": True}, "more/x")))

    def test_accepted_only_if_this_person_sent_it(self):
        rule = compare.Accepted('[[accept]]\npath = "persons/*/properties/$pathname"\nsent = true\nreason = "a long enough reason"',
                                check.Expected(1, 1000, "r~"))
        sent = next(event for event in events(1, 1000) if event["event"] == "$pageview")
        person = lambda value: {"persons": {"x": {"distinct_ids": [sent["distinct_id"]], "properties": {"$pathname": value}}}}
        right = sent["properties"]["$pathname"]
        for value, found in ((right, 0), ("WRONG", 1), (None, 1)):
            # The other side always has a value that was sent, so it differs when needed.
            other = next(event["properties"]["$pathname"] for event in events(1, 1000)
                         if event["distinct_id"] == sent["distinct_id"] and event["properties"].get("$pathname") not in (None, value))
            self.assertEqual(len(compare.compare(answers(**person(other)), answers(**person(value)), rule)[0]), found, value)

    def test_an_error_never_passes(self):
        error = {"queries": {"x": {"error": "404"}}}
        rule = '[[accept]]\npath = "queries/x"\nreason = "a long enough reason"'
        self.assertEqual(len(self.check(error, error, rule)[0]), 1)
        self.assertEqual(len(self.check(error, {"queries": {"x": [1]}}, rule)[0]), 1)
        self.assertEqual(len(self.check({"queries": {}}, {"queries": {"x": {"deep": [{"error": "boom"}]}}}, rule)[0]), 1)

    def test_refuses_careless_rules(self):
        wide = [f'path = "{path}"\nreason = "a long enough reason"' for path in ("*", "events/*", "p*", "[!x]*", "*s/*", "*/1/x", "events/1*")]
        for rule in (*wide, 'path = "events/1"\nreason = "ok"', 'path = "e"\nreason = "a long enough reason"\ntypo = 1'):
            with self.assertRaises(ValueError):
                compare.Accepted("[[accept]]\n" + rule)

    def test_refuses_different_traffic(self):
        other = answers(events={})
        other["meta"]["seed"] = 2
        with self.assertRaises(ValueError):
            compare.compare(answers(events={}), other)

    def test_a_section_on_one_side_only(self):
        self.assertEqual(len(self.check({"events": {"1": 1}, "flags": {"1": 1}}, {"events": {"1": 1}})[0]), 1)
        self.assertEqual(self.check({"events": {"1": 1}, "flags": {"1": 1}}, {"events": {"1": 1}})[0][0][0], "section flags")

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
        compare.Accepted(ACCEPTED)


class CommandTest(unittest.TestCase):
    """The command as it is really called."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = pathlib.Path(folder.name)

    def call(self, *args):
        return subprocess.run([sys.executable, "-I", str(HERE / "diff.py"), *map(str, args)], capture_output=True, text=True,
                              encoding="utf-8", env={**os.environ, "PYTHONIOENCODING": "utf-8"})

    def test_compare(self):
        stored = load(SNAPSHOTS[0])
        stored["meta"]["run"] = "another"
        save(stored, self.folder / "same.gz")
        done = self.call("compare", SNAPSHOTS[0], self.folder / "same.gz")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        stored["insights"]["funnel"]["rows"][0]["count"] += 1
        save(stored, self.folder / "other.gz")
        done = self.call("compare", SNAPSHOTS[0], self.folder / "other.gz")
        self.assertEqual(done.returncode, 1, done.stderr)
        self.assertIn("insights: funnel  (1)", done.stdout)
        done = self.call("compare", SNAPSHOTS[0], self.folder / "other.gz", "--sections", "events,flags")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_refuses_the_same_recording(self):
        self.assertEqual(self.call("compare", SNAPSHOTS[0], SNAPSHOTS[0]).returncode, 1)

    def test_a_failed_collect_leaves_no_old_answer(self):
        output = self.folder / "out.json"

        class Refusing(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                self.rfile.read(int(self.headers["Content-Length"]))
                self.send_error(404)

            def log_message(self, *_):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Refusing)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        for address in (f"http://127.0.0.1:{server.server_address[1]}", "http://posthog.invalid"):
            output.write_text("{}")
            (self.folder / "to.json").write_text(json.dumps({**LOCAL, "base_url": address}))
            self.assertNotEqual(self.call("collect", "--to", self.folder / "to.json", "-o", output).returncode, 0)
            self.assertFalse(output.exists())


class PlantedTest(unittest.TestCase):
    """Changes a stored recording and asks for the verdict that diff.py gives."""

    @classmethod
    def setUpClass(cls):
        cls.stored = load(SNAPSHOTS[0])

    def differences(self, change, both=False):
        a, b = copy.deepcopy(self.stored), copy.deepcopy(self.stored)
        for side in (a, b) if both else (b,):
            change(side)
        return judge(a, b, ACCEPTED)[0]

    def test_unchanged(self):
        self.assertEqual(self.differences(lambda side: None), [])

    def test_every_fault_is_found(self):
        def without(*names):
            def change(side):
                side["meta"]["sections"] = [name for name in side["meta"]["sections"] if name not in names]
                for name in names:
                    del side[name]
            return change

        def clock(side):
            for key, event in side["events"].items():
                if "wrong clock" in key:
                    event["timestamp"]["after_sending"] += 59

        def every_person(key, value):
            def change(side):
                for person in side["persons"].values():
                    if key in person["properties"]:
                        person["properties"][key] = value
            return change

        def lose_events(side):
            for key in list(side["events"])[:500]:
                del side["events"][key]

        def lose_persons(side):
            del side["persons"][next(iter(side["persons"]))]

        sections = list(self.stored["meta"]["sections"])
        put = lambda *where: lambda side: _put(side, where)
        cases = {
            "clock 59 s off": (clock, False),
            "wrong url": (every_person("$current_url", "WRONG"), False),
            "no path": (every_person("$pathname", None), False),
            "four sections missing": (without("flags", "queries", "insights", "dashboards"), False),
            "no section": (without(*sections), False),
            "no section on both sides": (without(*sections), True),
            "a section without its answers": (lambda side: side.pop("flags"), False),
            "all empty on both sides": (lambda side: side.update(dict.fromkeys(sections, {})), True),
            "insights empty on both sides": (lambda side: side["insights"].update(dict.fromkeys(side["insights"], [])), True),
            "the same events lost on both sides": (lose_events, True),
            "the same person lost on both sides": (lose_persons, True),
            "stored twice, on both sides": (put("meta", "stored_twice", 5), True),
            "not known whether stored twice": (lambda side: side["meta"].pop("stored_twice"), False),
            "older traffic": (put("meta", "traffic", "x"), True),
            "older definitions": (put("meta", "definitions", "insights", "x"), True),
            "average rounded": (put("insights", "funnel", "rows", 1, "average_conversion_time",
                                    round(self.stored["insights"]["funnel"]["rows"][1]["average_conversion_time"], 4)), False),
            "order of series": (lambda side: side["insights"]["trends daily"]["rows"].reverse(), False),
            "order of breakdowns": (lambda side: side["insights"]["trends breakdown"]["rows"].reverse(), False),
            "column name": (put("queries", "groups", "columns", 0, "x"), False),
            "column type": (put("queries", "groups", "types", 0, 1, "x"), False),
            "cut off": (put("queries", "groups", "has_more", True), False),
            "tile": (put("dashboards", "tile funnel", 0, "count", 1), False),
            "error on both sides": (put("insights", "funnel", {"error": "x"}), True),
        }
        for name, (change, both) in cases.items():
            with self.subTest(name):
                self.assertTrue(self.differences(change, both))

    def test_wrong_condition_of_a_flag(self):
        user = next(iter(self.stored["flags"]))
        self.assertEqual(len(self.differences(lambda side: _put(side, ("flags", user, "two-groups", "condition", 7)))), 1)


def _put(value, where):
    *path, last, new = where
    for part in path:
        value = value[part]
    value[last] = new


class CollectTest(unittest.TestCase):
    """The normalising must not hide what a user could see."""

    def setUp(self):
        run = self.make()
        self.people = {f"r~user-{i}": f"p{i}" for i in range(7)}
        session = "01a19ef1-400f-7000-8000-00000000000"
        self.events = [[i, run.uuid_of(i), "$pageview", f"r~user-{i % 7}", "2026-11-03 10:00:00.123456", json.dumps(
            {"n": i, "run": "r~", "$ip": "203.0.113.9", "$session_id": f"{session}{i % 7}"}), "", f"p{i % 7}", "", ""] for i in range(60)]
        self.persons = [[f"p{i}", json.dumps({"run": "r~", "plan": "pro"}), "2026-11-03 10:00:00", 1, "r~"] for i in range(7)]

    def make(self, **extra):
        run = Run(Side(LOCAL), 1, 2000, "r~", log=lambda _: None, **extra)
        run.traffic.n = 60
        return run

    def collected(self, change=lambda events, persons: None, strangers=0):
        events, persons = copy.deepcopy(self.events), copy.deepcopy(self.persons)
        change(events, persons)
        run = self.make()
        run.side.rows = lambda sql: persons if "FROM persons" in sql else [[strangers]] if "!=" in sql else events
        return answers(events=run.events(self.people), persons=run.persons(self.people))

    def differences(self, *changes):
        first, second = (changes[0], changes[1]) if len(changes) == 2 else (lambda events, persons: None, changes[0])
        return compare.compare(self.collected(first), self.collected(second))[0]

    def test_finds(self):
        def every(index, value):
            return lambda events, persons: [row.__setitem__(index, value(row) if callable(value) else value) for row in events]

        def properties(**new):
            return every(5, lambda row: json.dumps({**json.loads(row[5]), **new}))

        every_person = lambda index, value: lambda events, persons: [row.__setitem__(index, value) for row in persons]
        cases = {
            "person left after a merge": [lambda events, persons: persons.append(["ghost", '{"run":"r~"}', "2026-11-03 10:00:00", 1, "r~"])],
            "two rows of a person": [lambda events, persons: persons.insert(0, ["p0", '{"run":"r~","plan":"WRONG"}', "2026-11-03 10:00:00", 1, "r~"])],
            "end of the session id": [properties(**{"$session_id": "01a19ef1-400fXXXX"})],
            "is_identified as text": [every_person(3, "false")],
            "run without namespace": [properties(run="")],
            "distinct id without namespace": [every(3, lambda row: row[3][2:])],
            "unknown person": [every(7, "zz")],
            "address and null": [properties(**{"$ip": "10.1.2.3"}), properties(**{"$ip": None})],
            "address and text": [properties(**{"$ip": "10.1.2.3"}), properties(**{"$ip": "not an ip"})],
            "one unknown person and one per event": [every(7, "one"), every(7, lambda row: f"random {row[0]}")],
            "server times years apart": [every_person(2, "2026-12-06 00:00:00"), every_person(2, "2099-01-01 00:00:00")],
            "three versions of an event": [lambda events, persons: events.extend([[*events[0][:4], f"2026-11-0{day} 10:00:00", *events[0][5:]] for day in (4, 5)]),
                                           lambda events, persons: events.extend([[*events[0][:4], f"2026-11-0{day} 10:00:00", *events[0][5:]] for day in (6, 5)])],
        }
        for name, changes in cases.items():
            with self.subTest(name):
                self.assertTrue(self.differences(*changes))
        self.assertTrue(compare.compare(self.collected(), self.collected(strangers=3))[0])

    def test_the_same_in_another_form(self):
        cases = {
            "unchanged": lambda events, persons: None,
            "properties as an object": lambda events, persons: [row.__setitem__(5, json.loads(row[5])) for row in events],
            "milliseconds": lambda events, persons: [row.__setitem__(4, "2026-11-03 10:00:00.123") for row in events],
            "time zone": lambda events, persons: [row.__setitem__(4, "2026-11-03T11:00:00.123456+01:00") for row in events],
        }
        for name, change in cases.items():
            with self.subTest(name):
                self.assertEqual(self.differences(change), [])

    def test_what_is_stored_twice_is_counted(self):
        run = self.make()
        run.side.rows = lambda sql: [[60]]
        self.assertEqual(run.stored_twice(limit=0), 60)
        merged = []
        run.side.clickhouse, run.side.merge = "http://127.0.0.1:9", lambda: merged.append(1)
        run.side.rows = lambda sql: [[0 if merged else 60]]
        self.assertEqual(run.stored_twice(limit=0), 0)

    def test_finds_when_it_was_sent(self):
        """As `post` notes it, but from the events that are there."""
        run, asked = self.make(), []
        stored = {"wrong clock": [[5, "r~clock-7200", "2026-12-23T15:46:26.553Z"], [6, "r~clock--259200", "2026-12-20T13:46:26.553Z"]],
                  "far future": [[7, "r~clock-future", None]]}
        run.side.rows = lambda sql: asked.append(sql) or stored[sql.split("'")[-2]]
        run.find_sent_at()
        self.assertEqual(set(run.sent_at), {5, 6, 7, "r~clock-7200", "r~clock--259200", "r~clock-future", "r~clock-past"})
        self.assertEqual(set(run.sent_at.values()), {1798033586553})

    def test_only_the_reference_is_merged(self):
        credentials = {**LOCAL, "clickhouse_url": "http://127.0.0.1:9"}
        self.assertIsNone(Side(credentials).clickhouse)
        self.assertTrue(Side({**credentials, "product": "posthog"}).clickhouse)

    def test_refuses_a_project_with_events(self):
        asked = []
        for shared in (False, True):
            run = self.make(shared=shared)
            run.side.rows = lambda sql: asked.append(sql) or [[2000]]
            with self.assertRaisesRegex(RuntimeError, "already has 2000 events"):
                run.run()
        self.assertEqual(["r~" in sql for sql in asked], [False, True])

    def test_settling_ends(self):
        run, numbers = self.make(), itertools.count()
        run.people = dict
        run.side.rows = lambda sql: [[next(numbers)]]
        with mock.patch("collect.time.sleep"), self.assertRaisesRegex(RuntimeError, "still change"):
            run.settle(limit=0.01)
        run.side.rows = mock.Mock(side_effect=RuntimeError("404"))
        with self.assertRaisesRegex(RuntimeError, "404"):
            run.settle()

    def test_large_runs_use_sums(self):
        run = self.make()
        run.traffic.n = FULL + 1000
        run.side.rows = lambda sql: ([[0, "$pageview", 9, 8, 7, 6, 5, 4, 3]] if "GROUP BY part" in sql else [[0]] if "!=" in sql else [])
        self.assertEqual(run.events({}), {"part 0 $pageview": {
            "rows": 9, "events": 8, "distinct_ids": 7, "persons": 6, "time_sum": 5, "price_sum": 4, "amount_sum": 3}})
        expected = check.Expected(1, FULL + 1000, "r~")
        self.assertEqual(sum(map(len, expected.parts.values())), sum(
            event["event"] in ("$pageview", "$autocapture", "item viewed", "purchase") for event in events(1, FULL + 1000)))

    def test_tidy_keeps_what_users_see(self):
        rows = [{"label": name, "count": 1, "data": [1], "days": ["d"], "labels": ["D"], "breakdown_value": name, "aggregated_value": 5,
                 "action": {"order": order}} for order, name in enumerate("ba")]
        self.assertNotEqual(tidy("TrendsQuery", rows), tidy("TrendsQuery", rows[::-1]))
        for key, value in (("aggregated_value", 9), ("labels", ["E"]), ("breakdown_value", None)):
            self.assertNotEqual(tidy("TrendsQuery", rows), tidy("TrendsQuery", [{**row, key: value} for row in rows]))
        self.assertNotEqual(*(tidy("TrendsQuery", [row]) for row in ({"label": "a"}, {"label": "a", "breakdown_value": None})))
        week = lambda label: [{"date": "d", "label": "Week 0", "values": [{"count": 1, "label": label}]}]
        self.assertNotEqual(tidy("RetentionQuery", week("Week 0")), tidy("RetentionQuery", week("Week 1")))


class AddressTest(unittest.TestCase):
    def test_only_this_machine(self):
        for address in ("http://example.com", "https://192.0.2.1:8000", "http://127.0.0.1.example.com", "http://127.0.0.1@example.com", "file:///x"):
            with self.assertRaises(ValueError, msg=address):
                Side({**LOCAL, "base_url": address})
            with self.assertRaises(ValueError, msg=address):
                Proxy(address, "none")
        Side({**LOCAL, "base_url": "http://[::1]:80"})
        Side({**LOCAL, "base_url": "http://test.example.com"}, allow_remote="test.example.com")
        with self.assertRaises(ValueError):
            Side({**LOCAL, "base_url": "http://example.com"}, allow_remote="test.example.com")

    def test_does_not_follow_redirects(self):
        seen = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                seen.append(self.path)
                self.rfile.read(int(self.headers["Content-Length"]))
                self.send_response(302)
                self.send_header("Location", "/stolen")
                self.send_header("Content-Length", "0")
                self.end_headers()

            do_GET = do_POST

            def log_message(self, *_):
                pass

        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            with self.assertRaisesRegex(RuntimeError, "302"):
                Side({**LOCAL, "base_url": f"http://127.0.0.1:{server.server_address[1]}"}).api("POST", "/query/", {})
            server.shutdown()
        self.assertEqual(seen, ["/api/projects/1/query/"])

    def test_a_200_with_an_error_or_a_cut_answer(self):
        side = Side(LOCAL)
        for answer in ({"results": [], "error": "timed out"}, {"results": [[1]], "hasMore": True}):
            side.call = lambda *_, **__: answer
            with self.assertRaises(RuntimeError):
                side.rows("SELECT 1")


class WideTest(unittest.TestCase):
    def differences(self, a, b, accepted=""):
        meta = {"seed": 1, "events": 1, "namespace": "r~", "sections": ["random"]}
        sides = [{"meta": meta, "random": {"utc trends 01": {"rows": rows, "has_more": more}}} for rows, more in ((a, None), (b, False))]
        return [path for path, *_ in compare.compare(*sides, compare.Accepted(accepted))[0]]

    def test_only_equal_values_change_places(self):
        def rows(*pairs):
            return [{"breakdown_value": name, "count": count, "data": [count]} for name, count in pairs]

        self.assertEqual(self.differences(rows(("a", 2), ("b", 1), ("c", 1)), rows(("a", 2), ("c", 1), ("b", 1))), [])
        self.assertTrue(self.differences(rows(("a", 2), ("b", 1)), rows(("b", 1), ("a", 2))))
        self.assertTrue(self.differences(rows(("a", 2), ("b", 1)), rows(("a", 1), ("b", 2))))
        self.assertTrue(self.differences(rows(("a", 1), ("b", 1)), rows(("a", 1), ("c", 1))))

    def test_null_is_like_absent_but_not_like_empty(self):
        self.assertEqual(self.differences([{"label": "a", "data": None}], [{"label": "a"}]), [])
        self.assertTrue(self.differences([{"label": "a", "data": None}], [{"label": "a", "data": []}]))
        self.assertTrue(self.differences([{"label": "a", "count": None}], [{"label": "a", "count": 0}]))

    def test_lost_hour(self):
        """1 November in New York: 01:00 comes twice."""
        dates = [f"2026-11-0{day}T{hour}:00:00-0{offset}:00" for day, hour, offset in
                 [(1, "00", 4), (1, "01", 4), (1, "01", 5), (1, "02", 5), (1, "03", 5)]]
        def table(dates, numbers, value="Chrome"):
            return [{"breakdown_value": value, "date": date, "label": f"Hour {place}", "values": [{"count": number, "label": "Hour 0"}]}
                    for place, (date, number) in enumerate(zip(dates, numbers))]
        ours = table(dates, [1, 2, 3, 4, 5])
        theirs = table([*dates[:2], *dates[3:]], [1, 2, 3, 4])
        self.assertTrue(compare.is_lost_hour(theirs, ours))
        self.assertTrue(compare.is_lost_hour(theirs + table([*dates[:2], *dates[3:]], [0] * 4, "Edge"), ours + table(dates, [0] * 5, "Edge")))
        wrong = {
            "a number": (table([*dates[:2], *dates[3:]], [1, 2, 3, 9]), ours),
            "a date before that hour": (table([dates[1], *dates[1:2], *dates[3:]], [1, 2, 3, 4]), ours),
            "a date after it": (table([*dates[:2], dates[3], dates[3]], [1, 2, 3, 4]), ours),
            "two rows more": (theirs[:3], ours),
            "as many rows": (table(dates, [1, 2, 3, 4, 9]), ours),
            "one row less": (ours, theirs),
            "another browser": (table([*dates[:2], *dates[3:]], [1, 2, 3, 4], "Edge"), ours),
            "a night like any other": (table(["2026-11-05T00:00:00-05:00"], [1]), table(["2026-11-05T00:00:00-05:00", "2026-11-05T01:00:00-05:00"], [1, 2])),
            "days": ([{**row, "label": "Day 0"} for row in theirs], [{**row, "label": "Day 0"} for row in ours]),
            "no rows": ([], ours),
        }
        for name, sides in wrong.items():
            with self.subTest(name):
                self.assertFalse(compare.is_lost_hour(*sides))

    def test_only_zeros(self):
        def table(value, *numbers, **more):
            return [{"breakdown_value": value, "date": "2026-10-20", "label": f"Day {place}", "values": [{"count": number, "label": "Day 0", **more}]}
                    for place, number in enumerate(numbers)]
        some = table("Chrome", 1.0, 2.0)
        self.assertTrue(compare.has_only_more_zeros(table("Edge", 0.0, 0.0), []))
        self.assertTrue(compare.has_only_more_zeros(some + table("Edge", 0.0, 0.0), some))
        wrong = {
            "one number": (table("Edge", 0.0, 1.0), []),
            "a sum": (table("Edge", 0.0, aggregation_value=0.5), []),
            "the others": (table(compare.OTHER, 0.0, 0.0), []),
            "no breakdown": ([{key: one for key, one in row.items() if key != "breakdown_value"} for row in table("", 0.0)], []),
            "what both have": (table("Chrome", 1.0, 3.0) + table("Edge", 0.0), some),
            "nothing more": (some, some),
            "more in ours": ([], table("Edge", 0.0)),
            "a table without cells": ([{"breakdown_value": "Edge", "values": []}], []),
        }
        for name, sides in wrong.items():
            with self.subTest(name):
                self.assertFalse(compare.has_only_more_zeros(*sides))

    def test_ranked_by_all(self):
        def table(value, *numbers):
            return [{"breakdown_value": value, "date": f"2026-10-2{place}", "label": f"Day {place}", "values": [{"count": number, "label": "Day 0"}]}
                    for place, number in enumerate(numbers)]
        def tables(**numbers):
            return [row for value, some in numbers.items() for row in table(compare.OTHER if value == "other" else value, *some)]
        # Edge began as often as Safari, and Firefox most often.
        full = tables(Safari=[2, 1], Chrome=[4, 0], Edge=[1, 2], Firefox=[4, 1])
        theirs = tables(Safari=[2, 1], Chrome=[4, 0], other=[5, 3])
        ours = tables(Firefox=[4, 1], Chrome=[4, 0], other=[3, 3])
        in_order = tables(Firefox=[4, 1], Chrome=[4, 0], Edge=[1, 2], Safari=[2, 1])
        self.assertTrue(compare.is_ranked_by_all(theirs, ours, full))
        self.assertTrue(compare.is_ranked_by_all(full, in_order, full))
        limited = {
            "Edge instead of Firefox with a right sum": tables(Edge=[1, 2], Chrome=[4, 0], other=[6, 2]),
            "the right ones in another order": tables(Chrome=[4, 0], Firefox=[4, 1], other=[3, 3]),
            "Firefox with other numbers and a right sum": tables(Firefox=[4, 2], Chrome=[4, 0], other=[3, 2]),
            "a browser of both": tables(Firefox=[4, 1], Chrome=[3, 0], other=[4, 3]),
            "a sum": tables(Firefox=[4, 1], Chrome=[4, 0], other=[3, 4]),
            "a table more": tables(Firefox=[4, 1], Chrome=[4, 0], Edge=[1, 2], other=[2, 1]),
            "a table less": tables(Firefox=[4, 1], other=[7, 3]),
            "without the others": tables(Firefox=[4, 1], Chrome=[4, 0], Safari=[2, 1]),
            "the others first": tables(other=[3, 3], Firefox=[4, 1], Chrome=[4, 0]),
            "a date": [{**row, "date": "2026-10-25"} for row in ours],
            "no rows": [],
        }
        ordered = {
            "a wrong order": tables(Firefox=[4, 1], Chrome=[4, 0], Safari=[2, 1], Edge=[1, 2]),
            "a number": tables(Firefox=[4, 1], Chrome=[4, 0], Edge=[1, 2], Safari=[2, 0]),
            "numbers of each other": tables(Firefox=[4, 1], Chrome=[4, 0], Edge=[2, 1], Safari=[1, 2]),
        }
        for a, cases in ((theirs, limited), (full, ordered)):
            for name, b in cases.items():
                with self.subTest(name):
                    self.assertFalse(compare.is_ranked_by_all(a, b, full))
        self.assertFalse(compare.is_ranked_by_all(theirs, ours, None))

        # The same in the whole comparison, where the answer with all has its own name.
        rule = '[[accept]]\npath = "random/{}/rows"\nranked_by_all = "all"\nreason = "only for this test, long enough"\n'
        rules = compare.Accepted(rule.format("limit") + rule.format("all"))
        meta = {"seed": 1, "events": 1, "namespace": "r~", "sections": ["random"]}
        def failures(b, name="limit"):
            sides = [{"limit": {"rows": theirs}, "all": {"rows": full}, "days": {"rows": theirs}}, {"limit": {"rows": ours}, "all": {"rows": in_order}, "days": {"rows": theirs}}]
            sides[1][name] = {"rows": b}
            return compare.compare(*({"meta": meta, "random": side} for side in json.loads(json.dumps(sides))), rules)[0]
        self.assertEqual(failures(ours), [])
        self.assertTrue(failures(limited["Edge instead of Firefox with a right sum"]))
        self.assertTrue(failures(ordered["a wrong order"], "all"))
        self.assertTrue(failures(ours, "days"), "a question without a rule")

    def test_only_our_counted_answer(self):
        rule = '[[accept]]\npath = "people/x/people"\nours = "{}"\nreason = "only for this test, long enough"\n'
        meta = {"seed": 1, "events": 1, "namespace": "r~", "sections": ["people"]}

        def failures(b, name="x"):
            sides = [{"meta": meta, "people": {name: {"people": people}}} for people in (["a", "b", "c"], b)]
            return compare.compare(*sides, compare.Accepted(rule.format(compare.fingerprint(["a", "b"]))))[0]
        self.assertEqual(failures(["a", "b"]), [])
        for other in (["a"], ["b", "a"], ["a", "c"], [], ["a", "b", "b"]):
            self.assertTrue(failures(other), other)
        self.assertTrue(failures(["a", "b"], "y"), "a question without a rule")
        self.assertEqual(compare.fingerprint([{"n": 0.1 + 0.2, "m": 1}]), compare.fingerprint([{"m": 1.0, "n": 0.3}]))
        self.assertEqual(compare.fingerprint([66195.50225]), compare.fingerprint([66195.50224999999]))
        self.assertNotEqual(compare.fingerprint([1]), compare.fingerprint([1.0001]))
        rule = rule.replace('ours = "{}"', 'more = true\nours = ["0", "{}"]')
        self.assertEqual(failures(["a", "b"]), [])
        self.assertTrue(failures(["a", "c"]))
        rules = compare.Accepted(rule.format(compare.fingerprint(["a", "d"])))
        sides = [{"meta": meta, "people": {"x": {"people": people}}} for people in (["a", "b"], ["a", "d"])]
        self.assertTrue(compare.compare(*sides, rules)[0], "someone who is not in a")
        with self.assertRaisesRegex(ValueError, "rows or people"):
            compare.Accepted(rule.replace("x/people", "x/count").format("1"))

    def test_questions_are_counted(self):
        rule = '[[accept]]\npath = "random/*/rows"\nours = "{}"\nreason = "only for this test, long enough"\n'.format(compare.fingerprint([2]))
        def tied(*names):
            return {"rows": [{"breakdown_value": name, "count": 1} for name in names]}

        theirs = {"same": {"rows": [1]}, "ruled": {"rows": [1]}, "wrong": {"rows": [1]}, "gone": {"rows": [1]}, "no": {"refused": "400"}, "ties": tied("a", "b")}
        ours = {"same": {"rows": [1]}, "ruled": {"rows": [2]}, "wrong": {"rows": [3]}, "no": {"rows": [1]}, "ties": tied("b", "a")}
        meta, rules = {"seed": 1, "events": 1, "namespace": "r~", "sections": ["random"]}, compare.Accepted(rule)
        failures = compare.compare({"meta": meta, "random": theirs}, {"meta": meta, "random": ours}, rules)[0]
        self.assertEqual(compare.tally({"random": theirs}, failures, rules), [
            "random: 6 questions, 2 equal (1 but for the order of ties), 1 equal by a rule, 1 refused by a, 2 different", "       1 by random/*/rows"])

    def test_json_in_sql_may_have_its_keys_in_another_order(self):
        text = '{"n": 1, "a": [1, "x"], "o": {"p": null, "q": true}}'
        for other, same in (('{"o":{"q":true,"p":null},"a":[1,"x"],"n":1}', True), (text.replace(" ", ""), True), ('{"n":1.0,"a":[1,"x"],"o":{"p":null,"q":true}}', True),
                            (text.replace('"n": 1', '"n": "1"'), False), (text.replace('"n": 1', '"n": true'), False),
                            (text.replace('"p": null, ', ""), False), (text.replace('[1, "x"]', '["x", 1]'), False),
                            (text.replace('"q": true', '"q": 1'), False), (text.replace("null", '"null"'), False),
                            (text.replace('"n": 1', '"n": 1, "n": 1'), False), (text[:-1], False), ("[1]", False)):
            self.assertEqual(compare.same_json(text, other), same, other)
        self.assertFalse(compare.same_json("1", "1.0"), "neither an object nor a list")
        self.assertFalse(compare.same_json('{"a": 1}', {"a": 1}), "text on both sides")

        def compared(section, theirs, ours):
            meta, rules = {"seed": 1, "events": 1, "namespace": "r~", "sections": [section]}, compare.Accepted()
            sides = [{"meta": meta, section: {"x": {"rows": rows}}} for rows in (theirs, ours)]
            kept = json.dumps(sides[1])
            failures = compare.compare(*sides, rules)[0]
            self.assertEqual(json.dumps(sides[1]), kept, "the recording itself stays")
            return failures, compare.tally({section: sides[0][section]}, failures, rules)[0]

        rows = [["e", '{"a":1,"b":2}'], ["f", "x"]], [["e", '{"b":2,"a":1}'], ["f", "x"]]
        self.assertEqual(compared("sql", *rows), ([], "sql: 1 questions, 1 equal (0 but for the order of ties, 1 but for the order of JSON keys), "
                                                      "0 equal by a rule, 0 refused by a, 0 different"))
        self.assertEqual(len(compared("queries", *rows)[0]), 1, "only in sql")
        self.assertEqual(len(compared("sql", rows[0], [*rows[1][:1], ["f", "y"]])[0]), 1)

    def test_a_counted_answer_in_sql(self):
        rule = '[[accept]]\npath = "sql/x/rows"\nours = "{}"\nreason = "only for this test, long enough"\n'.format(compare.fingerprint([[67]]))
        meta = {"seed": 1, "events": 1, "namespace": "r~", "sections": ["sql"]}
        for ours, count in (([[67]], 0), ([[66]], 1)):
            sides = [{"meta": meta, "sql": {"x": {"rows": rows, "count": 1}}} for rows in ([[63]], ours)]
            self.assertEqual(len(compare.compare(*sides, compare.Accepted(rule))[0]), count)

    def test_people_of_a_refused_question(self):
        meta = {"seed": 1, "events": 1, "namespace": "r~", "sections": ["random", "people"]}
        ours = {"meta": meta, "random": {"x": {"rows": [1]}}, "people": {"x": {"people": ["a"]}}}
        refused = {"meta": meta, "random": {"x": {"refused": "400"}}, "people": {}}
        failures, _, notes = compare.compare(refused, ours)
        self.assertEqual(failures, [])
        self.assertIn("for x", " ".join(notes))
        self.assertTrue(compare.compare({**refused, "random": {"x": {"rows": [1]}}}, ours)[0], "only the list is missing")
        self.assertTrue(compare.compare(ours, {**ours, "people": {}})[0], "ours is missing")

    def test_pages_in_another_form(self):
        def differs(section, name, theirs, ours, rules=""):
            meta = {"seed": 1, "events": 1, "namespace": "r~", "sections": [section]}
            sides = [{"meta": meta, section: {name: answer}} for answer in (theirs, ours)]
            kept = json.dumps(sides)
            failures = compare.compare(*sides, compare.Accepted(rules))[0]
            self.assertEqual(json.dumps(sides), kept, "the recording itself stays")
            return bool(failures)

        def asked(column, kind, value=1):
            return {"columns": [column], "types": [kind], "rows": [[value]]}
        for theirs, ours, wanted in (
            (asked("countIf(equals(a, 1))", "Int64"), asked("countIf(a = 1)", "UInt64"), False),
            (asked("countIf(equals(a, 1))", "Int64"), asked("countIf(a = 1)", "UInt64", 2), True),
            (asked("one", "Nullable(String)"), asked("one", "String"), False),
            (asked("one", "String"), asked("other", "String"), True),
            (asked("one", "Bool"), asked("one", "String"), True),
            (asked("one", "Float64"), asked("one", "Int64"), True),
            (asked("f(a)", "String"), {**asked("f(a)", "String"), "columns": ["f(a)", "g(a)"]}, True),
            (asked("one", "String", "2026-12-14T10:00:00+00:00"), asked("one", "String", "2026-12-14T10:00:00Z"), False),
            (asked("one", "String", "2026-12-14T10:00:00+00:00"), asked("one", "String", "2026-12-14T11:00:00Z"), True),
        ):
            self.assertEqual(differs("asked", "x", theirs, ours), wanted, (theirs, ours))

        none, many = compare.NOTHING, [[f"/{n}", 20 - n] for n in range(9)]
        for theirs, ours, name, wanted in (
            ([["a", 2], [none, 1]], [["a", 2]], "each issue", False),
            ([["a", 2], [none, 1]], [["a", 3]], "each issue", True),
            ([["a", 2], ["b", 1]], [["a", 2]], "each issue", True),
            ([*many, ["x", 1]], [*many, ["y", 1]], "each issue", False),
            ([*many, ["x", 1]], [*many[1:], ["y", 1]], "each issue", True),
            ([["a", 2], [none, 1]], [["a", 2]], "sql kinds", True),
        ):
            self.assertEqual(differs("errors", name, {"rows": [{"$os": theirs}]}, {"rows": [{"$os": ours}]}), wanted, (theirs, ours))

        def people(*names):
            return {"columns": ["person"], "rows": [[{"id": "1", "is_unresolved": True} if name is None else {"id": name, "distinct_ids": [name]}] for name in names]}
        self.assertFalse(differs("asked", "x", people("a", None, "b"), people("b", "a", None)))
        self.assertTrue(differs("asked", "x", people("a", None, "b"), people("b", "a", "c")))
        self.assertTrue(differs("asked", "x", people("a", "b"), people("b")))

        rule = '[[accept]]\npath = "ai/x/rows/*/1"\nnull = true\nreason = "only for this test, long enough"\n'
        self.assertFalse(differs("ai", "x", {"rows": [["a", None]]}, {"rows": [["a", "text"]]}, rule))
        self.assertTrue(differs("ai", "x", {"rows": [["a", "other"]]}, {"rows": [["a", "text"]]}, rule))

    def test_an_order_without_numbers_is_seen(self):
        rows = [{"breakdown_value": "a", "values": 1}, {"breakdown_value": "b", "values": 2}]
        self.assertTrue(self.differences(rows, rows[::-1], ""))

    def test_within_and_more(self):
        rule = '[[accept]]\npath = "random/*/rows/*/{}"\nreason = "only for this test, long enough"\n{}'
        near = rule.format("count", "within = 1e-6")
        self.assertEqual(self.differences([{"count": 1.0}], [{"count": 1.0000001}], near), [])
        self.assertTrue(self.differences([{"count": 1.0}], [{"count": 1.001}], near))
        more = rule.format("data", "more = true")
        self.assertEqual(self.differences([{"data": [1, 2, 3]}], [{"data": [3, 1]}], more), [])
        self.assertTrue(self.differences([{"data": [1, 2]}], [{"data": [1, 4]}], more))


class PartsTest(unittest.TestCase):
    """A recording that is stopped goes on, and nothing that a stop broke is kept."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = folder.name
        self.asked, self.alive = [], True

    def make(self, **extra):
        run = Run(Side(LOCAL), 1, 300, "r~", log=lambda _: None, parts=self.folder, sections=("wide", "random"), **extra)

        def api(method, path, body=None, tries=5):
            if not self.alive:
                raise RuntimeError(f"{method} {path}: 502")
            if path == "/actions/":
                return {"id": 700 + list(wide.actions("r~")).index(body["name"].removeprefix("r~"))}
            query = body["query"]
            if "GROUP BY id" in str(query.get("query")):
                return {"results": []}
            if query["kind"] == "HogQLQuery":
                return {"results": [[run.traffic.n]]}
            self.asked.append(json.dumps(query, sort_keys=True))
            self.alive = len(self.asked) != self.stop_at
            if len(self.asked) % 10 == 0:
                raise RuntimeError("POST /query/: 400 not possible")
            return {"results": []}

        run.side.api, run.side.set_team = api, lambda **_: None
        run.send = lambda: [None for _ in run.traffic.requests()]
        run.refuse_old_events = run.settle = lambda: None
        run.people, run.stored_twice, run.make_cohorts = dict, lambda: 0, lambda: {name: 5 + place for place, name in enumerate(NO_IDS.cohorts)}
        return run

    def test_goes_on_after_a_stop(self):
        self.stop_at = 0
        whole = self.make().run()
        everything, whole_asked = len(self.asked), set(self.asked)
        self.assertGreater(everything, 900)
        self.folder += "/again"
        self.asked, self.stop_at = [], 333
        with self.assertRaises(Gone):
            self.make().run()
        self.alive, before = True, len(self.asked)
        run = self.make()
        run.send = lambda: self.fail("sent again")
        again = run.run()
        self.assertLessEqual(len(self.asked), everything + 60)
        self.assertGreater(before, 300)
        self.assertEqual(whole["wide"].keys(), again["wide"].keys())
        self.assertEqual(whole["random"].keys(), again["random"].keys())
        self.assertFalse([answer for answer in again["random"].values() if "502" in str(answer)])
        self.assertTrue(run.traffic.sessions)
        # Also the same questions, although a part gives names in another order.
        self.assertEqual({query for query in self.asked}, whole_asked)

    def test_a_cohort_has_its_name_everywhere(self):
        self.stop_at = 0
        broad = Broad(self.make(), {})
        query = {"kind": "FunnelsQuery", "breakdownFilter": {"breakdown_type": "cohort"}, "funnelsFilter": {}}
        broad.ask = lambda _: {"results": []}
        self.assertEqual(broad.behind({"source": query, "funnelStep": -2, "funnelStepBreakdown": 5})["point"],
                         {"funnelStep": -2, "funnelStepBreakdown": "cohort payers"})

    def test_people_of_the_previous_period_and_sessions(self):
        rows = [{"compare_label": name, "order": 0, "days": days, "data": data} for name, days, data in (
            ("current", ["2026-10-08", "2026-10-09"], [1, 2]), ("previous", ["2026-10-01", "2026-10-02"], [9, 3]))]
        point = point_of({"kind": "TrendsQuery"}, rows)
        self.assertEqual((point["compare"], point["day"]), ("previous", "2026-10-08"))
        self.stop_at = 0
        broad = Broad(self.make(), {"b": "7", "a": "7"})
        broad.without_profile = {}
        broad.ask = lambda _: {"results": [[{"session_id": "s1"}], [{"id": "7"}]]}
        self.assertEqual(broad.behind({"source": {"kind": "FunnelsQuery"}})["people"], ["a", "s1"])

    def test_only_some_questions(self):
        self.stop_at = 0
        broad = Broad(self.make(), {})
        broad.only = {"b"}
        broad.block = lambda block, _: (dict.fromkeys(block, 1), {})
        self.assertEqual(broad.all("wide utc", {"a": {}, "b": {}})[0], {"b": 1})
        self.assertEqual(broad.all("web utc", {"a": {}})[0], {})

    def test_parts_of_another_recording(self):
        self.stop_at = 0
        self.assertIsNone(self.make().run("load"))
        self.assertEqual(self.asked, [])
        with self.assertRaisesRegex(RuntimeError, "another users"):
            self.make(users=3).run()
        run = self.make()
        loaded = {"meta": {**run.identity(), "definitions": {}}, "sent_at": [], "missing": run.traffic.n}
        run.count = lambda: 0
        with self.assertRaisesRegex(RuntimeError, "another definitions"):
            run.go_on_from(loaded)
        with mock.patch.dict(os.environ, QUESTIONS="a"), self.assertRaisesRegex(RuntimeError, "has 0 of"):
            run.go_on_from(loaded)

    def test_an_error_is_asked_again(self):
        parts = collect.Parts(self.folder)
        self.assertEqual(parts.get("a", lambda: {"x": {"error": "timed out"}}), {"x": {"error": "timed out"}})
        self.assertEqual(parts.get("a", lambda: {"x": 1}), {"x": 1})
        self.assertEqual(parts.get("a", lambda: self.fail("asked again")), {"x": 1})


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


class WebAnalyticsTest(unittest.TestCase):
    def test_questions(self):
        asked = web_analytics.questions({"u~docs": 7, "u~buy": 8, "u~expensive": 9})
        self.assertEqual(len(asked), 2 * len(wide.web(wide.NO_IDS)))
        self.assertEqual(asked["mixed: overview"]["dateRange"]["date_from"], "2026-10-12")
        self.assertEqual(asked["full: overview"]["dateRange"]["date_from"], "2026-11-23")
        self.assertEqual(asked["full: overview action goal"]["conversionGoal"], {"actionId": 8})

    def test_before_and_after(self):
        answer = lambda *rows: {"columns": ["page", "visitors"], "rows": [list(row) for row in rows], "seconds": 1}
        before = {"pages": answer(("/a", 2), ("/b", 2)), "empty": answer(), "overview": {"columns": None, "rows": [{"key": "views", "value": 0, "previous": None}], "seconds": 1}}
        wrong, counted = web_analytics.same(before, copy.deepcopy(before))
        self.assertEqual((wrong, counted), ([], {"compared": 3, "not empty": 1, "other order": []}))
        self.assertEqual(web_analytics.same(before, {**before, "pages": answer(("/b", 2), ("/a", 2))})[1]["other order"], ["pages"])
        for other in (answer(("/a", 2), ("/b", 3)), answer(("/a", 2)), {"refused": "no", "seconds": 1}):
            more = {**before, "more": before["pages"]}
            self.assertEqual(len(web_analytics.same(more, {**more, "pages": other})[0]), 1, other)
        self.assertEqual(len(web_analytics.same(before, {"pages": before["pages"]})[0]), 2)
        self.assertEqual(len(web_analytics.same({"empty": answer()}, {"empty": answer()})[0]), 1)


class SnapshotTest(unittest.TestCase):
    def test_stored_snapshots_are_complete_and_fit_the_traffic(self):
        self.assertGreaterEqual(len(SNAPSHOTS), 2)
        for path in SNAPSHOTS:
            with self.subTest(path.name):
                stored = load(path)
                self.assertEqual(judge(stored, stored, ACCEPTED, stored["meta"]["sections"])[0], [])


if __name__ == "__main__":
    unittest.main()
