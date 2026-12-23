# 3. ClickHouse: events, persons, groups, cohorts

The database is `CLICKHOUSE_DATABASE`: `posthog` in the hobby and base compose files, `default` in the code default (`posthog/settings/data_stores.py`). Logs can sit in another database (`CLICKHOUSE_LOGS_DATABASE`). Hobby is one shard, one replica, with ZooKeeper.

## 3.1 Tables

| Table | Engine | Sort key | Use |
| --- | --- | --- | --- |
| `sharded_events` | ReplicatedReplacingMergeTree(`_timestamp`) | (team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid)), partition toYYYYMM(timestamp) | **Copy from this** |
| `events` | Distributed over it | | Same rows. Fine to read on one shard. Very old single-node installs have `events` as the real table |
| `sharded_events_json`, `events_json` | Replacing | different, ends in timestamp, uuid | Never copy. See 3.3 |
| `events_recent`, `*_recent` | 9 day TTL | | Ignore |
| `ai_events`, `sharded_ai_events` | | (team_id, trace_id, timestamp, uuid) | Holds the large AI properties that were cut out of `events`. See [08](08-other-products.md) |
| `person` | Replacing(`version`) | (team_id, id) | Compare only |
| `person_distinct_id2` | Replacing(`version`) | (team_id, distinct_id) | Compare only |
| `person_distinct_id_overrides` | Replacing(`version`) | (team_id, distinct_id) | Needed, see 3.5 |
| `person_overrides` | | | Older form of the same idea (0038) |
| `person_distinct_id` | Collapsing(`_sign`) | | Legacy, before `person_distinct_id2` |
| `groups` | Replacing(`_timestamp`) | (team_id, group_type_index, group_key) | Compare only, Postgres is the source |
| `cohortpeople` | Collapsing(`sign`) | (team_id, cohort_id, person_id, version) | Compare only |
| `person_static_cohort` | Replacing(`_timestamp`) | (team_id, cohort_id, person_id, id) | **Copy**, with Postgres (1.5) |
| `sharded_session_replay_events` | AggregatingMergeTree | (toDate(min_first_timestamp), team_id, session_id) | Recording index, [05](05-recordings.md) |
| `log_entries` | Replacing | (team_id, log_source, log_source_id, instance_id, timestamp) | Console logs of recordings where `log_source = 'session_replay'` |
| `sharded_heatmaps` | MergeTree | | Clicks and scroll depth. Not in `events`, so lost unless copied or reported |
| `sharded_sessions`, `raw_sessions*`, `property_values`, `*_preaggregated`, `cohort` helper tables, `app_metrics*`, `ingestion_warnings` | | | Derived. Skip |

`check` must read the engine and sort key from `system.tables` (`engine_full`, `sorting_key`, `partition_key`), because all of these changed over time.

## 3.2 Columns of `events` to copy

| Column | Type | Since | Note |
| --- | --- | --- | --- |
| `uuid` | UUID | start | |
| `event` | String | start | |
| `properties` | String (raw JSON) | start | Exactly what ingestion wrote. `$set`, `$set_once`, `$group_0`..., `$ip`, `$session_id`, `$window_id` are in here |
| `timestamp` | DateTime64(6, 'UTC') | start | Already corrected for clock skew. Do not correct again |
| `team_id` | Int64 | start | |
| `distinct_id` | String | start | |
| `elements_chain` | String | start | See 3.6 |
| `created_at` | DateTime64(6, 'UTC') | start | Ingestion time |
| `person_id`, `person_created_at`, `person_properties` | UUID, DateTime64(3), String | async migration, on 1.41+ | Person as it was at ingestion. The zero uuid or `''` means not filled: look the person up by distinct id |
| `group0_properties` ... `group4_properties`, `group0_created_at` ... | String, DateTime64(3) | same | Groups as they were at ingestion |
| `person_mode` | Enum8 full=0, propertyless=1, force_upgrade=2 | CH 0057, 0060 | Without it treat rows as full |
| `historical_migration` | Bool | CH 0186 | Optional |
| `_timestamp` | DateTime | start | Version for deduplication |
| `inserted_at` | Nullable(DateTime64(6)) | CH 0047, 0082 | Null on older rows. Watermark for late events |
| `is_deleted` | UInt8 | CH 0078 | Not in every version. Filter on 0 if it exists |

Always name the columns. `SELECT *` gives different sets on different installs and leaves materialised columns out or in depending on how they were made.

