# 5. Session recordings

Samples of each format, with the events they must decode to, are in `fixtures/migration/recordings/`.

## 5.1 Formats

| Name | Metadata | Data | Where it occurs |
| --- | --- | --- | --- |
| **v2** | `session_replay_events` with `block_urls` | Object storage, Snappy blocks | Since ClickHouse migration 0115 (block columns) |
| **v1** | `session_replay_events` without `block_urls` | Object storage, one gzip file per chunk | Before v2 (dates **UNVERIFIED**) |
| **LTS** | `posthog_sessionrecording.object_storage_path` | Object storage, copies of pinned recordings | Same |
| **ClickHouse chunks** | `session_recording_events` | In the row, `snapshot_data` | Before about mid 2023, TTL about 3 weeks |
| **Postgres** | `posthog_sessionrecordingevent` | In the row | Before 2021 |

Only v2 has code at HEAD. **The other four are UNVERIFIED against this checkout**: they were removed, and the descriptions below come from earlier releases plus what HEAD still shows (migrations 0095, 0288, 0341, 0697, 1368; ClickHouse migrations 0006, 0020, 0021, 0036, 0043; prefixes in `nodejs/bin/migrate-minio-to-seaweedfs.js`; `snapshot_data_by_window_id` in `products/session_replay/backend/models/metadata.py`). `check` settles it for each install: list the prefixes, read `DISTINCT storage_version`, run `SHOW CREATE TABLE` on the two tables, and decode one sample of each kind.

## 5.2 The index: `session_replay_events`

An AggregatingMergeTree. **One session has many rows, so always aggregate.** Older versions lack some columns: build the list from `system.columns`.

**First load all deleted sessions, without a filter on dates:**

```sql
SELECT team_id, session_id FROM session_replay_events GROUP BY team_id, session_id HAVING max(is_deleted) = 1
```

A delete is a row of its own. It has the time of the *delete* as `min_first_timestamp`, no distinct id, no blocks and no retention (`createDeletionBlockMetadata` in `nodejs/src/ingestion/pipelines/sessionreplay/shared/metadata/session-block-metadata.ts`). So it is on another day than the recording, often weeks later, and a query with a window of days does not see it and restores the recording. The query reads three small columns. Repeat it after the last pass, and remove at the target what was deleted in the meantime.

Then read the sessions of one day, with no upper limit in time:

```sql
SELECT session_id, anyIf(distinct_id, distinct_id != ''), min(min_first_timestamp) AS start, max(max_last_timestamp) AS end,
       groupArrayArray(block_first_timestamps) AS firsts,
       groupArrayArray(block_last_timestamps)  AS lasts,
       groupArrayArray(block_urls)             AS urls,
       argMinMerge(first_url), sum(click_count), sum(keypress_count), sum(mouse_activity_count),
       sum(active_milliseconds), sum(console_log_count), sum(console_warn_count), sum(console_error_count),
       sum(size), sum(event_count), sum(message_count), argMinMerge(snapshot_source),
       max(retention_period_days), max(is_deleted)
FROM session_replay_events
WHERE team_id = {team:Int64} AND min_first_timestamp >= {day:Date} - 1
  AND session_id IN (SELECT session_id FROM session_replay_events WHERE team_id = {team:Int64} AND toDate(min_first_timestamp) = {day:Date})
GROUP BY session_id
HAVING toDate(start) = {day:Date}
```

- Sort key: (toDate(min_first_timestamp), team_id, session_id). Page by day, then session id.
- A session can cross midnight, so its rows are in two days or more. The query starts one day early, and `HAVING` gives each session to one day only.
- In the list of deleted sessions, or `max(is_deleted) = 1`: the user deleted it. Do not copy, count it.
- `retention_period_days` null means 30. Expiry is start day plus that. Expired recordings can still have objects, since hobby has no bucket lifecycle. Skip them by default and offer a switch.
- The arrays `firsts`, `lasts`, `urls` must have the same length. Zip them, then sort by first timestamp. The player shows nothing if the first block does not start at `start`, or if lengths differ. The data is still readable: copy it and mark it incomplete.
- `''` or null urls: a row written by v1 or by a failed upload.

Console logs of a session are in `log_entries` with `log_source = 'session_replay'` and `log_source_id = session_id`, TTL 90 days.

