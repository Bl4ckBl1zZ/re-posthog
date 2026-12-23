"""Deterministic synthetic traffic. The same seed, size and namespace always give
the same requests, on any machine. No real names, addresses or sites.

    python3 -I traffic.py --seed 1 --events 1000 > requests.jsonl

`requests()` yields Batch and Barrier. Events of one user are always in one stream,
in order; streams may be sent in parallel. At a Barrier everything before it must
be processed, because PostHog handles different distinct ids at the same time and
a merge that overtakes another gives another, also valid, result.

Every event carries `n`, its number in this traffic, and `run`, the namespace.
"""

import argparse
import dataclasses
import hashlib
import json
import random
import sys
import uuid

START_MS = 1_793_491_200_000  # 2026-11-01T00:00:00Z
DAYS = 28
DAY_MS = 86_400_000
STREAMS = 8
BATCH = 500
WINDOW = ("2026-11-01", "2026-11-29")
FULL = 20_000    # events up to this number are compared one by one
SAMPLE = 50_000  # and about so many of the rest
SENT = ("$current_url", "$pathname", "$os", "$viewport_height", "$viewport_width", "$device_type", "$raw_user_agent", "$referrer", "$referring_domain")  # see `sent` in accepted.toml

PATHS = ["/", "/pricing", "/docs", "/docs/install", "/signup", "/app", "/app/settings", "/café/日本語"]
BROWSERS = ["Chrome", "Firefox", "Safari", "Edge"]
COUNTRIES = ["DE", "US", "JP", "BR", "IN"]
PLANS = ["free", "pro", "enterprise"]
TEXTS = ["plain", "Zoë Müller", "山田太郎", "🦔🚀", "مرحبا", "a\"b\\c", "line\nbreak", "tab\there", "<b>&amp;</b>", "e\u0301"]


