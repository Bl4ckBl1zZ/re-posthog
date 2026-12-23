"""Traffic for the fifth snapshot: that of mixed.py, and what only some pages show: bots by
their user agent, AI events, exceptions that become issues, and recordings.

Recordings are not events of this traffic. PostHog refuses those older than 7 days, so
`recordings()` has times relative to the start, and collect.py sends them once.
"""

import random
import uuid

from mixed import Mixed
from traffic import DAY_MS, Barrier, Batch

# PostHog keeps the texts of AI events for 30 days, so all of this happens in the second half.
LATER = 14 * DAY_MS
BROWSER_AGENTS = [
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36",
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Safari/605.1.15",
    "Mozilla/5.0 (Android 15; Mobile; rv:145.0) Gecko/145.0 Firefox/145.0",
    "", None,   # an agent that is empty, and one that nobody sent
]
BOT_AGENTS = [
    "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
    "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; GPTBot/1.2; +https://openai.com/gptbot)",
    "Mozilla/5.0 (compatible; ClaudeBot/1.0; +claudebot@example.com)",
    "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)",
    "Mozilla/5.0 (compatible; AhrefsBot/7.0; +http://ahrefs.com/robot/)",
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/142.0.0.0 Safari/537.36",
    "curl/8.9.1", "python-requests/2.32.3", "PERPLEXITYBOT/1.0", "UptimeRobot/2.0",
]
MODELS = [("openai", "gpt-4o-mini"), ("openai", "gpt-4o-2024-08-06"), ("anthropic", "claude-sonnet-4-5"),
          ("anthropic", "claude-3-5-haiku-20241022"), ("gemini", "gemini-2.5-flash"), ("example", "a-model-nobody-knows")]
TOOLS = ["search", "get_weather", "add_to_cart"]
QUESTIONS = ["Where is my order?", "Wie wird das Wetter? 🦔", "山への行き方", "Compare 3 shoes under 50 €"]


def frame(platform, file, function, line, in_app=True, **more):
    return {"platform": platform, "filename": file, "function": function, "lineno": line, "in_app": in_app, **more}


def thrown(kind, value, *frames, handled=False):
    stack = {"stacktrace": {"type": "raw", "frames": list(frames)}} if frames else {}
    return {"type": kind, "value": value, "mechanism": {"handled": handled, "type": "generic", "synthetic": False}, **stack}


def python(function, line, file="shop/orders.py", **more):
    return frame("python", file, function, line, module=file.removesuffix(".py").replace("/", "."), **more)


def script(function, line, file="app.js"):
    # The address does not exist anywhere, so no source map is ever found.
    return frame("web:javascript", f"https://shop.example.invalid/static/{file}", function, line, colno=7)


# What makes two exceptions one issue. Each takes a random generator: what it changes must not matter,
# or must, and both sides have to agree on it.
def errors():
    lib = {"$lib": "posthog-python", "$lib_version": "7.40.0"}
    return {
        "message changes": lambda rng: ({**lib}, [thrown("ValueError", f"bad order {rng.randrange(99)}", python("main", 5), python("load", 12))]),
        "line changes": lambda rng: ({**lib}, [thrown("KeyError", "'price'", python("total", rng.choice([20, 21, 44])))]),
        "library frames": lambda rng: ({**lib}, [thrown("TimeoutError", "timed out", python("ask", 3), python("read", 900, "site/http.py", in_app=False))]),
        "only library frames": lambda rng: ({**lib}, [thrown("OSError", "gone", python("read", 901, "site/http.py", in_app=False), python("open", 7, "site/io.py", in_app=False))]),
        "chain": lambda rng: ({**lib}, [thrown("RuntimeError", "could not pay", python("pay", 30)), thrown("ConnectionError", "refused", python("send", 8, "shop/bank.py"))]),
        "no stack, numbers": lambda rng: ({**lib}, [thrown("Warning", f"Order {rng.randrange(10_000)} took {rng.randrange(99)} ms", handled=True)]),
        "no stack, words": lambda rng: ({**lib}, [thrown("Warning", f"No {rng.choice(['shoes', 'socks'])} left", handled=True)]),
        "context": lambda rng: ({**lib}, [thrown("ZeroDivisionError", "division by zero", {**python("share", 2), "context_line": "    return 1 / n",
                                          "pre_context": ["def share(n):"], "post_context": []})]),
        "browser": lambda rng: ({}, [thrown("TypeError", "x is undefined", script("click", 1), script("render", 40, "vendor.js"))]),
        "browser anonymous": lambda rng: ({}, [thrown("TypeError", f"Cannot read '{rng.choice('ab')}'", script("?", 3))]),
        "browser unicode": lambda rng: ({}, [thrown("Fehler", "Größe fehlt 🦔", script("größe", 9, "größe.js"))]),
        "own fingerprint": lambda rng: ({**lib, "$exception_fingerprint": "checkout is down"}, [thrown(rng.choice(["A", "B"]), "down", python(rng.choice("xy"), 1))]),
        "node": lambda rng: ({"$lib": "posthog-node", "$lib_version": "5.9.0"}, [thrown("Error", "ENOENT", frame("node:javascript", "/srv/app/index.js", "start", 11, module="index.js"))]),
        "two levels": lambda rng: ({**lib, "$exception_level": rng.choice(["error", "warning"])}, [thrown("PermissionError", "no", python("write", 77))]),
    }


