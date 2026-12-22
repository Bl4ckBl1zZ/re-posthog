# 2. Versions and what `migrate check` must detect

## 2.1 There is no version to trust

Tagged releases ended at 1.43. `bin/deploy-hobby` says that PostHog does not create tagged releases any more, and hobby installs follow `latest` or a commit hash. A fork can add migrations of its own on top. So `check` decides by **capability**: does this table, column or key prefix exist? The migration names are only a hint for the report.

Read these:

| Source | Query | Tells |
| --- | --- | --- |
| `django_migrations` | `SELECT app, name, applied` | Compare with the known list: unknown names mean a fork or a newer version, missing names mean an older one |
| `infi_clickhouse_orm_migrations` in ClickHouse | `SELECT package_name, module_name` | Same for ClickHouse. There is one row per applied migration, and a `_distributed` twin |
| `_sqlx_migrations` (`version`, `success`) or, on hobby, the tracking table of `apply_persons_migrations.py` (`filename`) | in the persons database | State of the persons schema |
| `posthog_asyncmigration` | `name`, `status`, `progress` | Only on older installs. An unfinished one can leave a half-rewritten events table. **UNVERIFIED**: status 2 means completed (the model is gone at HEAD). Print every row and let the operator judge |
| `information_schema.columns` | all tables | The real shape |
| `system.tables`, `system.columns`, `system.parts` | the PostHog database | The real shape, engine, sort key, sizes |

Squash migrations (`0001_squash_2026_09_07_initial`, `0001_squash_2026_11_02_initial`) mean a new install has few `posthog` rows in `django_migrations`. A high number is therefore not proof of an old install, and a missing `0545` is not proof that insights were never converted.

Many models moved from the `posthog` app to product apps. Only Django's state changed: the table names stayed. Never look for a table under its app name.

## 2.2 Rules for unknown things

1. Unknown table: list it with row count and size. Not an error.
2. Unknown column on a table we copy: list it with its type, and the number of rows where it is not null and not the default. Warn if that is above 0.
3. Missing column that the map marks *needed*: use the documented older form if there is one, else stop.
4. Changed type: stop for keys, warn for others. Integer to bigint and varchar length changes are fine.
5. Unknown value in an enum-like column (access level, insight kind, `storage_version`): report it with a count. Never map it to a default in silence.

`postgres-columns.json` holds the map: table, column, type, nullable, and the migration that added or removed it.

## 2.3 Changes that matter

| Since (posthog migration) | Change | If it is missing |
| --- | --- | --- |
| 0081, 0084, 0180 | person `is_identified`, `uuid`, `version` | Too old: ask the user to upgrade the source first |
| 0179, 0183 | groups | No groups |
| 0227 | `posthog_dashboardtile` | Use `posthog_dashboarditem.dashboard_id`, `layouts`, `color` |
| 0247 | flag `ensure_experience_continuity` and hash key overrides | None |
| 0260 | personal API key `secure_value` | Plaintext `value` column: hash it while copying |
| 0298 | insight `query` | Only `filters`: convert |
| 0341, 0697 | recording `storage_version`, `full_recording_v2_path` | See [05](05-recordings.md) |
| 0372 | cohort `query` | None |
| 0390 | personal API key `scopes` | Full access: treat as `*` |
| 0396, 0505 | project, group type mapping per project | Project = team |
| 0409 | action `steps_json` | Read `posthog_actionstep` |
| 0432 | personless distinct ids | Every event has a person |
| 0534 | cookieless mode | None |
| 0545 | Data migration of insight `filters` to `query`. **At HEAD this is an empty step that only logs a warning**, so an install that crossed it late has insights with only `filters` | Convert them, see [06](06-query-and-filter-formats.md) |
| 0667 | flag `has_encrypted_payloads` | None |
| 0705 | team `parent_team_id` | No environments |
| 0726, 0990, 1394, 1441, 1466 | team secret tokens, project secret keys, copy from one to the other | Read what exists |
| 0808, 0926, 1045 | flag runtime, bucketing identifier, evaluation contexts | Defaults `all`, `distinct_id`, none |
| 0964 | passkeys | None |
| persons 20260727 | `is_deleted` on persons and distinct ids | Hard deletes only |

