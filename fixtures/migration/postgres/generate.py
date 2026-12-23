"""Makes real.sql: the tables of a real PostHog that the migration knows by name.

    python generate.py <postgres-posthog.sql>

The input is `pg_dump --schema-only` of a PostHog that runs here for tests, without the
tables `ee_*`. Only columns and primary keys are kept: rows without a parent are one of
the cases to test.
"""

import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
CODE = HERE.parents[2] / "crates" / "migrate" / "src"


def main():
    words = set(re.findall(r"CREATE TABLE (\w+)", (HERE / "schema.sql").read_text(encoding="utf-8")))
    for path in CODE.rglob("*.rs"):
        words.update(re.findall(r"\w+", path.read_text(encoding="utf-8")))
    dump = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
    keys = dict(re.findall(r"^ALTER TABLE ONLY public\.(\w+)\n    ADD CONSTRAINT \S+ (PRIMARY KEY \([^)]*\));", dump, re.M))
    tables = {}
    for name, columns in re.findall(r"^CREATE TABLE public\.(\w+) \(\n(.*?)^\)[^;]*;", dump, re.M | re.S):
        if name not in words or name.startswith("ee_"):
            continue
        # Numbers come from the rows, and there are no sequences here.
        lines = [re.sub(r" DEFAULT nextval\([^)]*\)", "", line.strip().removesuffix(","))
                 for line in columns.splitlines() if not line.strip().startswith("CONSTRAINT")]
        if name in keys:
            lines.append(keys[name])
        tables[name] = f"CREATE TABLE {name} (\n  " + ",\n  ".join(lines) + "\n);\n"
    head = "-- Made by generate.py from the tables of a real PostHog. Do not edit.\n\n"
    (HERE / "real.sql").write_text(head + "\n".join(tables[name] for name in sorted(tables)), encoding="utf-8", newline="\n")
    print(len(tables), "tables")


main()