class Full(Mixed):
    kind = "full"
    start = 1_795_392_000_000   # 2026-11-23, a Monday
    window = ("2026-11-23", "2026-12-21")
    round = 3
    turn = 0.55

    def is_bot(self, user):
        return user.number % 5 == 4

    def session(self, user):
        rng = random.Random(f"{self.seed}:agent:{self.sessions[user.session]}")
        agent = rng.choice(BOT_AGENTS if self.is_bot(user) else BROWSER_AGENTS)
        return {**super().session(user), **({} if agent is None else {"$raw_user_agent": agent})}

    def later(self, user):
        """A new session in the second half."""
        user.session, user.time = None, max(user.time, self.start + LATER)

    def who(self, user):
        return getattr(user, "device", user.anon if user.kind == "anonymous" else user.id)

    def middle(self):
        yield from super().middle()
        # Different programs of PostHog take events, AI events and exceptions, each at its own
        # pace, so they do not come at the same time for one person.
        active = [user for user in self.users if not user.kind.startswith("personless") and user.id not in self.gone]
        yield from self.per_user([user for user in active if self.is_bot(user)], self.requests_of_bots)
        yield Barrier()
        yield from self.per_user([user for user in active if not self.is_bot(user)][:60], self.conversations)
        yield Barrier()
        # The first exception of an issue names it, so those come one by one.
        for place, (name, make) in enumerate(errors().items()):
            user = active[place]
            yield Batch(0, [self.exception(user, name, make, self.start + LATER - DAY_MS + place * 1000)])
            yield Barrier()
        yield from self.per_user(active, self.exceptions)
        yield Barrier()

    def requests_of_bots(self, user):
        """What a server logs. `$lib` of an SDK that has no user agent says nothing about bots."""
        self.later(user)
        return [self.web(user, "$http_log", self.who(user), {"$lib": user.rng.choice(["web", "posthog-node"]), "$http_status": user.rng.choice([200, 404])})
                for _ in range(user.rng.randrange(1, 5))]

    def exception(self, user, name, make, time_ms=None):
        more, thrown_ones = make(user.rng)
        properties = {**more, "kind of error": name, "$exception_list": thrown_ones, "$exception_level": more.get("$exception_level", "error")}
        if time_ms is None:
            return self.web(user, "$exception", self.who(user), properties)
        return self.event("$exception", self.who(user), time_ms, properties)

    def exceptions(self, user):
        self.later(user)
        kinds, rng = list(errors().items()), user.rng
        # The first ones are the most frequent.
        chosen = rng.choices(kinds, [len(kinds) - place for place in range(len(kinds))], k=rng.randrange(0, 5))
        return [self.exception(user, name, make) for name, make in chosen]

    def conversations(self, user):
        self.later(user)
        return [event for number in range(user.rng.randrange(1, 4)) for event in self.trace(user, number)]

    def trace(self, user, number):
        """A trace with a span in it, and calls in both. Some calls fail, some have their own price."""
        rng, trace = user.rng, f"{self.ns}trace-{user.number}-{number}"
        base = {"$ai_trace_id": trace, "$ai_lib": "posthog-ai", "$lib": "posthog-python", "$lib_version": "7.40.0"}
        if rng.random() < 0.7:
            base["$ai_session_id"] = f"{self.ns}chat-{user.number}"
        question = rng.choice(QUESTIONS)

        def ai(name, **properties):
            return self.event(name, self.who(user), user.next_time(), {**base, **{f"$ai_{key}": value for key, value in properties.items()}})

        def call(place, parent):
            provider, model = rng.choice(MODELS)
            tools = rng.sample(TOOLS, rng.randrange(3))
            said = {"role": "assistant", "content": rng.choice(["Yes.", "Nein, leider nicht.", ""])}
            if tools:
                said["tool_calls"] = [{"type": "function", "id": f"call-{one}", "function": {"name": one, "arguments": "{\"q\": 1}"}} for one in tools]
            answer = dict(
                provider=provider, model=model, span_id=f"{trace}-call-{place}", parent_id=parent, span_name=f"call {place}",
                input=[{"role": "system", "content": "Help."}, {"role": "user", "content": question}], output_choices=[said],
                input_tokens=rng.randrange(10, 5000), output_tokens=rng.randrange(1, 900), latency=rng.randrange(100, 9000) / 1000,
                http_status=200, base_url="https://api.example.com/v1", stream=rng.random() < 0.5,
                tools=[{"type": "function", "function": {"name": one, "parameters": {}}} for one in TOOLS])
            pick = rng.random()
            if pick < 0.2:
                answer |= dict(is_error=True, error=f"Rate limit reached, try again in {rng.randrange(60)} s", http_status=429, output_tokens=0, output_choices=[])
            elif pick < 0.4:
                answer |= dict(cache_read_input_tokens=rng.randrange(1, 2000), cache_creation_input_tokens=rng.randrange(1, 500))
            elif pick < 0.5:
                answer |= dict(reasoning_tokens=rng.randrange(1, 500))
            elif pick < 0.6:
                answer |= dict(input_token_price=0.000002, output_token_price=0.00001)
            elif pick < 0.7:
                answer |= dict(input_cost_usd=0.01, output_cost_usd=0.02, total_cost_usd=0.03)
            elif pick < 0.75:
                del answer["input_tokens"], answer["output_tokens"]
            return ai("$ai_generation", **answer)

        span = f"{trace}-span"
        events = [call(1, trace), ai("$ai_span", span_id=span, parent_id=trace, span_name="look up", latency=rng.randrange(1, 5000) / 1000,
                                     input_state={"q": question}, output_state=["a", 1], is_error=rng.random() < 0.1)]
        events += [call(place + 2, span) for place in range(rng.randrange(3))]
        if rng.random() < 0.4:
            events.append(ai("$ai_embedding", span_id=f"{trace}-embedding", parent_id=span, provider="openai", model="text-embedding-3-small",
                             input=question, input_tokens=rng.randrange(1, 400), latency=0.125, http_status=200))
        if rng.random() < 0.8:   # some SDKs send no trace, only what is in it
            events.append(ai("$ai_trace", span_name=rng.choice(["chat", "Suche"]), input_state={"messages": [question]}, output_state={"answer": "Yes."},
                             **({"latency": rng.randrange(100, 20_000) / 1000} if rng.random() < 0.7 else {})))
        if rng.random() < 0.3:
            events.append(ai("$ai_metric", metric_name="accuracy", metric_value=str(rng.randrange(100) / 100)))
        if rng.random() < 0.3:
            events.append(ai("$ai_feedback", feedback_text=rng.choice(["Great", "schlecht 👎"])))
        return events

    def recordings(self, count=30):
        """Of users whom nothing merges, after `requests()` has run or not."""
        users = [user for user in self.users if user.kind == "identified"][20:20 + count]
        return [Recording(self, user, number) for number, user in enumerate(users)]