**Materialised columns are copies of JSON properties. Do not copy them.** Names look like `mat_<property>` (with `$` and odd characters replaced), `mat_pp_<property>` and `pmat_...` for person properties, `$session_id`, `$window_id`, `$group_0`..., `dmat_string_0`...`9` (a slot table, `posthog_materializedcolumnslot`, says which property each slot holds). To list them: `system.columns` with `default_kind` in `MATERIALIZED`, `DEFAULT` or `ALIAS`, or a `comment` that starts with `column_materializer::`. The comment is `column_materializer::<property>` or `column_materializer::<table_column>::<property>`. The code that creates them is in `ee/`; the comments are read by `posthog/clickhouse/materialized_columns.py`.

One check is worth doing: an empty property and a missing one look the same (`''`) in a materialised column, but not in JSON. So use JSON only.

**Property encoding.** `properties` is JSON text with types kept: numbers, booleans, null, nested values. Not guaranteed to be free of duplicate keys, `\u0000`, lone surrogates (`\ud83d` alone) or numbers beyond 2^53. PostHog compares properties as strings after it trims quotes, so `1` and `"1"` match in many filters. Keep the bytes and parse late. A row whose JSON does not parse must be stored raw and counted, never dropped.

## 3.3 Do not read `events_json`

HEAD also writes every event to `events_json`, with native JSON columns (CH 0289). It has no history from before that migration, and it loses information: nulls are dropped, arrays and objects become strings, `$set`, `$set_once`, `$unset`, `$group_set` move to a column with a 60 day TTL, `$feature/...` moves to a map. `posthog/clickhouse/events_json.py`.

`check` compares the newest `inserted_at` of both. If only `events_json` is still written, stop: history and new events are then in two tables, and the lossy one is the only source for the new part. Mirroring from the edge (section [07](07-mirror-and-cutover.md)) avoids that.

## 3.4 Streaming events

Read by team and by day, in sort key order. That is a prefix of the primary key, so each query touches only its own granules and needs no sort of the whole table.

```sql
SELECT uuid, event, properties, timestamp, distinct_id, elements_chain, created_at,
       person_id, person_created_at, person_properties, person_mode, _timestamp, inserted_at,
       cityHash64(distinct_id) AS h1, cityHash64(uuid) AS h2
FROM sharded_events
WHERE team_id = {team:Int64}
  AND toDate(timestamp) = {day:Date}
  AND event >= {event:String} AND (event > {event:String} OR cityHash64(distinct_id) >= {h1:UInt64})
  AND (event, cityHash64(distinct_id), cityHash64(uuid)) > ({event:String}, {h1:UInt64}, {h2:UInt64})
ORDER BY team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid)
LIMIT 20000
SETTINGS optimize_read_in_order = 1, max_threads = 2
```

- `ORDER BY` must repeat the sorting key exactly as `system.tables.sorting_key` prints it, or read-in-order does not apply. Build the query from that string.
- **Keep the line with `event >=`.** ClickHouse does not use the tuple comparison for its index. Measured on 26.3 with 3 million rows and a page of 20,000: with the tuple alone it read 868,352 rows (all the rest of the day, again for each page), with the extra line 90,112.
- The cursor is `(team, day, event, h1, h2)`. Save it after the target has committed the page.
- **Duplicates.** Rows with the same sort key are versions of one event. They are next to each other in this order, so keep the one with the highest `_timestamp` while streaming. No `FINAL` is needed. A page can end inside a group of equal keys: when the page is full, drop the rows of its last key and set the cursor before that key. **If the full page holds one key only, that would never advance**: ask for that key alone with `ORDER BY _timestamp DESC LIMIT 1` and set the cursor behind it. `fixtures/migration/verify_db.py` has a tested version (`stream`).
- **The same uuid with another day, event name or distinct id is not a duplicate to PostHog**: it counts both. Copy both. If the target makes uuid unique, the second one is lost, so the target key must have the same parts: (team, day, event, distinct_id, uuid). `check` counts such cases: `SELECT count() - uniqExact(uuid)` against the key count.
- **Two different uuids with the same content** are two events. Clients that do not send a uuid and retry make them. Copy both.
- Page size: 20,000 rows or 32 MB, whichever comes first. Events can be up to about 1 MB each, so limit by bytes. Set `max_block_size = 2000` and stream.
- For very large days split by `event`, never by `timestamp` hours, which are not in the key.
- **Bad dates.** `timestamp` can be 1970 or years ahead, from broken clocks. ClickHouse limits it to 1900 to 2299, and `toDate()` covers only 1970 to 2149 and **wraps** outside: 1950-06-01 gives 2129-11-05, and 2200-01-01 gives 2020-07-27 (measured on 26.3). So take the days from `SELECT DISTINCT toDate(timestamp)` and compare with the same expression. Never build them from the partitions, a calendar, `toDate32` or the text of the timestamp: those rows would be missed without an error. The target key uses the same expression, so the rows fit there. Every query that maps rows to days, on either side, must use it too.

