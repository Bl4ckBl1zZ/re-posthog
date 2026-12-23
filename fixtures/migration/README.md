# Migration fixtures

Synthetic samples of what a self-hosted PostHog stores. No name, key, hash or event here comes from a real installation. Explanations are in [docs/compat/migration](../../docs/compat/migration/README.md).

| Path | Content |
| --- | --- |
| `postgres/schema.sql`, `postgres/data.sql` | A small source database with awkward rows: tombstones, merged ids, a distinct id without person, a uuid used twice, e-mails that differ by case, old filter formats, a deleted flag whose key is used again, columns and tables of a fork |
| `clickhouse/schema.sql`, `clickhouse/data.sql` | Events and person tables for the same teams: duplicates, one uuid under several keys, late rows, broken JSON, wrong clocks, pending person overrides, open deletes of each kind with events before and after them, a recording whose delete is on another day, events forwarded by our mirror, a static cohort that is only half in Postgres |
| `postgres/real.sql`, `postgres/fill.sql` | The same for Postgres, made by `postgres/generate.py`, and what moves the rows there. The tables `ee_*` stay as in `schema.sql` |
| `clickhouse/real.sql` | The tables that a real PostHog has, with all columns, made by `clickhouse/generate.py` from its metadata. The tests put the rows of `data.sql` into them |
| `clickhouse/target.sql` | Our side: key, engine and deduplication window of the target table, with live events that the source has too |
| `mirror/forward.json` | Events as we store them, as we must forward them, and as the old instance keeps them: `$ip`, marker, long names, time |
| `secrets/vectors.json` | Encrypted fields (both key schemes, rotated, nested, lost key), flag payloads, passwords, API keys, flag hashes, person uuids, TOTP codes, with all keys and plaintexts |
| `recordings/stores/<store>/<bucket>/...` | Object storage of an install that changed from MinIO to SeaweedFS in the middle of a session: v2 blocks and v1 files |
| `recordings/legacy/` | An LTS file and rows of `session_recording_events` |
| `recordings/expected.json` | The index rows, and the events that each session must decode to. `null` means that the block is missing and must be reported |

`clickhouse/schema.sql` uses plain engines in place of `Replicated...` and has no Distributed tables, `real.sql` has those. Logs and traces have no fixtures yet. v1, LTS and `session_recording_events` are built from knowledge of older releases and not from the reference code: see page 05.

## Check without a database (about 5 seconds)

Any Python from 3.12, on Windows or Linux:

```sh
python -m venv .venv
.venv/Scripts/python -m pip install -r requirements.txt   # Linux: .venv/bin/python
.venv/Scripts/python verify.py
```

It reads each value with its own code (hashlib, a small Snappy decoder), asks Django about the passwords as a second opinion, runs both generators again and compares what the files hold, and applies the forwarding rules. It compares content and not compressed bytes, so it gives the same result with zlib 1.3 (Python 3.12 of Ubuntu 24.04) and 1.4.

## Check with real databases (about 10 seconds)

In the `rewrite` WSL distro as user `dev`. Needs only Python and Docker:

```sh
python3 -B verify_db.py
```

It starts `postgres:15.12` and `clickhouse/clickhouse-server:26.3` as `migration-fixtures-pg` and `migration-fixtures-ch` on ports 21050 and 21051 (label `job=rewrite`, memory limits, no volumes), loads the SQL, checks what a migration must read, and removes them. Other versions: `PG_IMAGE=... CH_IMAGE=...`. `--keep` leaves them running. It also plays a source that goes on while we read: rows that land behind the cursor, persons that merge, an override that is squashed.

Both scripts take `--old-rules`: they then read and forward by rules that lost, doubled or restored data, and must fail. Use it to see what a check is for.

## Change something

Edit `secrets/generate.py` or `recordings/generate.py` and run it. Both give the same output each time. The SQL files are written by hand, but hold hashes, tokens and uuids from `vectors.json` and block urls from `expected.json`: `verify_db.py` fails if they do not match.
