"""More varied traffic than traffic.py, for the fourth snapshot: merges in the middle
of the data, properties that change their type, times with offsets, a flag with
variants, and what web analytics needs. The clocks change in it twice: 2026-10-25 in
Berlin and 2026-11-01 in New York.
"""

import datetime
import random

from traffic import DAY_MS, PATHS, TEXTS, Barrier, Batch, Traffic

FLAG = "checkout"
VARIANTS = ("control", "test", "third")
# The first value that PostHog sees decides the type of a property, see `opening`.
FIRST = {"mixed_number": 1.5, "mixed_text": "a", "mixed_bool": True, "mixed_day": "2026-10-20T10:00:00Z"}
MIXED = [0, 1, -3, 2.5, 1e21, "1", "2.5", "007", " 7", "abc", "", "true", "True", "false", True, False, None,
         [1, "a", None], {"a": 1}, "2026-10-21", "2026-10-21T08:30:00+02:00", "null", "🦔"]
ZONES = [("Europe/Berlin", 120), ("America/New_York", -240), ("Asia/Kolkata", 330), ("Pacific/Auckland", 780), ("America/St_Johns", -150)]
SOURCES = [
    {}, {}, {"$referrer": "$direct", "$referring_domain": "$direct"},
    {"$referrer": "https://www.google.com/", "$referring_domain": "www.google.com"},
    {"$referrer": "https://www.google.com/", "$referring_domain": "www.google.com", "gclid": "abc", "utm_source": "google", "utm_medium": "cpc", "utm_campaign": "Autumn Sale"},
    {"$referrer": "https://news.example.org/a", "$referring_domain": "news.example.org"},
    {"utm_source": "newsletter", "utm_medium": "email", "utm_campaign": "welcome", "utm_content": "top", "utm_term": "shoes"},
    {"$referrer": "https://www.facebook.com/", "$referring_domain": "www.facebook.com", "utm_source": "facebook", "utm_medium": "paid"},
    {"$referrer": "https://chatgpt.com/", "$referring_domain": "chatgpt.com"},
]
DEVICES = [
    {"$device_type": "Desktop", "$os": "Windows", "$viewport_width": 1920, "$viewport_height": 1080},
    {"$device_type": "Desktop", "$os": "Mac OS X", "$viewport_width": 1440, "$viewport_height": 900},
    {"$device_type": "Mobile", "$os": "Android", "$viewport_width": 412, "$viewport_height": 915},
    {"$device_type": "Tablet", "$os": "iOS", "$viewport_width": 820, "$viewport_height": 1180},
]