ClickHouse changes are in [03](03-clickhouse.md).

## 2.4 Practical source range

- **Supported: any install where `posthog_team`, `posthog_person.uuid`, `posthog_dashboardtile`, insight `query` (0298) and ClickHouse `events.person_id` with `person_properties` exist.** That is roughly the last 1.43 release and every rolling install after it. All needed columns are then present or have a simple older form.
- **1.39 to 1.42**: likely to work, but person data on events can be empty. Treat as best effort.
- **Before 1.39**: refuse. Volumes were anonymous, Postgres 12, async migrations may be unfinished, and PostHog's own upgrade path goes through 1.43. The report should tell the user to do that first.
- The upper end is HEAD and forks of it. What protects us there is the unknown-things rules above.

## 2.5 Checklist for `migrate check`

Reads only. Each line gives pass, warn or stop, with numbers.

1. Connect to main, persons, ClickHouse, object stores (each one, see 5.6) and state the server versions. Verify the role cannot write, or that the session is read-only (`readonly = 2` in ClickHouse).
2. Schema differences by the rules in 2.2.
3. Which event table takes writes: `events` or `events_json`, newest `inserted_at` in each.
4. Rows per team and month in events, persons, recordings. Free disk at the target.
5. Secrets: decrypt one value of each encrypted column with the given keys. Count values that fail. Compare the stored formats of passwords and API keys with the known list.
6. Recordings: count sessions per storage format and store. Fetch and decode a few blocks from each month, in each store.
7. Insights by node kind, and those with only `filters`. Flags by operator and property type. Cohorts by condition type.
8. Access rules that the target cannot express.
9. Open deletes by type, also in ClickHouse `adhoc_events_deletion` (1.9), unfinished lifecycle operations (1.1), pending scheduled changes (1.6).
10. Data in products we do not support yet ([08](08-other-products.md)), with rows, bytes and the last date written. **Stop cutover while error tracking, logs, traces or AI are in use and the target does not have them.**
11. Two identical events, or persons, under one uuid (3.4).
12. Environment of the `capture` container: `ENABLE_HISTORICAL_REROUTING` (default false) and `HISTORICAL_REROUTING_THRESHOLD_DAYS` (default 1), `rust/capture/src/config.rs`. With the first one on, an event whose `timestamp` is older than the threshold goes to the historical topic. Mirrored events that waited that long then lose their order against newer ones, and are lost if nothing reads that topic. Warn, and show which consumer reads it.
13. Active custom transformations. They can rename an event, change its distinct id or remove our marker (7.4).
14. `anonymize_ips` per team, which must be equal on both sides (7.2).

## 2.6 Load on the source

For a source with about 26 GB in ClickHouse and 3.5 GB in Postgres on a machine that also runs production:

- ClickHouse: one query at a time, `max_threads = 2`, `max_memory_usage` 2 GB, `priority = 10`, `max_execution_time` 120, one team and one day per query. At 10 to 20 MB/s compressed, 26 GB takes under an hour, so a slow, steady copy costs nothing.
- Never use `FINAL` over a whole table, and never `ORDER BY` a column that is not a prefix of the sort key.
- Object storage: 8 to 16 parallel `GET`s with ranges. About 40 GB over two stores, one to two hours at 10 MB/s.
- Pause when the source is busy: watch `system.merges`, `system.asynchronous_metrics` (load) and Kafka consumer lag, and back off when ingestion falls behind.
- The host can be arm64. Ship the CLI for `linux/arm64` too. Nothing in the data formats depends on the CPU: ClickHouse native and Snappy blocks are little endian on both.
