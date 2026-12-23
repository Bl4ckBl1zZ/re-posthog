"""Makes an experiment in the reference PostHog. Its API for experiments belongs to the
licensed part, which we do not use. What calculates the results is open source, and
only needs a row in the table.
"""

import json
import subprocess

FILL = {"boolean": "false", "timestamp with time zone": "now()", "jsonb": "'{}'", "integer": "0", "bigint": "0"}


def sql(text):
    find = ["docker", "ps", "-q", "--filter", "label=job=rewrite", "--filter", "label=com.docker.compose.service=db"]
    container = subprocess.run(find, capture_output=True, text=True, check=True).stdout.split()
    if len(container) != 1:
        raise RuntimeError(f"{len(container)} databases of a reference are running")
    done = subprocess.run(["docker", "exec", "-i", container[0], "psql", "-U", "posthog", "-d", "posthog", "-qtA", "-v", "ON_ERROR_STOP=1"],
                          input=text, capture_output=True, text=True, encoding="utf-8")
    if done.returncode:
        raise RuntimeError(f"psql: {done.stderr[:500]}")
    return done.stdout.strip()


def behind():
    """What is written behind the events and needs other services than the questions."""
    return sql("SELECT (SELECT count(*) FROM posthog_propertydefinition), (SELECT count(*) FROM posthog_eventproperty),"
               " (SELECT count(*) FROM posthog_eventdefinition), (SELECT count(*) FROM posthog_persondistinctid),"
               " (SELECT count(*) || ' ' || coalesce(sum(version), 0) FROM posthog_person)")


def quoted(value):
    if isinstance(value, bool):
        return str(value).lower()
    if isinstance(value, dict):
        return f"$j${json.dumps(value)}$j$::jsonb"
    if isinstance(value, list):
        return "ARRAY[" + ",".join(f"$t${one}$t$" for one in value) + "]::text[]"
    return f"$t${value}$t$"


def experiment(team, flag, name, fields):
    needed = sql("SELECT column_name || '|' || data_type FROM information_schema.columns WHERE table_name = 'posthog_experiment'"
                 " AND is_nullable = 'NO' AND column_default IS NULL AND is_identity = 'NO'")
    row = {column: FILL.get(kind, "''") for column, kind in (line.split("|") for line in needed.splitlines())}
    row.update(team_id=str(int(team)), feature_flag_id=str(int(flag)), name=quoted(name), type="'product'", metrics="'[]'", metrics_secondary="'[]'",
               **{key: quoted(value) for key, value in fields.items()})
    return int(sql(f"INSERT INTO posthog_experiment ({', '.join(row)}) VALUES ({', '.join(row.values())}) RETURNING id"))
