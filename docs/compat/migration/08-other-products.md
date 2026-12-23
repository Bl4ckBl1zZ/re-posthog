# 8. Error tracking, AI, logs, traces, metrics

These are in use at the source. Error tracking is v2 and AI, logs and traces are v3 of our product, so **cutover for them must wait, and data keeps expiring at the source meanwhile**. Exact Postgres columns are in the [appendix](appendix-postgres-columns.md).

## 8.1 Summary

| Product | Main data | Kept for | Can be read again from `events`? | Copy needed? |
| --- | --- | --- | --- | --- |
| Error tracking | `$exception` rows in `events`; issues in Postgres; symbol sets in object storage | As events | Yes | Yes: events with the v1 copy, the rest in v2 |
| AI | `ai_events`, with a light copy in `events` | **30 days** by default, 365 at most | Only without prompts and answers | Yes, and early: `copy --events` brings both |
| Logs | `logs34`, older `logs32` | **14 days** by default | No | Only if sending to both takes less time than the retention |
| Traces | `trace_spans` | **14 days** by default | No | Same |
| Metrics | `metrics4_*` | Per row expiry | No | Same. Not named by the user, but uses the same intake |

What this means for the plan:

1. **Turn on sending to both sides for logs and traces when v3 can store them, then wait one retention period.** After 14 days (or the team's longer setting) both sides hold the same, and no copy is needed. That is simpler and safer than a copy, since these tables have no key that identifies a row in both.
2. **AI content older than 30 days is already gone.** The first `copy --events` keeps what is there on that day, so do not wait with it.
3. Traffic can be moved **per product**, since each has its own paths (8.6). The new edge can take `/i/v1/logs`, `/i/v1/traces` and AI events and pass them to the old instance only, while analytics run on the new one. So v1 can go live before v3, but the old instance has to stay up, and its interface is still needed for those products.

## 8.2 AI

### Storage

Events named `$ai_generation`, `$ai_embedding`, `$ai_span`, `$ai_trace`, `$ai_metric`, `$ai_feedback`, `$ai_evaluation`. Ingestion writes each one twice (`nodejs/src/ingestion/pipelines/ai/steps/split-ai-events-step.ts`):

- `events`: all properties **except** the heavy ones: `$ai_input`, `$ai_output`, `$ai_output_choices`, `$ai_input_state`, `$ai_output_state`, `$ai_tools` (`heavy_properties` in the limits file read by `products/ai_observability/backend/ai_event_limits.py`).
- `ai_events`: everything, the heavy ones in own columns.

Rows from before ClickHouse migration 0239 (or before the split was turned on) have the heavy properties in `events`. Handle both.

`sharded_ai_events` (`posthog/models/ai_events/sql.py`), with `ai_events` as Distributed table over it:

- ReplicatedReplacingMergeTree(`_timestamp`), **ORDER BY (team_id, trace_id, timestamp, uuid)**, PARTITION BY toYYYYMM(drop_date), TTL drop_date.
- `drop_date` = toDate(timestamp) + `retention_days`. `retention_days` Int16, default 30, 30 to 365, per row, from a Kafka header.
- Keys: `uuid`, `event`, `timestamp`, `team_id`, `distinct_id`, `person_id`, `properties` (JSON without heavy ones).
- Taken out of the JSON (still in `properties` too, so copy only for speed): `trace_id`, `session_id`, `parent_id`, `span_id`, `span_type`, `generation_id`, `experiment_id`, `span_name`, `trace_name`, `prompt_name`, `model`, `provider`, `framework`, token counts, costs, `latency`, `time_to_first_token`, `is_error`, `error`, `error_type`, `error_normalized`, all named `$ai_<column>` in JSON.
- **Heavy columns: `input`, `output`, `output_choices`, `input_state`, `output_state`, `tools`**, Nullable(String), each holding **raw JSON** as it was in the event (a string has its quotes). Null means the property was missing.
- No `elements_chain`, `created_at`, group columns or `person_properties`. Those are only in `events`.

### Blobs

Pictures, audio and long text can be moved to object storage (`nodejs/src/ingestion/pipelines/ai/blob-offload/`). It needs `AI_BLOB_S3_BUCKET` and `AI_BLOB_OFFLOAD_TEAMS`. The code defaults are empty (off), but **the compose files set bucket `ai-blobs` and teams `*`, so on a hobby install it is on**. The JSON then has a pointer:

`phaiblob://v1/sha256/<64 hex>?mime=<mime>&size=<bytes>`

Object: bucket `ai-blobs` (hobby), key `aio/<team_id>/sha256/<hex>`. The pointer has no team or bucket, so take the team from the row. The name is the SHA-256 of the content, which makes checking simple. Blobs may be deleted by a lifecycle rule after the last use, so a missing one is possible. In a hobby install with two stores look in both (5.6).

### Copy method

`migrate copy --events` does this (`crates/migrate/src/history/ai.rs`):

1. For each `$ai_*` event without heavy parts it looks up the row of `ai_events` by trace, then by uuid only, and adds the heavy columns to the end of the properties, as raw JSON. The rest of the properties stays as it is, byte by byte.
2. Pointers are replaced by the file, so that the text is the one the client has sent: `data:<mime>;base64,...`, or only the base64 where the type stands next to it. The bucket is `AI_BLOB_S3_BUCKET` of the source (default `ai-blobs`), and all configured stores are searched. If a file is in none of them, the pointer stays and there is a warning.
3. Texts that have expired at the source are a warning with their number. If a day is copied again later, texts that an earlier copy brought here stay, also when the source no longer has them. **So make the first copy early**: it keeps what would expire until the cutover.
4. Rows of `ai_events` without an event are counted, not copied: somebody may have deleted the event.
5. `migrate verify --events` compares the texts of each event that the source still has, and files by their hash.

New events need nothing: they come here with all texts, and the mirror sends them on complete, unless one is larger than the old instance accepts: then it is only here.

### Postgres

| Tables | Content |
| --- | --- |
| `posthog_llmprompt`, `posthog_llmpromptlabel`, `posthog_llmpromptdependency` | Prompts with versions. Apps fetch them at run time, so they are as critical as flags |
| `llm_analytics_evaluation`, `..._evaluationconfig`, `..._llmproviderkey`, `..._llmmodelconfiguration` | Automatic scores. The provider key is encrypted (4.2) |
| `llm_analytics_dataset`, `..._datasetitem`, version and revision tables | Test data |
| `llm_analytics_offlineexperiment*`, `llm_analytics_offlineevaluation*` | Experiment results, with payload tables |
| `llm_analytics_reviewqueue*`, `llm_analytics_tracereview*`, `llm_analytics_scoredefinition*` | Reviews by people. Cannot be computed again |
| `llm_analytics_tagger`, `llm_analytics_clustering*`, `ee_llmtracesummary`, `ai_observability_*` | Mostly derived |
| `llm_analytics_llmskill*`, community skill tables | Skills |
| `ee_conversation*`, `ee_corememory` | Chats with PostHog's own assistant. Not product data: report |

## 8.3 Logs

`logs34` (`posthog/clickhouse/logs/logs34.py`; ClickHouse migration 0280), before it `logs32` (0211). The alias `logs_distributed` points to the current one. Database: `CLICKHOUSE_LOGS_DATABASE`, by default the main one. **Both tables can hold rows**: read the one behind `logs_distributed` first, then any other `logs<number>` with rows in `system.parts`.

- ReplicatedMergeTree. **No deduplication.** ORDER BY (team_id, time_bucket, service_name, resource_fingerprint, severity_text, timestamp), `time_bucket` is the start of the day (older versions differ: read `sorting_key`). PARTITION BY toDate(original_expiry_timestamp), TTL original_expiry_timestamp.
- Columns to copy:

| Column | Type | Note |
| --- | --- | --- |
| `uuid` | String | UUIDv7 made by the capture service. Never sent by the client |
| `team_id` | Int32 | |
| `trace_id`, `span_id` | String | **Base64 of the 16 or 8 bytes**, not hex. All zero or `''` means none |
| `trace_flags` | Int32 | |
| `timestamp` | DateTime64(6) | Replaced by the time of arrival when more than 24 hours away from it. The first value is then in the attribute `posthog.original_timestamp` |
| `observed_timestamp` | DateTime64(6) | Time of arrival. Use it as watermark |
| `body` | String | |
| `severity_text`, `severity_number` | LowCardinality(String), Int32 | |
| `service_name`, `instrumentation_scope`, `event_name` | String | |
| `resource_attributes` | Map(LowCardinality(String), String) | |
| `attributes_map_str` | Map | **Keys end in `__str`.** Remove the 5 characters |
| `original_expiry_timestamp` | DateTime64(6) | Keep: retention is per row |
| `pattern`, `pattern_version`, `internal_source`, `auth_type` | | Later columns, optional. Rows with `internal_source` set are PostHog's own |

- Skip: `time_bucket`, `created_at`, `resource_fingerprint`, `attributes_map_float`, `attributes_map_datetime` (computed), aliases, and `_partition`, `_topic`, `_offset`, `_bytes_*`, `_record_count`.
- Attribute values lost their type at the source: `42` and `"42"` are both the text `42`. Tested on ClickHouse 26.3: `JSONExtractString` gives `42`, `true` and `[1,2]` as text. Older ClickHouse versions returned `''` for values that are not strings, so rows from before a ClickHouse upgrade may have lost them (**UNVERIFIED** from which version; `check` compares the share of empty values per key and month).
- Side tables `log_attributes*`, `logs_volume_buckets`, `logs_pattern_buckets`, `logs_kafka_metrics`, `logs_billing_metrics`: derived, skip.

**Copy method**, if it is needed: page by the whole sort key plus `uuid`, one team and one day at a time:

```sql
... WHERE team_id = {t} AND time_bucket = {day}
  AND service_name >= {service} AND (service_name > {service} OR resource_fingerprint >= {fingerprint})
  AND (service_name, resource_fingerprint, severity_text, timestamp, uuid) > (...)
ORDER BY team_id, time_bucket, service_name, resource_fingerprint, severity_text, timestamp, uuid LIMIT 50000
```

`uuid` is not in the sort key, so ClickHouse sorts only within equal prefixes. The target key must include `uuid` so that a repeated page changes nothing. The capture service can write a row twice after a retry, with **another** uuid: these doubles cannot be told from real ones, so copy them as they are. Set an upper limit `observed_timestamp < cutoff` for the copy.

Counts: `count()` per team, day and service, over a fixed `observed_timestamp` range. Rows expire while you count, so leave out the last day before expiry.

**Settings in Postgres:** `posthog_team.logs_settings` (`retention_days`, default 14, and more), `logs_teamlogsconfig`, `logs_logsretentionrule`, `logs_logsexclusionrule` (drops data at intake, so both sides must apply the same), `logs_logsmetricrule`, `logs_logsview`, `logs_logsalertconfiguration` with `..._logsalertevent` and `..._logsalertcheck` (history), `logs_logssigningsecret` (encrypted).

## 8.4 Traces

`trace_spans` (`posthog/clickhouse/traces/spans.py`, migration 0290), Distributed twin `trace_spans_distributed`. Traces have no table of their own: a trace is all spans with one `trace_id`.

- ReplicatedMergeTree, no deduplication. ORDER BY (team_id, time_bucket, service_name, resource_fingerprint, status_code, name, timestamp), `time_bucket` is 4 hours. PARTITION BY toDate(original_expiry_timestamp), TTL original_expiry_timestamp.
- Columns to copy: `uuid`, `team_id`, `trace_id`, `span_id`, `parent_span_id` (all three Base64; a root span has an empty or all-zero parent), `trace_state`, `name`, `kind` Int8, `flags`, `timestamp`, `end_time`, `observed_timestamp`, `status_code` Int16, `service_name`, `resource_attributes`, `instrumentation_scope`, `attributes_map_str` (keys end in `__str`), `dropped_attributes_count`, `dropped_events_count`, `dropped_links_count`, `events` Array(String), `links` Array(String) (each one JSON text), `original_expiry_timestamp`.
- Skip the computed `time_bucket`, `is_root_span`, `created_at`, `duration_nano`, `resource_fingerprint`, `attributes_map_float`, `attributes_map_datetime`. `duration_nano` has only microsecond precision, because `end_time` has.
- Here `(team_id, trace_id, span_id)` is a natural key, given by the sender. So traces **can** be compared and deduplicated between a copy and mirrored data, unlike logs. Some senders use the same span id twice (client and server halves in some libraries), so add `kind` and `name` before you call two rows the same.
- Copy method, watermark and count as for logs. Also compare the number of distinct `trace_id` per day.
- Postgres: `tracing_teamtracingconfig` (`retention_days`, attribute keys for person and session), `tracing_tracesretentionrule`, `tracing_tracingview`.
- Skip `trace_attributes*`, `trace_spans_kafka_metrics`.

## 8.5 Metrics

`posthog/clickhouse/metrics/metrics4.py`: `metrics4_samples` (Aggregating, one row per series and hour with arrays of points, ORDER BY (team_id, metric_name, time_bucket, series_fingerprint, histogram_bounds_hash)), `metrics4_series` (Replacing(`timestamp`), labels of each series, ORDER BY (team_id, metric_name, series_fingerprint, time_bucket)), `metrics4_names`, `metrics4_attributes`. Older generations `metrics1`, `metrics2`, `metric_series*`, `metric_samples1`, `metric_names3` can still hold rows. Rows of one key must be merged (concatenate the arrays, sort by time, remove equal points) before you use them. Postgres: `metrics_metricrecordingrule`, dashboards use `MetricsQuery` nodes. Report only, until somebody asks for metrics.

## 8.6 Intake paths

| Product | Paths | Service | Token |
| --- | --- | --- | --- |
| AI | `/i/v0/ai`, `/i/v0/ai/batch`, `/i/v0/ai/otel`, `/i/v0/ai/otel/v1/traces`, `/i/v1/ai/events`, and `$ai_*` events on the normal event paths | capture, capture-ai | As events, or Bearer |
| Logs | `/i/v1/logs`, `/v1/logs`, `/i/v1/logs/datadog...`, `/i/v1/logs/vercel...`, `/i/v1/logs/aws/firehose` | capture-logs | `Authorization: Bearer <project token>`, or `?token=` |
| Traces | `/i/v1/traces`, `/v1/traces` | capture-logs | Same |
| Metrics | `/i/v1/metrics`, `/v1/metrics`, `/i/v1/prometheus/write` | capture-logs | Same |

Bodies are OTLP protobuf or JSON, possibly gzip. For mirroring forward the bytes as received, with the same `Content-Type`, `Content-Encoding` and `Authorization`. Delay beyond 24 hours changes the timestamp (8.3), so a queue for these must be drained within a day.

## 8.7 Error tracking (v2)

**Events.** `$exception` rows in `events`, with `$exception_list` (type, value, stack frames, already resolved to source where possible), `$exception_fingerprint`, `$exception_issue_id`, `$exception_types`, `$exception_values`, `$exception_sources`, `$exception_functions`, `$exception_level`, `$exception_handled`. They come with the v1 copy, so nothing is lost if v2 arrives later.

**The issue id in the event is the one at ingestion.** Merging or splitting issues does not rewrite events. The current mapping is fingerprint to issue:

- Postgres `posthog_errortrackingissuefingerprintv2` (`team_id`, `fingerprint`, `issue_id`, `version`, `first_seen`): the source of truth. The version without `v2` and `posthog_errortrackinggroup` are older.
- ClickHouse `error_tracking_issue_fingerprint_overrides`: Replacing(`version`), ORDER BY (team_id, fingerprint), columns `issue_id`, `is_deleted`: only fingerprints that changed.
- ClickHouse `raw_error_tracking_fingerprint_issue_state`: same key, with name, status, severity, assignee, `first_seen`. A copy of Postgres. `raw_error_tracking_issue_tags`: also a copy.

Resolve as `override(fingerprint) or $exception_issue_id`, the same pattern as persons in 3.5.

**Postgres**: `posthog_errortrackingissue` (uuid, `status`, `name`, `description`, `severity`, resolve columns), `...issueassignment` (user or role), `...release`, `...symbolset`, `...stackframe`, rules (`...assignmentrule`, `...groupingrule`, `...suppressionrule`, `...bypassrule`, `...severityrule`, `...issuetagrule`), `...issuetag`, `...externalreference` (tickets in other tools), `...alert*`, `...settings`, `...spikedetectionconfig`, `...issuesummary`, `...issuechange`. Keep issue ids: they are in URLs and in external tickets. Grouping rules hold compiled code next to the filter: copy only the filter. If our grouping gives other fingerprints than PostHog's, every open issue starts again as a new one, so v2 should keep the old fingerprint when it is given and match new ones through the rules.

**Symbol sets**: `posthog_errortrackingsymbolset` with `ref` (chunk id or URL), `storage_ptr`, `content_hash` (SHA-512 hex), `failure_reason`, `release_id`. The object is in `OBJECT_STORAGE_BUCKET`, key as in `storage_ptr`, prefix `symbolsets/`. A null `storage_ptr` is a failed lookup: skip. In hobby these were written to one server and read from the other for a while (`docs/internal/hobby-minio-removal.md`), so look in both. The bytes are PostHog's own container (crate `posthog-symbol-data`) around the minified source and source map. Needed only to resolve **new** exceptions of releases that were uploaded before cutover. `posthog_errortrackingstackframe` (`raw_id`, `contents`, `resolved`, `context` with source lines) is a cache, but the source lines shown with an old issue are only here. Copy it.

**Method:** Postgres tables by uuid, all in one pass, since they are small. Stack frames by uuid in pages. Objects by the list of `storage_ptr`, compared with `content_hash`. Verify: issues by status, events per issue after the override, number and hash of symbol sets.

Skip `posthog_document_embeddings*` (derived, used for similar issues).

## 8.8 What `check` prints for each product

For each table above that exists: rows, bytes, first and last `timestamp`, newest arrival, team ids, retention, and date on which the oldest partition expires. Then one line per product: *in use* (a row in the last 7 days), *has old data*, or *empty*. **In use without support at the target blocks cutover of that product** and needs an explicit switch to go on.

## 8.9 What sends messages by itself

`migrate copy` brings alerts, subscriptions, destinations and batch exports **switched off**, because the old instance still sends the same. `migration_paused` remembers which of them are on at the source, and each further copy updates it. `migrate cutover --finish` starts those, in one transaction with the end of the migration. A subscription starts with its next date in the future. `verify` warns about any that somebody has switched on before.

| At the source | Here |
| --- | --- |
| `posthog_alertconfiguration`, `posthog_threshold`, `posthog_alertsubscription` | `alerts`, `alert_subscribers`. Kinds of `detector_config` that we do not have stay off |
| `posthog_hogfunction`, `internal_destination` for `$insight_alert_firing` | `alert_destinations`, for webhooks, Discord and Teams |
| `posthog_hogfunction`, `destination` | `destinations`, for `template-webhook`, `-discord`, `-microsoft-teams`, `-email`. `template-slack` posts through an app of the old instance, so it stays off until somebody enters the address of an incoming webhook. All others are a finding with the name of the template. Code is never copied |
| `posthog_subscription` | `subscriptions`, if they go to e-mail |
| `posthog_batchexport`, `posthog_batchexportdestination` | `batch_exports`, for S3 and events. **They stay off after the cutover too**, since the folder and the format have to be looked at |
| `posthog_llmprompt`, `posthog_llmpromptlabel` | `ai_prompts` with all versions, `ai_prompt_labels` |
| `posthog_earlyaccessfeature` | `early_access_features` |
| `posthog_hogfunction`, `internal_destination` for `$error_tracking_issue_...` | `destinations`, like the others |
| `posthog_survey`, `posthog_survey_actions`, `posthog_surveyresponsearchive` | `surveys`, with the actions in the conditions, and `survey_response_archives` |
| `posthog_experiment`, `...holdout`, `...savedmetric`, `...tosavedmetric` | `experiments`, `experiment_holdouts`, `experiment_saved_metrics`, `experiment_saved_metric_links`. Metrics of the older forms are kept and give no result, with a finding |
| `posthog_errortracking...`: `issue`, `issuefingerprintv2`, `issueassignment`, the rules for grouping, suppression and assignment, `release`, `symbolset` | `error_issues`, `error_fingerprints`, `error_rules`, `error_releases`, `error_symbol_sets` with their files. Ids stay. An archived issue is resolved here. The rest is a finding |
