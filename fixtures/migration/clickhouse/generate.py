"""Makes real.sql: the tables of a real PostHog that the migration knows by name.

    python generate.py <clickhouse-metadata.sql>

The input holds the metadata files of a PostHog that runs here for tests, each after a
line `-- metadata/<database>/<table>.sql`. Only definitions, no rows. Engines are plain,
since a test has no Keeper, and Distributed tables use the cluster that every server has.
"""

import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
CODE = HERE.parents[2] / "crates" / "migrate" / "src"
# Large, and nothing asks for them.
LEFT_OUT = re.compile(r"preaggregat|query_log|raw_sessions|marketing|web_")


def table(name, text):
    text = re.sub(r"^ATTACH TABLE _ UUID '[^']*'", f"CREATE TABLE `{name}`", text)
    text = re.sub(r"^    PROJECTION [^\n]*\n    \(\n(        [^\n]*\n)*    \),?\n", "", text, flags=re.M)
    text = re.sub(r"^    (INDEX|PROJECTION) .*\n", "", text, flags=re.M)
    text = re.sub(r",(\s*\n\))", r"\1", text)
    text = re.sub(r"Replicated(\w*MergeTree)\('[^']*', '[^']*'(?:, )?", r"\1(", text)
    text = re.sub(r"Distributed\('\w+', 'posthog'", "Distributed('default', currentDatabase()", text)
    text = re.sub(r"^TTL .*\n", "", text, flags=re.M)
    return re.sub(r"^SETTINGS .*\n?", "", text, flags=re.M).strip() + ";\n"


def main():
    words = set()
    for path in CODE.rglob("*.rs"):
        words.update(re.findall(r"\w+", path.read_text(encoding="utf-8")))
    source = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
    parts = re.split(r"^-- metadata/(\S+)\.sql\n", source, flags=re.M)[1:]
    tables, kept = {}, set()
    for name, text in zip(parts[::2], parts[1::2]):
        database, _, name = name.partition("/")
        engine = re.search(r"^ENGINE = \w*?(MergeTree|Distributed)\(?", text, re.M)
        if database != "posthog" or not text.startswith("ATTACH TABLE") or not engine or LEFT_OUT.search(name):
            continue
        # A table of another database would not be there.
        if "'system'" in text:
            continue
        behind = re.search(r"Distributed\('\w+', '\w+', '(\w+)'", text)
        tables[name] = (engine[1] == "Distributed", name, table(name, text))
        if name.removeprefix("sharded_") in words:
            kept |= {name, behind[1]} if behind else {name}
    # Those that others point to come first.
    tables = sorted(tables[name] for name in kept)
    head = "-- Made by generate.py from the tables of a real PostHog. Do not edit.\n\n"
    (HERE / "real.sql").write_text(head + "\n".join(text for *_, text in tables), encoding="utf-8", newline="\n")
    print(len(tables), "tables")


main()
