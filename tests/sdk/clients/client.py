"""Calls posthog-python like an application does and reports every call.
Argument: settings as JSON. Works with versions 3 and 8."""

import json
import sys
import urllib.request
from datetime import datetime, timedelta, timezone

from posthog import Posthog
from posthog.version import VERSION

settings = json.loads(sys.argv[1])
OLD = VERSION.startswith("3.")


def say(**line):
    print(json.dumps(line), flush=True)


def control(path):
    request = urllib.request.Request(f"{settings['host']}/__control/{path}", method="POST")
    urllib.request.urlopen(request, timeout=60).read()


def new_client(**more):
    return Posthog(settings["token"], host=settings["host"], flush_interval=0.5, **more)


client = new_client()


def capture(event, distinct_id, properties=None, **more):
    properties = properties or {}
    client.capture(event=event, distinct_id=distinct_id, properties=dict(properties), **more)
    at = more.get("timestamp")
    sent = {"event": event, "distinct_id": distinct_id, "properties": properties}
    say(sent={**sent, "timestamp": at.isoformat()} if at else sent)


# Capture
capture("single event", "user-1", {
    "text": "Grüße 😀 \" \\ \n", "number": 12.5, "big": 9007199254740991, "no": False, "none": None,
    "list": [1, "two", {"three": 3}], "nested": {"a": {"b": {"c": "d"}}},
})
capture("event with a time", "user-1", timestamp=datetime.now(timezone.utc) - timedelta(days=3))
client.flush()

# Batches of 100 and a rest
for index in range(250):
    capture("batch event", f"batch-user-{index % 7}", {"index": index})
client.flush()

# Persons. Version 8 has no identify().
if OLD:
    client.identify("user-2", {"plan": "pro", "city": "Berlin"})
    say(sent={"event": "$identify", "distinct_id": "user-2"})
else:
    client.set(distinct_id="user-2", properties={"plan": "pro", "city": "Berlin"})
    say(sent={"event": "$set", "distinct_id": "user-2"})
client.set_once(distinct_id="user-2", properties={"first": "one"})
say(sent={"event": "$set_once", "distinct_id": "user-2"})
capture("with properties", "user-2", {"$set": {"city": "Paris"}, "$set_once": {"first": "two"}})
say(person={"distinct_id": "user-2", "properties": {"plan": "pro", "city": "Paris", "first": "one"}})
capture("before alias", "user-3-old")
client.flush()
client.alias("user-3-old", "user-3")
say(sent={"event": "$create_alias", "distinct_id": "user-3-old", "properties": {"alias": "user-3"}})
capture("after alias", "user-3")
say(same=["user-3", "user-3-old"])
client.flush()

# Groups
client.group_identify("company", "acme", {"size": 5, "name": "Acme"}, distinct_id="user-1")
say(sent={"event": "$groupidentify", "distinct_id": "user-1",
          "properties": {"$group_type": "company", "$group_key": "acme"}})
say(group={"key": "acme", "properties": {"size": 5, "name": "Acme"}})
capture("in a group", "user-1", groups={"company": "acme"})
client.flush()


def parsed(payload):
    """The versions differ in whether they parse the JSON text."""
    try:
        return json.loads(payload)
    except (TypeError, ValueError):
        return payload


# Flags, from the server and with local evaluation
def flags(client, how, **options):
    for index in range(12):
        user, company = f"flag-user-{index}", f"company-{index}"
        plan = "pro" if index % 2 else "free"
        about = {"person_properties": {"plan": plan}, "groups": {"company": company}, **options}
        named = {"how": how, "user": user, "plan": plan, "company": company}
        values = client.get_all_flags(user, **about) or {}
        for key in ["half", "variant", "pro-only", "company-half", "switched-off"]:
            say(flag={**named, "key": key, "value": values.get(key, False)})
        value = client.get_feature_flag("variant", user, **about)
        payload = client.get_feature_flag_payload("variant", user, match_value=value, **about)
        payload = parsed(payload)
        say(flag={**named, "key": "variant", "value": value, "payload": payload})


flags(client, "server")
local = new_client(**({"personal_api_key": settings["personalKey"]} if OLD else {"secret_key": settings["secretKey"]}))
local.load_feature_flags()
flags(local, "local", only_evaluate_locally=True)
local.shutdown()

# The server refuses twice, then works again. Nothing may be lost.
control("refuse?count=2")
for index in range(3):
    capture("during outage", "user-1", {"index": index})
client.flush()
control("wait-until-accepted")
capture("after outage", "user-1")
control("refuse-flags?on=1")
try:
    say(unavailable=client.get_feature_flag("half", "flag-user-outage"))
except Exception as error:
    say(unavailable=f"threw {error}")
control("refuse-flags?on=0")

# Opt out
client.disabled = True
client.capture(event="while opted out", distinct_id="user-1")
say(forbidden="while opted out")
client.disabled = False
capture("after opting in", "user-1")

# What is still queued must go out when the process ends, without a call to
# shutdown(): the SDK registers itself with atexit.
for index in range(5):
    capture("at exit", "user-1", {"index": index})
say(done=True)
