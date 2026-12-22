# Architecture

Status: DRAFT. Items marked OPEN are settled from the P0.2 and P0.3 reports
before any phase 1 lane starts.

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
| ingest | log consumers, dedup, ClickHouse writer, mirror | core |
| persons | persons, groups, merges | core |
| flags | evaluation, remote config | core |
| query | HogQL and insights | core |
| jobs | queue and schedules | core |
| replay | recording storage and reads | core |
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
3. When the disk is nearly full, or the log is at its limit, answer with a
   status that SDKs retry. OPEN: exact status per SDK (P0.2).
4. A segment is deleted only when every consumer has passed it. Each consumer
   (ingest, mirror) has its own durable position, so an unreachable old
   instance cannot block ingestion.
5. Streams are separate (`events`, `replay`, later `logs`, `traces`, `ai`), so
   large recordings cannot delay events.

The log sits behind a trait: append, read from position, commit position. Kafka
can implement it later.

## No visible duplicates
Three layers, because each covers a gap in the others:
1. Crash between insert and commit: the batch's log range is written durably
   before the insert, and is the ClickHouse deduplication token. A replay sends
   the same range with the same token.
2. SDK retry with the same UUID: a recent-UUID window in the writer, rebuilt
   from the log and ClickHouse at start.
3. Late retries outside the window: the events table collapses by UUID, and
   queries that must be exact deduplicate on read. OPEN: cost of this at 100M
   events; the overlap of copied and mirrored events depends on it (P0.3).

## Persons
Postgres is authoritative. Merges are transactional and idempotent. Events keep
the person id from ingestion; merges write an override that queries apply and a
job folds in later. PostHog projects can read person properties either as of the
event or as of now, and results differ, so the mode is stored per project and
kept by the migration.

## Queries
HogQL is parsed to a typed tree, resolved against an allowlist, then printed as
ClickHouse SQL. Project filters are added by the compiler to every table access,
never by string editing. Insights build the same tree. Every query has limits on
time, memory and rows, and runs as a read-only ClickHouse user.

## Budgets
| | Idle | Target load |
|---|---|---|
| App | 200 MB | measured in lane A |
| Whole stack | 2 GB | 2 vCPU / 4 GB at 15M events/month, bursts of 500/s |

In-process caches count against one size limit.

## Security
- Tenant isolation is tested per endpoint: another project's id gives 404.
- Secrets are encrypted with a key from the environment, never stored in the
  database. API keys are stored hashed.
- Webhooks and other outgoing requests block private addresses by default.

## Data beyond v1
Logs, traces and AI data use the same log trait and ClickHouse writer with their
own streams, tables and retention. The v1 contracts must not assume that every
record is an event.
