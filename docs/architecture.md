# Architecture

Items marked OPEN are settled by the lane that is named there.

## Shape
One Rust binary, Postgres, single-node ClickHouse. The binary serves the API,
the SDK endpoints and the embedded web app, and runs ingestion and jobs.

    SDK -> capture -> disk log (fsync) -> 200 OK
                          |
                          +-> ingest: persons, dedup -> ClickHouse
                          +-> mirror: forward to the old instance
                          +-> live events (memory only, may drop)

Postgres holds state that changes: accounts, projects, persons, flags, cohorts,
dashboards, jobs. ClickHouse holds what is appended: events, replay index,
later logs and spans. Replay data is files on disk, or S3 if configured.

## Crates
| Crate | Owns | May depend on |
|---|---|---|
| core | ids, errors, config, traits, fakes | - |
| api | HTTP server, auth, OpenAPI, embedded UI | all |
| capture | SDK endpoints, decoding, disk log | core |
| ingest | log consumers, dedup, ClickHouse writer, mirror | core, ai (costs) |
| persons | persons, groups, merges | core |
| flags | evaluation, remote config | core |
| query | HogQL and insights | core |
| jobs | queue and schedules | core |
| ai | costs, OpenTelemetry for AI, traces, prompts, MCP server | core, query |
| replay | recording storage and reads | core |
| logs | OpenTelemetry logs and traces: intake, storage, search | core, capture, query |
| migrate | migration CLI | core and the crates it writes through |

Modules meet through traits in `core`, each with a fake. `core` is one crate
more than the brief lists; without it the modules would depend on each other.

## Disk log
Rules, in order of importance:
1. A 2xx is sent only after the record is fsynced. Waiting requests share one
   fsync (group commit). A failed fsync poisons the segment: stop acknowledging,
   never retry fsync on the same file and assume it worked.
2. Records are length-prefixed with a checksum. After a crash a torn tail is
   cut off; a bad record elsewhere is quarantined and reported, not skipped
   silently.
3. The log keeps reserve space, so a ClickHouse outage or a full disk is noticed
   long before intake stops. Status codes cannot prevent loss: under a constant
   503, Node and Python SDKs drop a batch after 4 attempts. When the log is full:
   503 with `Retry-After: 30`. Never 429 or another 4xx, which browsers drop at
   once, and never a 2xx other than 200.
4. A segment is deleted only when every consumer has passed it. Each consumer
   (ingest, mirror) has its own durable position, so an unreachable old
   instance cannot block ingestion.
5. Streams are separate (`events`, `replay`, `logs` with traces, later `ai`), so
   large recordings cannot delay events.

The log sits behind a trait: append, read from position, commit position. Kafka
can implement it later.

## Contracts
`crates/core` has the record formats, one trait per module, and a fake for each.
Every module gets a `Context` with all of them, and has `routes()`, `jobs()` and
`run()`, which the server calls.

Capture does not look up the token, so an unknown token still gets 200, as in
PostHog. Ingestion finds the team. If the lookup fails, it waits; if no team has
the token, it counts and drops the event.

## No visible duplicates
Three layers, because each covers a gap in the others:
1. Crash between insert and commit: the batch's log range is written durably
   before the insert, and is the ClickHouse deduplication token. A replay sends
   the same range with the same token. ClickHouse writes its list of tokens
   without fsync, so a power cut can take the last ones away, and the same batch
   is then stored twice (5 of 5 power cuts right after an insert; never after a
   kill). So no table may rely on the token alone: see the list below.
   The other way round, ClickHouse writes a token just before the rows are in place.
   Killed in between, it takes the repeat for one that it has. So after every
   repeated insert, the writer looks whether the rows are there, and stores what is
   missing without a token.
   Logs and spans of a second try are looked for before they are stored, and what
   is missing is stored without the check of tokens.
2. SDK retry with the same UUID: a recent-UUID window in the writer, rebuilt
   from the log and ClickHouse at start.
3. Everything else, however late: the events table collapses rows with the same
   key, and queries that must be exact deduplicate on read. OPEN: cost of this at
   100M events, to be measured in lane A.

**Event key: (team, UTC day, event name, distinct id, uuid).** This is PostHog's
key. The uuid alone is not unique in existing data, so the recent window in 2
uses the whole key too.
**Known exception, as in PostHog:** the time of an event is corrected with the
server's clock. If that clock jumps to another day between an event and its
repetition by the SDK, the event is stored on both days. A jump never loses events.

Copied history and mirrored events can overlap: the live
row wins, so rows carry a version and copied rows get a lower one.

Distinct ids are normalised at intake as PostHog does (NUL replaced, cut at 200
characters), and future times are clamped the same way. Otherwise keys differ
between the two systems.

### What a batch does that ClickHouse stores twice
Every table is in this list. A new one needs a row here, and one that adds up needs a reason.