**Late events.** A day can grow after it was copied, and a row can land behind the cursor while we read. After each pass, look for days with new rows:

```sql
SELECT team_id, toDate(timestamp) AS day, count()
FROM sharded_events
WHERE coalesce(inserted_at, _timestamp) >= {watermark:DateTime64(6, 'UTC')}
GROUP BY team_id, day
```

- **The watermark is the clock of the source, `SELECT now64(6, 'UTC')`, read before the first page of the previous pass, minus an overlap of 10 minutes.** Not the end of that pass, not the highest `inserted_at` seen, not our own clock. Save it before the first page is read. Each pass reads its own for the next one.
- Keep `coalesce`: `inserted_at` can be null. The source has an index on exactly this expression (`minmax_inserted_at`, `posthog/models/event/sql.py`). Without the column use `_timestamp`.
- No upper limit, also in the last pass: see 7.4.
- Copy those days again in full, as inserts with the same key into the target.

**How this fits the target** (`ReplacingMergeTree(version)`, live rows with the ingestion time in microseconds, copied rows with 0):

- A live row always wins over a copied one, in any order of arrival.
- Between two copied rows of one key the versions are equal, and ClickHouse keeps the one inserted last. So the stream must reduce duplicates by `_timestamp` **before** the insert, one key must not be copied by two workers at once, and a later pass wins over an earlier one, which is what we want.
- **The insert token must contain the number of the pass.** The target table has `non_replicated_deduplication_window = 1000`: a batch with a token that was used before is dropped without an error. If the token were only (team, day, range), the second copy of a day would vanish. A retry within one pass keeps its token.
- An event that the source deleted between two passes stays at the target. Deletes are repeated from the list (1.9).

**Deleted people and events.** Do not copy events that match an open delete. The exact rules, with their limits in time, are in 1.9. On a self-hosted source there are likely old open rows: see 3.7.

## 3.5 Which person does an event belong to?

This is the part most likely to be wrong in a naive copy.

`events.person_id` is the person at the time of ingestion. When two persons merge later, old events are not rewritten at once. PostHog writes the new mapping to `person_distinct_id_overrides` and joins it at query time. A Dagster job (`posthog/dags/person_overrides.py`) then rewrites events in the background and deletes the overrides. **The hobby compose file has no Dagster service, so on self-hosted installs that job probably never ran and every override since the table was made is still pending.** Copying events with `person_id` as it stands then splits merged users into several.

Correct rule for each event: `person = overrides[distinct_id] if present, else events.person_id`. In detail:

1. Load `person_distinct_id_overrides` **before the first page**: `argMax(person_id, version)`, `max(version)`, `argMax(is_deleted, version)` by (team_id, distinct_id).
2. Load it **again after the last page of the last pass**, when the queues are empty. Both loads are needed. Persons merge while we copy, which only the second load shows. And where the squash job does run, it deletes overrides, while an event that was in the queue can still arrive with the old person: only the first load has that one.
3. Combine both by the highest `version`, with `is_deleted` of that version, and apply the result to **every copied event**, not only to those of the last pass.

   The simple way: keep the stored `person_id` in the copied row and write both loads to the target table `person_overrides`. It is a `ReplacingMergeTree(version)` and combines them by itself. Rewriting `person_id` during the copy is worse: an override that is changed or taken back later cannot be applied, because the stored id is gone.

   That table also applies to live rows and to merges at our side. So our `person_distinct_ids.version` must go on from the copied version, or our later merges lose against older ones from the source. If our side has merged the same distinct id since, our mapping wins. Do not load source overrides that come from events we forwarded over newer ones of our own.
4. For rows without `person_id` use `posthog_persondistinctid`.
5. Compare: count distinct persons per team and month at the source with the override join, and at the target.

Modes at the source (`PersonsOnEventsMode`, `posthog/schema_enums.py`; default chosen in `posthog/models/team/team.py`):

| Mode | Person id | Person properties |
| --- | --- | --- |
| `person_id_override_properties_joined` | with overrides | **current** ones, from the person table |
| `person_id_override_properties_on_events` | with overrides | at ingestion |
| `person_id_no_override_properties_on_events` | as ingested | at ingestion |
| `disabled` | through `person_distinct_id2` | current |

On self-hosted installs the default is **joined**, meaning filters and breakdowns by person property use today's value. It changes only by `posthog_team.modifiers.personsOnEventsMode`, the env settings `PERSON_ON_EVENTS_OVERRIDE` and `PERSON_ON_EVENTS_V2_OVERRIDE`, or the instance settings `PERSON_ON_EVENTS_ENABLED` and `PERSON_ON_EVENTS_V2_ENABLED` (defaults false outside development). `check` must print the mode per team. If the target only supports properties at event time, the same insight gives other numbers, and `verify` must know that and not call it data loss.