def sample_step(total):
    return max(1, total // SAMPLE)


def selected(number, total):
    return number < FULL or number % sample_step(total) == 0


@dataclasses.dataclass
class Batch:
    stream: int
    events: list
    path: str = "/batch/"
    gzip: bool = False
    # Seconds the sending device's clock is ahead. The sender turns `age_ms` of
    # each event into a timestamp and adds sent_at. None: absolute timestamps.
    clock_error: int | None = None


class Barrier:
    pass


def iso(ms):
    days, rest = divmod(ms, DAY_MS)
    year, month, day = _civil(days)
    seconds, milli = divmod(rest, 1000)
    return f"{year:04}-{month:02}-{day:02}T{seconds // 3600:02}:{seconds // 60 % 60:02}:{seconds % 60:02}.{milli:03}Z"


def _civil(days):
    """Days since 1970 to a date. datetime does the same three times slower."""
    if days not in _DATES:
        import datetime

        date = datetime.date(1970, 1, 1) + datetime.timedelta(days=days)
        _DATES[days] = (date.year, date.month, date.day)
    return _DATES[days]


_DATES = {}


class User:
    def __init__(self, traffic, number):
        self.traffic = traffic
        self.number = number
        self.rng = random.Random(f"{traffic.seed}:user:{number}")
        self.stream = number % STREAMS
        ns = traffic.ns
        self.anon = f"{ns}anon-{number}"
        self.id = f"{ns}user-{number}"
        # The first users cover every kind, whatever the size.
        self.kind = KINDS[number] if number < len(KINDS) else self.rng.choices(KINDS, WEIGHTS)[0]
        if self.kind == "unicode":
            self.id = f"{ns}ü-用户-🦔-{number}"
        if self.kind == "long":
            self.id = f"{ns}{number}-" + "x" * 220
        self.plan = self.rng.choice(PLANS)
        self.country = self.rng.choice(COUNTRIES)
        self.browser = self.rng.choice(BROWSERS)
        self.company = f"{ns}company-{number % traffic.companies // STREAMS * STREAMS + self.stream}"
        self.time = traffic.start + self.rng.randrange((DAYS - 8) * DAY_MS)
        self.session = None

    def person_properties(self):
        return {
            "email": f"user-{self.number}@example.com",
            "plan": self.plan,
            "country": self.country,
            "seats": self.rng.randrange(1, 100),
            "ratio": self.rng.randrange(1000) / 8,
            "beta": self.rng.random() < 0.3,
            "bio": self.rng.choice(TEXTS),
            "run": self.traffic.ns,
        }

    def next_time(self):
        """Mostly a few seconds later, sometimes a new session on a later day."""
        if self.session is None or self.rng.random() < 0.08:
            self.time += self.rng.randrange(2 * 3_600_000, DAY_MS)
            self.time = min(self.time, self.traffic.start + (DAYS - 1) * DAY_MS + self.rng.randrange(DAY_MS // 2))
            digest = self.traffic.digest(f"session:{self.number}:{self.time}")
            session = str(uuid.UUID(bytes=self.time.to_bytes(6, "big") + b"\x70" + digest[:1] + b"\x80" + digest[1:8]))
            self.session = session
            self.traffic.sessions[session] = f"session of user {self.number} at {self.time}"
        self.time += self.rng.randrange(200, 60_000)
        return self.time


KINDS = [
    "identified", "anonymous", "personless", "personless_then_identified", "alias",
    "contested", "contested", "merge", "merge", "unicode", "long", "identified",
]
WEIGHTS = [40, 14, 8, 6, 5, 4, 4, 3, 3, 1, 1, 11]


class Traffic:
    """The hooks `opening`, `exposures` and `middle` are for mixed.py."""

    kind = "plain"
    start = START_MS
    window = WINDOW
    round = 50    # events of one user in a row
    turn = 0      # the share of all events after which `middle` comes
    user_type = User

    def __init__(self, seed, events, ns="r~"):
        if len(ns) != 2:
            raise ValueError("a namespace has 2 characters, so the 200 character limit hits the same ids")
        self.seed, self.events, self.ns = seed, events, ns
        self.companies = max(STREAMS, events // 400 // STREAMS * STREAMS)
        self.n = 0
        self.sessions = {}  # id -> a name that does not depend on the namespace
        count = max(48, events // 20)
        self.users = [self.user_type(self, number) for number in range(count)]

    def asked(self, count):
        """(distinct id, company) for which flags are asked."""
        users = self.users[:: max(1, len(self.users) // count)]
        return [(name, user.company) for user in users for name in (user.id, user.anon)] + [(f"{self.ns}stranger", "nowhere")]

    def digest(self, text):
        return hashlib.blake2b(f"{self.seed}:{self.ns}:{text}".encode(), digest_size=16).digest()

    def event(self, name, distinct_id, time_ms, properties, **extra):
        number = self.n
        self.n += 1
        return {
            "event": name,
            "distinct_id": distinct_id,
            "uuid": str(uuid.UUID(bytes=self.digest(f"event:{number}"), version=4)),
            "timestamp": iso(time_ms),
            "properties": {"n": number, "run": self.ns, **properties},
            **extra,
        }

    def web(self, user, name, distinct_id, properties=None, time_ms=None):
        rng = user.rng
        time_ms = time_ms or user.next_time()
        path = rng.choice(PATHS)
        return self.event(name, distinct_id, time_ms, {
            "$session_id": user.session,
            "$window_id": user.session,
            "$lib": "web",
            "$lib_version": "1.0.0",
            "$browser": user.browser,
            "$current_url": f"https://shop.example.com{path}",
            "$pathname": path,
            "$ip": f"203.0.113.{user.number % 254 + 1}",
            **(properties or {}),
        })

    def activity(self, user, distinct_id, properties=None):
        rng, pick = user.rng, user.rng.random()
        base = dict(properties or {})
        if pick < 0.55:
            return self.web(user, "$pageview", distinct_id, base)
        if pick < 0.75:
            label = rng.choice(["Buy", "Kaufen", "購入", "Save \"all\""])
            return self.web(user, "$autocapture", distinct_id, {
                **base,
                "$event_type": "click",
                "$elements": [
                    {"tag_name": "button", "$el_text": label, "attr__class": "btn btn-primary",
                     "attr__id": f"b{rng.randrange(5)}", "attr__data-attr": "cta", "nth_child": 2, "nth_of_type": 1},
                    {"tag_name": "a", "attr__href": "https://shop.example.com/buy?x=1&y=2", "nth_child": 1, "nth_of_type": 1},
                    {"tag_name": "body", "nth_child": 1, "nth_of_type": 1},
                ],
            })
        if pick < 0.9:
            return self.web(user, "item viewed", distinct_id, {
                **base, "price": rng.randrange(1, 100_000) / 100, "text": rng.choice(TEXTS),
                "nested": {"a": [1, 2.5, None, True], "ключ": "значение"}, "big": 9_007_199_254_740_991 - rng.randrange(9),
            })
        return self.web(user, "purchase", distinct_id, {
            **base, "amount": rng.randrange(100, 50_000), "currency": rng.choice(["EUR", "USD"]),
            "$groups": {"company": user.company},
        })

    def opening(self):
        return ()

    def exposures(self):
        return ()

    def middle(self):
        return ()

    def requests(self):
        ns, users = self.ns, self.users
        # PostHog numbers group types in order of arrival, so create them one by one.
        for kind in ("company", "project"):
            yield Batch(0, [self.group(kind, f"{ns}{kind}-0", {"name": "First"}, self.start)])
            yield Barrier()
        yield from self.opening()

        def visit(user):
            if user.kind in ("personless", "personless_then_identified"):
                extra = {"$process_person_profile": False}
            else:
                extra = {"$set": {"theme": user.rng.choice(["dark", "light"]), "run": ns},
                         "$set_once": {"$initial_referrer": user.rng.choice(["$direct", "https://news.example.org/"])}}
            return [self.web(user, "$pageview", user.anon, extra)] + [
                self.activity(user, user.anon, {k: v for k, v in extra.items() if k == "$process_person_profile"})
                for _ in range(user.rng.randrange(1, 4))]

        yield from self.per_user(users, visit)
        yield Barrier()

        def identify(user):
            if user.kind in ("anonymous", "personless"):
                return []
            if user.kind == "alias":
                return [self.web(user, "$create_alias", user.anon, {"alias": user.id, "distinct_id": user.anon}),
                        self.web(user, "$set", user.anon, {"$set": user.person_properties()})]
            return [self.web(user, "$identify", user.id, {
                "$anon_distinct_id": user.anon, "$set": user.person_properties(),
                "$set_once": {"first_plan": user.plan, "$initial_referrer": "must not replace"}})]

        yield from self.per_user(users, identify)
        yield Barrier()
        yield from self.exposures()

        # Pairs of users who claim each other's id. An identify must not steal an id
        # of an identified person; $merge_dangerously must merge the two.
        pairs = {kind: [user for user in users if user.kind == kind] for kind in ("contested", "merge")}
        claims = []
        for first, second in zip(pairs["contested"][::2], pairs["contested"][1::2]):
            shared = f"{ns}shared-{first.number}"
            claims.append((first, second, shared))
        yield Batch(0, [self.web(first, "$identify", first.id, {"$anon_distinct_id": shared}) for first, _, shared in claims])
        yield Barrier()
        yield Batch(0, [self.web(second, "$identify", second.id, {"$anon_distinct_id": shared}) for _, second, shared in claims])
        yield Batch(0, [self.web(into, "$merge_dangerously", into.id, {"alias": gone.id})
                        for into, gone in zip(pairs["merge"][::2], pairs["merge"][1::2])])
        yield Barrier()

        # From here on one person has one active id. Two ids that change the same
        # person at the same time give a random winner, also in PostHog.
        gone = self.gone = {user.id for user in pairs["merge"][1::2]}

        companies = []

        def changes(user):
            if user.kind in ("anonymous", "personless") or user.id in gone:
                return []
            current = user.id
            events = [
                self.web(user, "plan changed", current, {"$set": {"plan": user.rng.choice(PLANS), "bio": user.rng.choice(TEXTS)}}),
                self.web(user, "$set", current, {"$set": {"seats": user.rng.randrange(100, 200)}, "$unset": ["ratio"]}),
                self.web(user, "$set", current, {"$set_once": {"first_plan": "must not replace", "vip": user.number % 7 == 0}}),
            ]
            # Once per group: of several changes in one batch PostHog keeps a random one.
            if user.company not in companies:
                companies.append(user.company)
                events.append(self.group("company", user.company, {
                    "name": f"Company {user.number}", "size": user.rng.randrange(1000),
                    "industry": user.rng.choice(["tech", "farming", "médias"])}, user.next_time()))
            return events

        yield from self.per_user(users, changes)
        yield Barrier()

        sample = [user for user in users if user.kind == "identified"][:20]
        # Late: happened before everything else, arrives now. Its $set still wins.
        yield Batch(0, [self.web(user, "late", user.id, {"$set": {"last_arrival": "late"}}, time_ms=self.start - 40 * DAY_MS + user.number)
                        for user in sample])
        # Replaces one property of a group and keeps the others.
        yield Batch(3, [self.group("company", company, {"size": 5000 + number}, self.start + DAY_MS) for number, company in enumerate(companies[:20])])
        # A retry of a batch, with the same uuids. PostHog shows both until
        # ClickHouse merges them, see Run.stored_twice.
        repeated = [self.web(user, "sent twice", user.id) for user in sample]
        yield Batch(0, repeated)
        yield Batch(0, repeated)
        # Wrong clocks, with and without sent_at.
        for error in (7200, -86_400 * 3):
            batch = [self.event("wrong clock", f"{ns}clock-{error}", 0, {}, age_ms=age) for age in (0, 60_000, 3_600_000)]
            yield Batch(2, batch, clock_error=error)
        yield Batch(2, [self.event("far future", f"{ns}clock-future", self.start + 9 * 365 * DAY_MS, {}),
                        self.event("long ago", f"{ns}clock-past", self.start - 27 * 365 * DAY_MS, {})])
        yield Barrier()

        turned = False
        while self.n < self.events:
            if not turned and self.n >= self.events * self.turn:
                turned = True
                yield from self.middle()
            per = min(self.round, max(1, (self.events - self.n) // len(users)))

            def fill(user, per=per):
                if self.n >= self.events or user.id in gone:
                    return []
                if user.kind.startswith("personless") and user.kind != "personless_then_identified":
                    return [self.activity(user, user.anon, {"$process_person_profile": False}) for _ in range(per)]
                current = user.anon if user.kind == "anonymous" else user.id
                return [self.activity(user, current) for _ in range(per)]

            yield from self.per_user(users, fill)
        yield Barrier()

    def group(self, kind, key, properties, time_ms):
        return self.event("$groupidentify", f"{self.ns}sets-{key[2:]}", time_ms, {
            "$group_type": kind, "$group_key": key, "$group_set": {"run": self.ns, **properties}})

    def per_user(self, users, make):
        """Batches per stream, users in a fixed order. Alternates how they are sent."""
        waiting = [[] for _ in range(STREAMS)]
        for user in users:
            queue = waiting[user.stream]
            queue.extend(make(user))
            if len(queue) >= BATCH:
                yield self.transport(user.stream, queue)
                waiting[user.stream] = []
        for stream, queue in enumerate(waiting):
            if queue:
                yield self.transport(stream, queue)

    @staticmethod
    def transport(stream, events):
        path, gzip = [("/batch/", False), ("/batch/", True), ("/e/", True), ("/i/v0/e/", False)][events[0]["properties"]["n"] % 4]
        return Batch(stream, events, path, gzip)


def traffic_of(kind, *args):
    if kind == "mixed":
        from mixed import Mixed   # it builds on this file

        return Mixed(*args)
    if kind == "full":
        from full import Full

        return Full(*args)
    return Traffic(*args)


def fingerprint(seed, events, ns, kind="plain"):
    """Two recordings are comparable only if the same requests were sent."""
    found = hashlib.blake2b(digest_size=8)
    for item in traffic_of(kind, seed, events, ns).requests():
        found.update(b"|" if isinstance(item, Barrier) else json.dumps(dataclasses.asdict(item), sort_keys=True).encode())
    return found.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--events", type=int, default=1000)
    parser.add_argument("--ns", default="r~")
    parser.add_argument("--kind", choices=("plain", "mixed", "full"), default="plain")
    args = parser.parse_args()
    traffic = traffic_of(args.kind, args.seed, args.events, args.ns)
    for item in traffic.requests():
        line = {"barrier": True} if isinstance(item, Barrier) else dataclasses.asdict(item)
        print(json.dumps(line, ensure_ascii=False, separators=(",", ":")))
    print(f"{traffic.n} events, {len(traffic.users)} users", file=sys.stderr)


if __name__ == "__main__":
    main()