| Table | Stored twice | Read |
|---|---|---|
| `events` | One row by its key, after a merge | SQL, insights, AI, surveys, experiments and issues with `FINAL`. Without it: exports (`LIMIT 1 BY` the key), deliveries (one by uuid), spikes (`uniqExact(uuid)`), and questions for a uuid, a day or the last time |
| `sessions`, by the view `sessions_from_events` | The same: only min, max, any, sets and argMin, no counts and sums | The parts are joined on read. It can be made again from the events |
| `sessions_changed`, `sessions_ready` | A mark that is there twice | Read as a set |
| `persons`, `groups`, `person_overrides` | One row by its key; the outbox may send a row again | `FINAL` |
| `cohort_members` | One row by cohort, version and person | As a set. The number of members is in Postgres, from the calculation |
| `replay_blocks` | One row by the uuid that an upload got before the log | `FINAL` for counts, sizes and the player. Else as a set, or the last time of expiry |
| `replay_console_logs` | One row by time, level and text | `FINAL`, or as a set |
| `logs`, `trace_spans` | **Two rows**: a plain MergeTree, since `FINAL` over logs costs too much | A batch that is done again asks first which rows are there, once no insert of it runs any more (`crates/logs`) |
| `log_attributes` | **`attribute_count` is too high** until the row expires | An estimate: it orders the suggestions of values, and only the API shows it. A row has no id to ask for, and no count of logs comes from it |
| `exchange_rates`, `new_exchange_rates` | The first row counts (`Join(ANY)`) | - |
| `schema_migrations` | A name that is there twice | `DISTINCT` |

There are no tables with sums for web analytics, usage, issues or experiments: those are counted
from `events` each time, and the results in Postgres replace each other. Postgres counts
`ingestion_warnings` from the batch and not from ClickHouse, and keeps the name of the last batch.

What may still be a little too high until ClickHouse merges the rows, as nobody decides by it: the
number of events in the list of export runs, what a project usually has when a spike is looked
for, and the rows of each table on the page of the instance.

## Persons
Postgres is authoritative. Merges are transactional and idempotent. Events keep
the person id from ingestion; merges write an override that queries apply and a
job folds in later. A batch is applied once: Postgres
keeps the last batch and its results per team, because applying a merge twice can
give another result. PostHog projects can read person properties either as of the
event or as of now, and results differ, so the mode is stored per project and
kept by the migration. New projects read current values, PostHog's self-hosted
default.

The uuid of a new person is derived from team id and distinct id with PostHog's
formula, so both systems give a new person the same uuid while mirroring.

## Projects and environments
A project can have several environments. An environment is what PostHog calls a
team: it has the token, and all data belongs to it. Both ids are kept by the
migration. New projects get one environment, and the UI shows a switcher only
where there are more.

Access is by organisation role plus private projects. PostHog's finer rules per
dashboard, flag or role are not in v1. `migrate check` stops if they are in use,
because leaving them out would silently widen access.

## Queries
HogQL is parsed to a typed tree, resolved against an allowlist, then printed as
ClickHouse SQL. Project filters are added by the compiler to every table access,
never by string editing. Insights build the same tree. Every query has limits on
time, memory and rows, and runs as a read-only ClickHouse user.

## Budgets
| | Idle | Target load |
|---|---|---|
| App | 200 MB | 70 MB measured, see [operations.md](operations.md#memory-and-cpu) |
| Whole stack | 2 GB | 2 vCPU / 4 GB at 15M events/month, bursts of 500/s |

In-process caches count against one size limit.

## Security
- Tenant isolation is tested per endpoint: another project's id gives 404.
- Secrets are encrypted with `SECRET_KEY` from the environment, which is never
  stored in the database. API keys are stored hashed.
- Webhooks and other outgoing requests block private addresses by default.

## Data beyond v1
Logs, traces and AI data use the same log trait and ClickHouse writer with their
own streams, tables and retention. The v1 contracts must not assume that every
record is an event.

## Ownership in phase 1
| Lane | Owns | Implements |
|---|---|---|
| A capture, log, writer, mirror | `crates/capture`, `crates/ingest`; tables of cookieless state, ingestion warnings, event and property definitions | `DurableLog`, `GeoIp` |
| B persons and groups | `crates/persons` | `PersonStore` |
| C accounts and jobs | `crates/api/src/accounts`, `crates/jobs` | `Authorizer`, `TeamDirectory`, `JobQueue` |
| D flags and remote config | `crates/flags` | - |
| E HogQL | `crates/query` | `QueryEngine` |
| F web app | `web` except generated files | - |
| G migration | `crates/migrate`; moves the id sequences past the copied ids | - |
| H test platform | `tests`, `tools/test` | - |

The orchestrator owns everything else: `crates/core`, `migrations`, the server
start-up in `crates/api`, root files, CI and generated files. `BlobStore` is built
with replay in phase 2.