def with_offset(ms, minutes):
    zone = datetime.timezone(datetime.timedelta(minutes=minutes))
    at = datetime.datetime.fromtimestamp(ms // 1000, zone).replace(microsecond=ms % 1000 * 1000)
    return at.isoformat(timespec="milliseconds")


class Mixed(Traffic):
    kind = "mixed"
    start = 1_791_763_200_000   # 2026-10-12, a Monday
    window = ("2026-10-12", "2026-11-09")
    round = 4
    turn = 0.7

    def event(self, name, distinct_id, time_ms, properties, **extra):
        event = super().event(name, distinct_id, time_ms, properties, **extra)
        if "age_ms" not in event and event["properties"]["n"] % 3 == 1:
            event["timestamp"] = with_offset(time_ms, ZONES[event["properties"]["n"] % len(ZONES)][1])
        return event

    def session(self, user):
        """What stays the same in one session."""
        rng = random.Random(f"{self.seed}:{self.sessions[user.session]}")
        return {**rng.choice(SOURCES), **rng.choice(DEVICES), "$timezone": ZONES[user.number % len(ZONES)][0],
                "$browser_language": rng.choice(["de-DE", "en-US", "ja"]), "$host": rng.choice(["shop.example.com", "www.example.com"]),
                "$geoip_country_code": user.country, "$geoip_country_name": user.country}

    def web(self, user, name, distinct_id, properties=None, time_ms=None):
        time_ms = time_ms or user.next_time()
        rng = user.rng
        path = rng.choice(PATHS)
        if rng.random() < 0.4:
            path = rng.choice([f"/items/{rng.randrange(9)}", f"/items/{rng.randrange(9)}/", "/docs/", "/blog/2026/10/hello-world", "/search"])
        session = self.session(user)
        query = rng.choice(["", "", "?ref=a", "?ref=b#top"])
        own = {**session, "$pathname": path, "$current_url": f"https://{session['$host']}{path}{query}",
               f"$feature/{self.ns[0]}_{FLAG}": getattr(user, "variant", None)}
        own = {key: value for key, value in own.items() if value is not None}
        return super().web(user, name, distinct_id, {**own, **(properties or {})}, time_ms)

    def activity(self, user, distinct_id, properties=None):
        rng, base = user.rng, dict(properties or {})
        # Never two active ids at the same time: which one wins a property is random.
        distinct_id = getattr(user, "device", distinct_id)
        pick = rng.random()
        if pick < 0.06:
            return self.web(user, "$pageleave", distinct_id, {
                **base, "$prev_pageview_pathname": rng.choice(PATHS), "$prev_pageview_duration": rng.randrange(1, 600_000) / 1000,
                "$prev_pageview_max_scroll_percentage": rng.randrange(101) / 100, "$prev_pageview_max_content_percentage": rng.randrange(101) / 100})
        if pick < 0.12:
            return self.web(user, "$web_vitals", distinct_id, {
                **base, "$web_vitals_LCP_value": rng.randrange(500, 6000) / 1.5, "$web_vitals_INP_value": rng.randrange(20, 700),
                "$web_vitals_CLS_value": rng.randrange(400) / 1000, "$web_vitals_FCP_value": rng.randrange(300, 4000)})
        if pick < 0.16:
            url = rng.choice(["https://partner.example.net/a?x=1", "https://partner.example.net/a?x=2", "https://other.example.org/"])
            return self.web(user, "$autocapture", distinct_id, {
                **base, "$event_type": "click", "$external_click_url": url,
                "$elements": [{"tag_name": "a", "$el_text": "Partner", "attr__href": url, "nth_child": 1, "nth_of_type": 1}]})
        if pick < 0.2:
            return self.web(user, "$screen", distinct_id, {**base, "$screen_name": rng.choice(["Home", "Cart", "Profile"])})
        if pick < 0.22:
            return self.web(user, "$rageclick", distinct_id, base)
        return super().activity(user, distinct_id, {**base, **{key: rng.choice(MIXED) for key in FIRST if rng.random() < 0.8}})

    def opening(self):
        """One event alone, so that the types do not depend on who is first."""
        yield Batch(0, [self.event("types", f"{self.ns}types", self.start, {**FIRST, "$set": {**FIRST, "run": self.ns}})])
        yield Barrier()

    def exposures(self):
        flag = f"{self.ns[0]}_{FLAG}"

        def called(user):
            rng = user.rng
            variant = rng.choices([*VARIANTS, False, None], [30, 30, 25, 5, 10])[0]
            if variant is None:
                return []   # never asked for the flag
            answers = [variant] * rng.randrange(1, 4)
            if variant and rng.random() < 0.06:
                answers.append(rng.choice(VARIANTS))
            user.variant = variant or None
            plain = user.kind in ("personless", "personless_then_identified")
            extra = {"$process_person_profile": False} if user.kind == "personless" else {}
            who = user.anon if plain or user.kind == "anonymous" else user.id
            return [self.web(user, "$feature_flag_called", who, {
                **extra, "$feature_flag": flag, "$feature_flag_response": answer, "$groups": {"company": user.company}}) for answer in answers]

        yield from self.per_user(self.users, called)
        yield Barrier()

    def middle(self):
        """Merges of persons who both have a history."""
        yield Barrier()
        late = [user for user in self.users if user.kind == "anonymous"][::2]
        known = [user for user in self.users if user.kind == "identified"][20:]
        pairs = list(zip(known[:24:2], known[1:24:2]))
        devices = known[24:44]

        def identify(user):
            if user not in late:
                return []
            user.kind = "identified late"
            return [self.web(user, "$identify", user.id, {"$anon_distinct_id": user.anon, "$set": user.person_properties()})]

        yield from self.per_user(self.users, identify)
        yield Batch(0, [self.web(into, "$merge_dangerously", into.id, {"alias": gone.id}) for into, gone in pairs])
        self.gone.update(gone.id for _, gone in pairs)
        for user in devices:
            user.device = f"{self.ns}device-{user.number}"
        yield Batch(1, [self.web(user, "$create_alias", user.id, {"alias": user.device, "distinct_id": user.id}) for user in devices])
        yield Barrier()

        def change(user):
            if not user.kind.startswith("identified") or user.id in self.gone:
                return []
            rng = user.rng
            return [self.web(user, "$set", user.id, {"$set": {
                **{key: rng.choice(MIXED) for key in FIRST}, "seats": rng.choice([rng.randrange(100, 200), str(rng.randrange(100, 200))]),
                "bio": rng.choice(TEXTS)}})]

        yield from self.per_user(self.users, change)
        yield Barrier()
