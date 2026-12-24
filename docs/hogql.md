# HogQL

HogQL is the SQL of the query editor and of the API. It looks like PostHog's, and
runs on ClickHouse. The code is in `crates/query/src/hogql`.

A query sees only the data of its own environment. That cannot be changed from
inside the query. `team_id` can be written, and is always the id of the own one.

## Example

```sql
WITH buyers AS (SELECT person_id FROM events WHERE event = 'purchase')
SELECT
    toStartOfWeek(timestamp) AS week,
    properties.$browser AS browser,
    uniq(person_id) AS users
FROM events
WHERE timestamp > now() - INTERVAL 30 DAY AND person_id IN buyers
GROUP BY week, browser
ORDER BY week
```

## Tables

| Table | One row is | Notes |
|---|---|---|
| `events` | an event | The same event stored twice counts once |
| `persons` | a person that is not deleted | Current properties |
| `groups` | a group | `index` is the number of its type |
| `sessions` | a session | Made from the events when the query runs |
| `cohort_people` | a member of a cohort | From the last calculation |
| `session_replay_events` | a recording | Not the expired and deleted ones |

From `events` you also reach:

- `person_id`, `person.id`, `person.properties.email`, `person.created_at`. The id
  is the one after merges. Properties are the current ones, or those at the time of
  the event, by the setting of the environment.
- `group_0.properties.name` to `group_4`, or by the name of the type:
  `company.properties.name`. `$group_0` is the key.
- `session.$session_duration` and all other columns of `sessions`.

Always filter `sessions`, `session` and `session_replay_events` by time.
Sessions are found up to 3 days before and after the range of the query, so
a session that lasts longer is cut off.

The columns are in `schema.rs`, and the editor suggests them.

## Properties

`properties.plan`, `properties['with space']`, ``properties.`with space` `` and
`properties.items[1].name` all work. Lists count from 1.

A property is text, unless its definition says that it is a number, true or false,
or a time. Then it has that type, and a value that does not fit is NULL. Objects and
lists are JSON text. A missing property and JSON `null` are both NULL.

### Comparing

| Comparison | Rule |
|---|---|
| Text and number, `=` `!=` `IN` | As text: `properties.n = 7` finds `"7"` and `7` |
| Text and number, `<` `>` `<=` `>=` | As numbers. Text that is no number never matches |
| Number and `'7'` | As numbers |
| Time and `'2024-01-31'` | Text is a time in the time zone of the environment |
| `x = NULL`, `x != NULL` | Same as `x IS NULL`, `x IS NOT NULL` |
| `!=`, `NOT IN`, `NOT LIKE` | Also true if the value is missing |
| `a = b`, both missing | True |

A comparison is never NULL, except in the `ON` of a join, where NULL matches nothing.

## Times

All times are in the time zone of the environment, in results, in functions such as
`toStartOfDay`, and in texts without an offset. Results are ISO 8601 with the offset.
`toStartOfWeek` begins on the day that the environment has set.

## Supported syntax

- `SELECT`, `DISTINCT`, aliases, `*`, `t.*`
- `FROM` a table, a subquery or a name from `WITH`
- `INNER`, `LEFT`, `RIGHT`, `FULL`, `CROSS`, `ANY`, `SEMI`, `ANTI` and `ASOF` joins with
  `ON` or `USING`
- `ARRAY JOIN`, `LEFT ARRAY JOIN`
- `WHERE`, `PREWHERE` (the same), `GROUP BY`, `HAVING`, `QUALIFY`, `ORDER BY` with
  `NULLS FIRST` and `LAST`, `LIMIT`, `OFFSET`, `LIMIT n BY`. Columns can be named by
  their number.
- `WITH name AS (SELECT ...)` and `WITH 1 + 1 AS name`
- `UNION ALL`, `UNION DISTINCT`, `INTERSECT`, `EXCEPT`
- Window functions with `PARTITION BY`, `ORDER BY`, `ROWS`, `RANGE`, and `WINDOW`
- Lists `[1, 2]`, tuples `(1, 'a')`, `x[1]`, `t.1`, lambdas `x -> x + 1`
- `CASE`, `a ? b : c`, `a ?? b`, `a || b`, `BETWEEN`, `IN`, `LIKE`, `ILIKE`, `=~`, `!~`,
  `=~*`, `CAST(x AS Int)`, `x::Int`, `INTERVAL 7 DAY`