## 5.3 v2 objects and blocks

- Bucket `SESSION_RECORDING_V2_S3_BUCKET` (default `posthog`), prefix `SESSION_RECORDING_V2_S3_PREFIX` (default `session_recordings`).
- Key: `<prefix>/<retention>/<unix ms>-<16 hex>`, where retention is `30d`, `90d`, `6m`, `1y` or `5y`. Early v2 had no retention part: `<prefix>/<unix ms>-<16 hex>`. **UNVERIFIED**, but it needs no special case, because the full key is in the url.
- One object holds blocks of **many sessions and teams**, one after another. You cannot copy it for one project without cutting it.
- Url: `s3://<bucket>/<key>?range=bytes=<start>-<end>`, both ends included. Source: `nodejs/src/ingestion/pipelines/sessionreplay/sessions/s3-session-batch-writer.ts`.
- A block is **raw Snappy** (block format, no frame header, starts with the uncompressed length as a varint). Inside is JSON Lines, one event per line: `["<window id>", {<rrweb event>}]`.
- No encryption on self-hosted installs. The cloud version encrypts with a key per session (libsodium secretbox, keys in DynamoDB); the code runs only when `CLOUD_DEPLOYMENT` is set. If a block is not valid Snappy, report that and do not guess.
- Times are already corrected for clock skew.

To get the event list: for each url in order, get the range, decompress, split by the byte `\n` only (packed events hold characters such as U+0085, which many "split lines" functions also break at), parse, drop empty lines, group by window id, sort each window by `timestamp` (stable).

Events can hold compressed parts of their own, made by posthog-js: `"cv": "2024-10"`. Then `data` of a full snapshot (type 2) is a string, or for an incremental snapshot (type 3) with `source` 0 the fields `adds`, `removes`, `texts`, `attributes`, and with `source` 8 `adds`, `removes`. Each is a "binary string": one character per byte (Latin-1), gzip (`1f 8b`) or Zstandard (`28 b5 2f fd`), which gives JSON. Decode the characters to bytes with Latin-1, not UTF-8. See `common/replay-shared/src/snapshot-processing/decompress.ts`. Copy them as they are if the target's player is built on the same decoder.

## 5.4 v1 objects (UNVERIFIED)

- Key: `session_recordings/team_id/<team>/session_id/<session>/data/<first ms>-<last ms>`. The prefix is `SESSION_RECORDING_REMOTE_FOLDER` (still in `nodejs/src/ingestion/pipelines/sessionreplay/config.ts`, default `session_recordings`).
- Content: gzip of JSON Lines, `{"window_id": "<window>", "data": [<event>, ...]}`.
- There is no index. List the prefix of the session. Files can overlap after a consumer restart, so remove duplicates: same window, `timestamp`, and identical JSON.
- The same prefix `session_recordings/` holds v2 (`30d/...` or digits) and v1 (`team_id/...`). Tell them apart by the next path part.
- Sessions without block urls and without a v1 prefix have only metadata. Count them as lost at the source.

## 5.5 LTS and older (UNVERIFIED)

- `posthog_sessionrecording` has rows only for recordings that were pinned, opened, deleted or summarised. `storage_version` null or `2022-12-22`: `object_storage_path` points to **one** gzip JSON object `{"version": "2022-12-22", "distinct_id": ..., "snapshot_data_by_window_id": {"<window>": [events]}}`. `2023-08-01`: the path is a prefix with v1 files.
- `full_recording_v2_path` (0697) is a url of the v2 kind, in prefix `session_recordings_lts/`.
- These columns were dropped from Django's state in 1368 and can still be in the database.
- `session_recording_events` rows: `snapshot_data` is JSON. Without chunks it is one rrweb event. With chunks: `{"chunk_id", "chunk_index", "chunk_count", "data", "compression": "gzip-base64", "has_full_snapshot", "events_summary"}`. Group by `chunk_id`, sort by `chunk_index`, join the `data` strings, then base64, gunzip, decode as UTF-16 with surrogates allowed, parse as a JSON list of events. All chunks must be there, else that group is lost. The table has a short TTL, so an active install most likely has none.

## 5.6 Two object stores

Hobby installs changed their store twice, and nothing moved by itself. Period 4 is read from the compose files at HEAD. **Periods 1 to 3 are UNVERIFIED**: they are put together from the migration scripts and comments in the repository, not from the compose files of those releases. Read the real endpoints from the environment of the running containers.