`person_mode = 'propertyless'` rows (personless events) have a person_id derived from the distinct id with no person row, and empty properties. `force_upgrade` means that a person existed although the event asked for none.

## 3.6 `elements_chain`

Autocapture elements as one string, innermost element first, joined by `;`:

```
a.btn.btn-primary:attr_id="signup"href="/signup"nth-child="1"nth-of-type="1"text="Sign up";div:nth-child="2"nth-of-type="2"
```

`tag`, then `.class` (sorted), then `:`, then `key="value"` pairs with no separator, sorted by key. `"` in a value is escaped as `\"`; **a backslash is not escaped**, so a value that ends in a backslash is ambiguous. Class names can contain `:`. Other attributes are kept with the prefix `attr__`. Parser and writer: `posthog/models/element/element.py`. Copy the string unchanged and never rebuild it.

## 3.7 Deletes

- Persons: Postgres is the source, so a delete there means that the person is gone. ClickHouse may still have it.
- Events: removed by mutations (`ALTER ... DELETE`, or lightweight deletes with the hidden `_row_exists` column, which normal reads already respect). Wait for `system.mutations.is_done = 0` rows on the event table before the copy.
- **Events of deleted people and teams are probably still there on a self-hosted source.** The job that works off `posthog_asyncdeletion` for events runs in Dagster (`posthog/dags/deletes.py`), and hobby has no Dagster. The Celery fallback (`posthog/models/async_deletion/celery_fallback.py`, `clickhouse_clear_removed_data` and `clear_clickhouse_deleted_person` in `posthog/tasks/tasks.py`) cleans only cohort and person rows. `check` reports the number and age of open rows and the events they match. `copy` must skip those events, but only up to the time of the request (1.9).
- `posthog_team.event_retention_months` (default 84) and `drop_events_older_than`: the second is applied at ingestion by the source, so it also drops mirrored old events (`nodejs/src/ingestion/common/steps/event-processing/drop-old-events-step.ts`).

## 3.8 Counting so that both sides agree

Count distinct sort keys, per team, UTC day and event. A plain `count()` depends on which parts were merged and changes from hour to hour.

```sql
SELECT day, event, count() AS n, sum(cityHash64(uuid)) AS checksum
FROM (SELECT toDate(timestamp) AS day, event, distinct_id, uuid FROM sharded_events
      WHERE team_id = {team:Int64} AND toYYYYMM(timestamp) = {month:UInt32}
      GROUP BY day, event, distinct_id, uuid)
GROUP BY day, event
```

- Both sides must use the UTC day `toDate(timestamp)` of the sort key, whatever the team time zone is. The column is in UTC. It wraps outside 1970 to 2149, equally on both sides (3.4).
- Subtract rows that we skip on purpose and list them, so that the sum fits: `source = target + skipped`. Skipped are open deletes, and events that we forwarded ourselves (7.4), which are compared by uuid and not by key.
- **Compare times at millisecond precision**: `toUnixTimestamp64Milli(timestamp)`. The old instance reads the time with JavaScript's `Date` (`nodejs/src/ingestion/common/timestamps.ts`), so a mirrored event has `.123` where ours has `.123456`. The UTC day does not change by this.
- Compare the checksum as well: `sum` of `cityHash64(uuid)` modulo 2^64 over distinct keys. Same count with another checksum means other events. The target can use any hash, as long as the CLI computes both. If the target is ClickHouse too, use the same expression.
- Only compare days that are closed: older than the cut-off, with no new `inserted_at` since the copy.
- 26 GB is small: the whole check takes minutes at one month per query.

### What `migrate verify --events` compares

Per environment, UTC day and event name, both servers compute the number of events, a checksum of their keys, one of time, properties and elements, and one of the person and its properties. Only names whose sums differ are read event by event, so that each difference gets a reason. All of these stop `cutover`:

| Difference | What brings it in order |
| --- | --- |
| Missing here, a day without events included | `copy --events` |
| Arrived at the source after the copy | `copy --events` |
| Another time, also within the same day | `copy --events` copies the day again |
| Other properties or elements | `copy --events` copies the day again |
| Another person, or other properties of the person | `copy --events` copies the day again |
| A distinct id that was merged into another person | `copy --events` brings the merges |
| Copied, but not at the source, also on days or under names that only exist here | `copy --events` if the source lists the delete. Else an operator decides |

An event that also came here directly counts more than its copy, so its content is not compared. Events of an old version without a person got one here, so theirs is not compared either. The texts of AI events are compared apart ([8.1](08-other-products.md)).