class Recording:
    def __init__(self, traffic, user, number):
        self.traffic, self.user, self.number = traffic, user, number
        self.name = f"recording {number}"
        rng = random.Random(f"{traffic.seed}:recording:{number}")
        self.age_ms = 3_600_000 + rng.randrange(5 * DAY_MS)
        self.parts = [self.window(rng, window) for window in range(1 + number % 2)]

    def window(self, rng, window):
        """rrweb events with times from the start: a page, and what somebody did there."""
        at, html = window * 60_000, lambda number, name, *inside: {"type": 2, "id": number, "tagName": name, "attributes": {}, "childNodes": list(inside)}
        url = f"https://shop.example.com/{['', 'pricing', 'docs/install'][self.number % 3]}?window={window}"
        items = [(at, 4, {"href": url, "width": 1280, "height": 720}),
                 (at + 1, 2, {"node": {"type": 0, "id": 1, "childNodes": [html(2, "html", html(3, "head"), html(4, "body", html(5, "input")))]},
                              "initialOffset": {"top": 0, "left": 0}})]
        for step in range(rng.randrange(10, 80)):
            # Breaks of over 5 s are time without activity.
            at += rng.choice([rng.randrange(50, 2000), rng.randrange(50, 2000), rng.randrange(5_500, 40_000)])
            items.append((at, *rng.choice([
                (3, {"source": 1, "positions": [{"x": step, "y": step, "id": 5, "timeOffset": 0}]}),
                (3, {"source": 2, "type": 2, "id": 5, "x": 5, "y": 5}),
                (3, {"source": 5, "text": "*" * (step % 5), "isChecked": False, "id": 5}),
                (3, {"source": 3, "id": 1, "x": 0, "y": step}),
                (3, {"source": 0, "texts": [], "attributes": [], "removes": [], "adds": []}),
                (6, {"plugin": "rrweb/console@1", "payload": {"level": rng.choice(["log", "info", "warn", "error"]), "trace": [], "payload": [f'"step {step}"']}}),
            ])))
        return items

    def requests(self, now_ms):
        """Its session id and the events to send, one request each."""
        start = now_ms - self.age_ms
        def identifier(name):
            digest = self.traffic.digest(f"{self.name}:{name}")
            return str(uuid.UUID(bytes=start.to_bytes(6, "big") + b"\x70" + digest[:1] + b"\x80" + digest[1:8]))
        session, sent = identifier("session"), []
        for window, items in enumerate(self.parts):
            half = len(items) // 2
            for place, part in enumerate((items[:half], items[half:])):
                data = [{"type": kind, "timestamp": start + at, "data": content} for at, kind, content in part]
                sent.append({"event": "$snapshot", "uuid": str(uuid.UUID(bytes=self.traffic.digest(f"{self.name}:{window}:{place}"), version=4)), "properties": {
                    "distinct_id": self.user.id, "$session_id": session, "$window_id": identifier(f"window {window}"), "$snapshot_source": "web",
                    "$snapshot_bytes": len(str(part)), "$snapshot_data": data, "$lib": "web", "$lib_version": "1.300.0"}})
        return session, sent