| Period | `OBJECT_STORAGE_*` (exports, media, symbol sets, v1, LTS) | `SESSION_RECORDING_V2_S3_*` (v2 blocks) |
| --- | --- | --- |
| 1 | MinIO, `objectstorage:19000`, volume `objectstorage`, keys `object_storage_root_user` / `object_storage_root_password` | same MinIO |
| 2 | MinIO as before | SeaweedFS, `seaweedfs:8333`, volume `seaweedfs`, keys `any` / `any` |
| 3 | SeaweedFS `objectstorage`, volume `objectstorage-data` | SeaweedFS `seaweedfs` |
| 4 (HEAD) | SeaweedFS `objectstorage:19000` on volume `seaweedfs`, bucket `posthog-files`, keys from `.env` | the same server, bucket `posthog` |

So with both MinIO and SeaweedFS holding data, the install is probably in period 2 or a later one with the old volume kept. In that state:

- **New v2 blocks go to the store in `SESSION_RECORDING_V2_S3_ENDPOINT`.** Read this value from the environment of the session replay ingestion container, not from Django's: only the ingestion decides where data is written.
- v2 blocks from before the switch are in MinIO, unless `bin/migrate-storage-hobby` or `bin/migrate-minio-to-seaweedfs` was run. v1 and LTS objects are in MinIO.
- **A block url does not name its server.** It has only a bucket and a key, and the bucket is called `posthog` in both. The player asks the current store only, so older recordings look broken in the old interface although their data is there. We can recover them.
- One session that was live during the switch has blocks in both.
- Markers in `.env`: `SESSION_RECORDING_STORAGE_MIGRATED_TO_SEAWEEDFS`, `OBJECT_STORAGE_MINIO_REMOVED`, `OBJECTSTORAGE_MERGED`, `SESSION_RECORDING_V2_METADATA_SWITCHOVER` (when v2 began). They are hints: a marker can be set after a copy that failed in part.

**How `copy` finds each block.** The CLI takes a list of stores, in order: the current v2 store, the general store, then any other. Each has endpoint, keys, region and path-style addressing on.

1. For each store list `session_recordings/` and `session_recordings_lts/` once and keep key, size and ETag in a local file. A listing of tens of GB in v2 objects is only thousands of keys. It also gives the first and last date in each store, from the ms in the key.
2. For each url look the key up in those listings. Take the first store that has it **and** whose object is at least `end + 1` bytes long. Fall back to the next one if decoding fails.
3. In both with different size or ETag: decode from the first, then the second, and report it. Keys contain random parts, so the same key means the same upload, and a difference means a cut copy.
4. In neither: report the session and block as missing. Never fail the run.
5. Objects that no url points to: count by store and size. They are blocks of expired or deleted sessions, or an index row that was lost.

`check` prints this as one table: per store, objects, bytes, first and last date, and the share of referenced blocks found there.

Read with ranges, 8 to 16 at a time. Better: read each object once as a whole and cut all its blocks, sorted by key and offset, when most of its blocks are wanted. That turns many small reads into one, and SeaweedFS and MinIO on one disk like that much more.

MinIO's files on disk (`xl.meta`) and SeaweedFS volumes cannot be read directly. If MinIO is stopped, start it against the old volume, read-only for clients, before the copy. That is a step for the operator.

## 5.7 What to write at the target

Store window id, event JSON unchanged, first and last time, and keep `session_id`, `distinct_id`, counters and `first_url`. Verify per session: number of events, first and last timestamp, and a hash over the sorted list of `(window id, sha256 of the event text)`.

`migrate verify --recordings` reads the blocks at the source again and compares them with those that are kept here. It stops `cutover` when a recording or a part of it is missing, has other content, or was deleted at the source but not here. The next `migrate copy --recordings` does these days again. Copied parts that the source no longer has are only a warning, since recordings expire there. It reads as much from the object store as the copy does, so it takes about as long. Each copy has to be compared again before `cutover` goes on.

Recordings are linked to events by `$session_id` in the event properties, and to notebooks, comments, playlists (`posthog_sessionrecordingplaylist`, `posthog_sessionrecordingplaylistitem`) and `posthog_sharingconfiguration` by session id. Keep the ids.
