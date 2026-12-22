"""Usage: python python_runner.py <base url> [old]. All data is synthetic."""
import sys
from datetime import datetime, timezone

from posthog import Posthog

BASE, OLD = sys.argv[1], len(sys.argv) > 2
TOKEN = "phc_fixture_project_token"


def client(name, **kw):
    return Posthog(TOKEN, host=f"{BASE}/~{name}", **kw)


def track(ph):
    if OLD:
        cap = lambda event, **kw: ph.capture("user-1", event, **kw)
    else:
        cap = lambda event, **kw: ph.capture(event, distinct_id="user-1", **kw)
    cap("signup", properties={"plan": "pro", "$set": {"email": "ada@example.com"}, "$set_once": {"first_plan": "free"}})
    cap("grouped", groups={"organization": "acme"})
    cap("backdated", timestamp=datetime(2025, 1, 2, 3, 4, 5, 678000, tzinfo=timezone.utc))
    if OLD:
        ph.identify("user-1", {"email": "ada@example.com"})
        ph.group_identify("organization", "acme", {"name": "Acme"})
    else:
        ph.set(distinct_id="user-1", properties={"email": "ada@example.com"})
        ph.group_identify("organization", "acme", {"name": "Acme"}, distinct_id="user-1")
    ph.alias("anon-1", "user-1")


def basic(name, **kw):
    ph = client(name, **kw)
    track(ph)
    ph.shutdown()


def flags(name):
    ph = client(name)
    ph.get_all_flags_and_payloads("user-1", groups={"organization": "acme"}, person_properties={"plan": "pro"},
                                  group_properties={"organization": {"size": "10"}})
    ph.get_feature_flag("beta", "user-1", person_properties={"plan": "pro"})
    ph.shutdown()


def local(name):
    ph = client(name, personal_api_key="phs_fixture_secret_key", poll_interval=100000)
    ph.load_feature_flags()
    ph.get_feature_flag("beta", "user-1", person_properties={"plan": "pro"})
    ph.get_feature_flag("remote-only", "user-1", person_properties={"plan": "pro"})
    ph.load_feature_flags()
    if hasattr(ph, "get_remote_config_payload"):
        ph.get_remote_config_payload("beta")
    ph.shutdown()


if OLD:
    basic("python-old")
    basic("python-old-gzip", gzip=True)
    flags("python-old-flags")
    local("python-old-local-evaluation")
else:
    basic("python-basic")
    for codec in ("gzip", "deflate", "zstd"):
        basic(f"python-{codec}", capture_compression=codec)
    basic("python-historical", historical_migration=True)
    basic("python-retry-503")
    flags("python-flags")
    local("python-local-evaluation")
print("python: ok")