- `person_id IN COHORT 5`, `person_id NOT IN COHORT 'name'`
- `quantile(0.9)(x)`, `count(DISTINCT x)`, `sum(x) FILTER (WHERE ...)`
- `-- comment`, `/* comment */`

Limits: 200,000 bytes of text, and 100 levels of nesting.

### Placeholders

| Placeholder | Stands for |
|---|---|
| `{filters}` | Date range, property filters and test accounts, for the table of that `SELECT` |
| `{filters(joined AS timestamp, plan AS 'plan')}` | The same for columns or expressions that you name, [see below](#filters-on-your-own-columns) |
| `{filters.dateRange.from}`, `{filters.dateRange.to}` | The limits. Without one, a comparison with it is true |
| `{filters.previous}`, `{filters.previous(joined AS timestamp)}`, `{filters.previous.dateRange.from}` and `.to` | The same for the period before, or for the one that `compareFilter.compare_to` names, such as `-1y` |
| `{filters.interval}`, `{filters.interval('week')}` | The interval; `day`, or the given one, if none is set |
| `{filters.breakdown(properties.plan AS 'plan')}` | The column for the chosen breakdown, `NULL` if there is none |
| `{variables.name}` | A variable of the insight or dashboard. A list works with `IN`, a variable with several values is always a list, `-7d` in a date is the moment 7 days ago, and one without a value has its default |
| `{name}` | An entry of `values` in the query node |

They are put into the syntax tree and not the text, so a value is always a value.

#### Filters on your own columns

`{filters}` needs a table such as `events`, and takes its time. With `{filters(... AS key)}` the query says what the filters are about.
It works everywhere, also in `HAVING` on the name of an aggregate, on a name from `WITH`, and on a subquery:

    WITH signups AS (
      SELECT distinct_id AS account, min(timestamp) AS joined
      FROM events WHERE event = 'signed up'
      GROUP BY distinct_id
      HAVING {filters(joined AS timestamp)}
    ) SELECT count() FROM signups

All as in PostHog:
- `timestamp` is the key for the date range. Every other key is that of a property filter: `properties.plan AS 'plan'`. Its operator and
  value are used on your expression, whether the filter is about an event, a person or a group. Test accounts are filters too.
- `null AS key` leaves out the date range, or the filters on that key.
- Without filters it is `true`.
- A date range or filter without its key is an error, since the result would look filtered and would not be.
- Filters by cohort, SQL, element or recording are an error: they are not about one value.
- A key can be there once.

### Functions

Almost 600 functions, and the endings `If`, `Array`, `ForEach`, `OrNull`, `OrDefault`,
`Distinct`, `State`, `Merge` and `Map` for aggregates. Their list is in
`functions.rs`. Names have ClickHouse's meaning, with these exceptions:

- `toInt`, `toFloat`, `toBool`, `toDate`, `toDateTime` and `toUUID` give NULL for text
  that does not fit.
- `sum`, `avg`, `round` and similar functions read text as numbers.
- `concat` and `||` leave out what is NULL.
- `now()` has microseconds.
- `sortableSemver('1.10.0')` makes versions that sort correctly.

Common groups: text (`lower`, `replaceRegexpAll`, `splitByChar`, `extract`), URLs
(`domain`, `path`, `extractURLParameter`), dates (`toStartOfInterval`, `dateDiff`,
`dateTrunc`, `formatDateTime`), JSON (`JSONExtractString`, `JSONExtract`), lists
(`arrayMap`, `arrayFilter`, `arrayJoin`, `has`), aggregates (`uniq`, `uniqExact`,
`quantile`, `argMax`, `groupArray`, `topK`, `windowFunnel`, `retention`), windows
(`row_number`, `lagInFrame`, `first_value`).

## Not supported

All of these give an error that says so, with its position:

- Anything except `SELECT`, and `SETTINGS`, `FORMAT`, `SAMPLE`
- System tables, table functions, dictionaries, and functions about the server
- Subqueries that use columns of the query around them. Use a join.
- `WITH RECURSIVE`, `GROUPING SETS`, `ROLLUP`, `CUBE`, `PIVOT`
- `LIMIT` with something that is not a number

## Differences from PostHog

- Text from JSON has its escapes resolved: a quote is `"` and not `\"`.
- `raw_events`, `raw_persons`, `raw_groups`, `raw_sessions` and `raw_session_replay_events` are the
  same as without `raw_`: duplicates are left out, and a recording is one row. `argMinMerge` of
  `first_url` and `snapshot_source` works, other `Merge` functions do not. `FINAL` is allowed and does nothing.
- `person_distinct_ids` is made from the events: ids that never had one are missing. It reads all events,
  so a query on `events` is faster if a time is enough.
- `person` and `person_id` of a recording are whose distinct id it has, found in the events from 3 days before to
  3 days after the range. Filter by time.
- These tables do not exist: `log_entries`, `heatmaps`, `query_log`, and those of the data warehouse.
- `system.insights`, `system.feature_flags` and 23 more (`crates/query/src/system.rs`) have what people made in the
  project, and `system.information_schema.tables` and `.columns` all names. They are in Postgres: their rows are read
  first and sent along. So they work only at `/query/`, not in saved insights or in the check of the editor, need the
  scope of the thing itself, leave out what is deleted, and fail if the named columns are more than about 40 kB.
- The revenue columns of sessions do not exist.
- The property filter `element` has `text`, `href`, `tag_name` and `selector`. Selectors can have tags,
  classes, ids, attributes, `:nth-child(2)`, `:nth-of-type(2)`, `>`, spaces and commas.
- `actionId`, `actionSteps` and `source` do not work in an `EventsQuery`.
- A wrong date in a filter is an error. PostHog takes the current time.
- Tags such as `<a href={properties.$current_url}>Open</a>` give a list, `["__hx_tag", "a", "href", ...]`.
  The web app draws `a`, `b`, `strong`, `em`, `i`, `Sparkline` and `RecordingButton`, and shows the content
  of the others. Links open only if they are `https`, `http` or `mailto`.
- `numbers(n)` and `numbers(first, n)` are the only table functions.
- `{% %}` templates do not exist.
- `modifiers` are ignored.
- `NULL LIKE NULL` is false when neither side is a constant.
- A filter on `distinct_id` of persons does not find persons without events.
- `{filters.native(...)}` and `{filters.compareDate(...)}` do not exist.
- `{filters(column AS key)}` also takes groups of filters with `OR`, which PostHog's SQL never gets. A filter with `null AS key` in such
  a group makes the whole group true. A filter on what people did is an error that says so; in PostHog it asks for a column.
- `matchesInsight` gives an error.
- `getSurveyResponse` and `uniqueSurveySubmissionsFilter` work as in PostHog. `explainCSPReport`,
  `embedText`, `languageCodeToName`, `lookupDomainType` and its relatives, `tumble`, `hop` and `percentile_cont` do not exist.
- Persons have `$virt_initial_channel_type` and `$virt_initial_referring_domain_type`, also written
  `person.properties.$virt_...`, by PostHog's rules and those of the project. `$virt_revenue` and `$virt_mrr`
  do not exist.
- `logs` and `trace_spans` have the lines and spans that are still kept. A name can start with `posthog.`,
  as in `posthog.trace_spans`. `pattern` of logs and the numbers of dropped events and links do not exist.
  Ids of traces and spans are upper-case hex, and not Base64. Always filter by `timestamp`: that is how they are sorted.
- `convertCurrency` has other rates than PostHog from 2025 on: see `docs/insights.md`.
- `behavioral` filters find people who did an event or action, once or so many times,
  in a time. Other behaviour needs a cohort.
- Functions that ignore the time limit do not exist: edit distances, `h3*`, `geo*`,
  `bitmap*`, `groupArrayIntersect`, `rankCorr`, `neighbor`, `runningDifference`.

### How much of PostHog's SQL runs

There are 367 queries on events, persons, groups, sessions and recordings in PostHog's source: in its
documentation, templates, examples and tests, without `ee/`. On 2026-12-23 the real PostHog and we were asked them on
the same 10,000 events, adapted to these events (`tests/differential/sql_questions.json`). All 324 that both
answer have the same rows, except for one cause in [differences.md](differences.md): `person.id` of people without
a profile. Two more list the same with other parts of a second or another order of JSON keys. Recordings, bots and
AI events were hardly tested by this: the events have none.

295 of the 367 run as they were written. Of the other 72, 68 were also asked as written: PostHog answers 10 of
them, and so do we.

| Why | How many | |
|---|---|---|
| Only gaps, escapes, or several queries in one text | 27 | Run when they are filled in, one at a time |
| Made-up columns or tables in a test of PostHog's web app | 18 | An error that says what to write |
| SQL for ClickHouse itself, or half a query | 9 | An error with the place |
| Needed something that is there now: `issue_id`, `$virt_...` as columns, `posthog.ai_events`, `argMinMerge` and `person` of a recording, `raw_cohort_people`, `last_seen_at` of persons | 11 | |
| `system.*`: tables of PostHog's own database, such as flags, issues and accounts | 7 | Some work at `/query/`, see above. A saved insight gets an error |

What people save is in `crates/query/tests/saved_insights.txt`, which a test runs.

## Web analytics

`WebOverviewQuery`, `WebStatsTableQuery`, `WebGoalsQuery`, `WebExternalClicksTableQuery`,
`WebVitalsPathBreakdownQuery` and `SessionAttributionExplorerQuery` go to the same
endpoint, with the fields and results of PostHog. The code is in `crates/query/src/web`.

- Visits count for the period in which their session started, and events only if they are in
  one of the periods themselves. Without a comparison, tables other than pages, goals and
  outbound clicks also count sessions from before the range. All of this as in PostHog.
- A session is found by the time in its id, with 3 days before and after the range, and then
  has all its events. Its first event says when it started. That can be weeks before the id,
  if the clock of a device was wrong. Ids that are no UUID of version 7 have no time, and are
  found by their events; PostHog has no session for them.
- Sessions come from the ClickHouse table `sessions`, which grows with each insert into
  `events` and only repeats what these say: see `crates/persons/src/sessions.rs`. The counts of
  page views, clicks, screens and URLs are the sizes of sets of hashes, 8 bytes for each event, so
  an event that comes twice or late counts once. Only `$urls` is made from the events. After the
  update that brings the counts, a job fills them for old sessions, and until then they are made
  from the events, which is slower.
- The bounce rate of a page is that of the sessions that began there. It is empty for a
  page where none did, but 0 if the time on page is asked for too, and so is a time that
  nobody knows. All of this as in PostHog.
- Referrer, UTM values, click ids and exit click of a session are those of its first or last
  event, as in PostHog. If that event has none, the session has none. URLs are the first and
  the last there is.
- `session.$channel_type` follows PostHog's rules, and those of the project in the setting
  `modifiers.customChannelTypeRules`. The known sites are in `hogql/channels.txt`.
- `properties.$virt_is_bot`, `$virt_bot_name`, `$virt_bot_operator`, `$virt_traffic_type` and
  `$virt_traffic_category` work in all queries and filters, by the user agent. PostHog also
  knows the networks of some crawlers, and rules of the project. The list is `hogql/bots.txt`.
- Speed, measured with 30 million events in 60 days (15 million a month), ClickHouse with 2 CPUs and
  2 GB, one tile at a time and compared with the period before. Each tile of the page takes at most
  2.2 s for 7 days (2.6 s for the first one after a start of ClickHouse) and at most 3.7 s for 30
  days, except "Pages" (known limit): 7.9 s for 30 days.
  The whole page, whose tiles come at once and take turns, was there after 8 s for 7 days and 21 to
  23 s for 30 days. The numbers at the top are slower with a filter by country (7 s for 30 days) or
  channel (12 s), since the events are read then.
- "Pages" could be faster with a table of the page views of each session and path, filled like
  `sessions`. It would need the same care when events are deleted, repeated or late, so it is not
  built.
- Not there: `includeTrafficMetrics`, `sampling`, and the fields that say how a result was made (`preComputeStrategy`).

## Limits when running

| | |
|---|---|
| Rows | 100 without `LIMIT`, and at most 50,000. `hasMore` says if there are more |
| Time | 60 seconds; 300 seconds for insights; 180 seconds if a typed query reads the whole JSON of the properties, as for `$set`, `$insert_id` and other names that `LEFT_OUT` in `hogql/schema.rs` lists |
| Memory | 700 MB |
| Rows read | 2 billion |
| Size of the result | 10 MB, and 400,000 values (rows x columns) |
| At the same time | 2 in all. People take turns, and wait up to 15 minutes; what nobody waits for, up to 5 |
| Kept results | 60 seconds, or a minute for each second that the query took, at most an hour, if not larger than 4 MB. `"refresh": "force_blocking"` runs the query again |

If the client closes the connection, ClickHouse stops the query, unless another
client waits for the same one.

### Insights over 90 million events

Half a year with 500,000 persons and 7.5 million sessions, ClickHouse with 2 CPUs and 2 GB
(`tools/test/insight-speed`), measured on 23 December. One question at a time. The machines
differ in speed, so only compare times within one line.

| Insights | 30 days | 180 days | Memory at most | Commit |
|---|---|---|---|---|
| Trends | 0.1 to 4.9 s | 0.2 to 24 s | 581 MB | 5f0d368c |
| Funnels | 5 to 15 s | 14 to 39 s | 534 MB | 5f0d368c |
| Retention | 1.4 to 11 s | 4 to 22 s | 400 MB | 5f0d368c |
| Lifecycle and stickiness | 1.4 to 7 s | 5 to 14 s | 320 MB | 5f0d368c |
| Paths | 7 to 13 s | 24 to 63 s | 527 MB | 5f0d368c |
| Trends by a property of the session | 4.3 s | 55 s | 435 MB | 575ad6ec |
| Retention by a property of the session | 10.6 s | 139 s | 696 MB | 575ad6ec |

The last two with other settings, on the machine of their two lines (one run each):

| | Trends, 30 days | Retention, 30 days | Trends, 180 days | Retention, 180 days |
|---|---|---|---|---|
| Groups go to the disk at 150 MB | 4.3 s | 10.6 s | 55 s, 435 MB | 139 s, 696 MB |
| At 300 MB, as other queries | 2.6 s | 5.0 s | 21 s, 427 MB | 58 s, 491 MB |
| 150 MB, `LowCardinality` | | | 21 s, 384 MB | 50 s, 599 MB |
| 150 MB, `grace_hash` | | | 21 s, 217 MB | 48 s, 497 MB |
| 150 MB, both | 3.1 s | 7.1 s | 22 s, 198 MB | 63 s, 313 MB |
| 150 MB, `full_sorting_merge` | | | 41 s, 433 MB | fails for memory |

150 MB brought nothing, so sessions have the limit of all queries again. In both ranges it was
measured first, when less was in the memory of Linux, so a part of the difference can come from
that. `grace_hash` with `LowCardinality` needs the least memory, if it is ever too little.

## The newest events

`SELECT ... FROM events [WHERE ...] ORDER BY timestamp DESC LIMIT n` is what people type first. It does
not read all events: `newest.rs` looks for the ids of the newest ones, in the last day, then 7 days,
30 days and everything, with only the columns that the condition needs. Then the query runs as
written for these events. The answer is the same. Everything that is not one row for each event runs as before:
aggregates, window functions, `DISTINCT`, joins, `LIMIT BY`, `ARRAY JOIN`, and conditions with a
subquery or a random number.

Over 15 million events of which many parts are not merged yet, with 2 CPUs: 0.15 to 0.45 s, before 2.4 to 2.9 s.
`SELECT event, count(), uniq(person_id) FROM events GROUP BY event` takes 3.3 to 4.4 s there. More
than half of that is to count events that are stored twice only once, a quarter to find persons
after merges. When a month is one part, a day after its last event, both are faster.
`tools/test/insight-speed typed` measures such queries.

## API

All need the scope `query:read`.

| `POST /api/environments/{team}/` | Body |
|---|---|
| `query/` | `{"query": {"kind": "HogQLQuery", "query": "SELECT 1"}}` or an `EventsQuery` |
| `query/validate/` | `{"query": "SELECT 1"}`. Finds the first error without running it |
| `query/autocomplete/` | `{"query": "SELECT ev", "position": 9}` |

`GET .../query/schema/` has all tables with their columns.
`GET /api/projects/{team}/live_events/?event=&distinct_id=` sends events as they are stored, as
server-sent events. It ends after 15 minutes, and the client connects again. At most 100 can be open.

Positions count UTF-16 units, like JavaScript.

## For developers

Text becomes a syntax tree (`parser.rs`, `ast.rs`), and that becomes a tree of
ClickHouse SQL (`compile.rs`, `sql.rs`). Insights make the first tree in code, with
`build.rs`. Two rules hold because the second tree cannot say anything else:

- A table is only in `Scan`, which is always written with `WHERE team_id = ...`.
- Names are generated (`c1`, `t2`) or constants of the program, and values are
  parameters. No text of a user is ever part of the SQL.

To add a column, edit `schema.rs`. To add a function, edit `functions.rs`: think
first about whether it can read anything outside of the query, and whether it stops at
the time limit. Its name also goes into `tests/functions.txt`. Then add a case to
`tests/corpus.rs`, which runs on ClickHouse. `tests/golden.txt` has the exact SQL
of some queries.

Common event properties have a column of their own (`PROPERTY_COLUMNS` in `schema.rs`),
which queries use without being told. To add one, add it there and in a new migration.
