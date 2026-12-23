-- Made by generate.py from the tables of a real PostHog. Do not edit.

CREATE TABLE `adhoc_events_deletion`
(
    `team_id` Int64,
    `uuid` UUID,
    `data_deletion_request_id` Nullable(UUID),
    `created_at` DateTime64(6, 'UTC') DEFAULT now64(),
    `deleted_at` DateTime,
    `is_deleted` UInt8 DEFAULT 0
)
ENGINE = ReplacingMergeTree(deleted_at, is_deleted)
ORDER BY (team_id, uuid);

CREATE TABLE `channel_definition`
(
    `domain` String,
    `kind` String,
    `domain_type` Nullable(String),
    `type_if_paid` Nullable(String),
    `type_if_organic` Nullable(String)
)
ENGINE = MergeTree()
ORDER BY (domain, kind);

CREATE TABLE `cohortpeople`
(
    `person_id` UUID,
    `cohort_id` Int64,
    `team_id` Int64,
    `sign` Int8,
    `version` UInt64
)
ENGINE = CollapsingMergeTree(sign)
ORDER BY (team_id, cohort_id, person_id, version);

CREATE TABLE `groups`
(
    `group_type_index` UInt8,
    `group_key` String,
    `created_at` DateTime64(3),
    `team_id` Int64,
    `group_properties` String,
    `_timestamp` DateTime,
    `_offset` UInt64,
    `is_deleted` Bool
)
ENGINE = ReplacingMergeTree(_timestamp)
ORDER BY (team_id, group_type_index, group_key);

CREATE TABLE `infi_clickhouse_orm_migrations`
(
    `package_name` String,
    `module_name` String,
    `applied` Date DEFAULT '1970-01-01'
)
ENGINE = MergeTree()
PARTITION BY (toYYYYMM(applied))
ORDER BY (package_name, module_name);

CREATE TABLE `ingestion_warnings_v2`
(
    `team_id` Int64,
    `source` LowCardinality(String),
    `type` LowCardinality(String),
    `details` String,
    `timestamp` DateTime64(6, 'UTC'),
    `category` LowCardinality(String) DEFAULT coalesce(nullIf(JSONExtractString(details, 'category'), ''), 'unknown'),
    `severity` LowCardinality(String) DEFAULT coalesce(nullIf(JSONExtractString(details, 'severity'), ''), 'warning'),
    `pipeline_step` LowCardinality(String) DEFAULT coalesce(nullIf(JSONExtractString(details, 'pipelineStep'), ''), 'unknown'),
    `event_uuid` Nullable(UUID) DEFAULT toUUIDOrNull(JSONExtractString(details, 'eventUuid')),
    `distinct_id` Nullable(String) DEFAULT nullIf(JSONExtractString(details, 'distinctId'), ''),
    `group_key` Nullable(String) DEFAULT nullIf(JSONExtractString(details, 'groupKey'), ''),
    `person_id` Nullable(UUID) DEFAULT toUUIDOrNull(JSONExtractString(details, 'personId')),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = MergeTree()
PARTITION BY toYYYYMM(timestamp)
ORDER BY (team_id, type, timestamp);

CREATE TABLE `log_attributes`
(
    `team_id` Int32 CODEC(DoubleDelta, ZSTD(1)),
    `time_bucket` DateTime64(0) CODEC(DoubleDelta, ZSTD(1)),
    `original_expiry_time_bucket` DateTime64(0) CODEC(DoubleDelta, ZSTD(1)),
    `service_name` LowCardinality(String) CODEC(ZSTD(1)),
    `resource_fingerprint` UInt64 DEFAULT 0 CODEC(DoubleDelta, ZSTD(1)),
    `attribute_key` LowCardinality(String) CODEC(ZSTD(1)),
    `attribute_value` String CODEC(ZSTD(1)),
    `attribute_count` SimpleAggregateFunction(sum, UInt64),
    `attribute_type` LowCardinality(String)
)
ENGINE = AggregatingMergeTree()
PARTITION BY toDate(original_expiry_time_bucket)
ORDER BY (team_id, attribute_type, time_bucket, resource_fingerprint, attribute_key, attribute_value);

CREATE TABLE `log_attributes2`
(
    `team_id` Int32,
    `time_bucket` DateTime64(0),
    `service_name` LowCardinality(String),
    `resource_fingerprint` UInt64 DEFAULT 0,
    `attribute_key` LowCardinality(String),
    `attribute_value` String CODEC(ZSTD(5)),
    `attribute_count` SimpleAggregateFunction(sum, UInt64),
    `attribute_type` LowCardinality(String) DEFAULT 'log',
    `original_expiry_time_bucket` DateTime DEFAULT now()
)
ENGINE = AggregatingMergeTree()
PARTITION BY toDate(original_expiry_time_bucket)
ORDER BY (team_id, attribute_type, time_bucket, resource_fingerprint, attribute_key, attribute_value);

CREATE TABLE `log_entries_data`
(
    `team_id` UInt64,
    `log_source` LowCardinality(String),
    `log_source_id` String,
    `instance_id` String,
    `timestamp` DateTime64(6, 'UTC'),
    `level` LowCardinality(String),
    `message` String,
    `_timestamp` DateTime,
    `_offset` UInt64
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toYYYYMMDD(timestamp)
ORDER BY (team_id, log_source, log_source_id, instance_id, timestamp);

CREATE TABLE `logs32`
(
    `time_bucket` DateTime MATERIALIZED toStartOfDay(timestamp) CODEC(DoubleDelta, ZSTD(1)),
    `original_expiry_timestamp` DateTime64(6) CODEC(DoubleDelta, ZSTD(1)),
    `uuid` String CODEC(ZSTD(1)),
    `team_id` Int32 CODEC(ZSTD(1)),
    `trace_id` String CODEC(ZSTD(1)),
    `span_id` String CODEC(ZSTD(1)),
    `trace_flags` Int32 CODEC(ZSTD(1)),
    `timestamp` DateTime64(6) CODEC(DoubleDelta, ZSTD(1)),
    `observed_timestamp` DateTime64(6) CODEC(DoubleDelta, ZSTD(1)),
    `created_at` DateTime64(6) MATERIALIZED now() CODEC(DoubleDelta, ZSTD(1)),
    `body` String CODEC(ZSTD(1)),
    `severity_text` LowCardinality(String) CODEC(ZSTD(1)),
    `severity_number` Int32 CODEC(ZSTD(1)),
    `service_name` LowCardinality(String) CODEC(ZSTD(1)),
    `resource_attributes` Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    `resource_fingerprint` UInt64 MATERIALIZED cityHash64(resource_attributes) CODEC(DoubleDelta, ZSTD(1)),
    `instrumentation_scope` String CODEC(ZSTD(1)),
    `event_name` String CODEC(ZSTD(1)),
    `attributes_map_str` Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    `level` String ALIAS severity_text,
    `mat_body_ipv4_matches` Array(String) ALIAS extractAll(body, '(\\d\\.((25[0-5]|(2[0-4]|1(0, 1)[0-9])(0, 1)[0-9])\\.)(2, 2)([0-9]))'),
    `time_minute` DateTime ALIAS toStartOfMinute(timestamp),
    `attributes` Map(LowCardinality(String), String) ALIAS mapApply((k, v) -> (left(k, -5), v), attributes_map_str),
    `attributes_map_float` Map(LowCardinality(String), Float64) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__float'), toFloat64OrNull(v)), attributes_map_str)) CODEC(ZSTD(1)),
    `attributes_map_datetime` Map(LowCardinality(String), DateTime64(6)) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__datetime'), parseDateTimeBestEffortOrNull(v, 6)), attributes_map_str)) CODEC(ZSTD(1)),
    `_partition` UInt32 CODEC(DoubleDelta, ZSTD(1)),
    `_topic` String,
    `_offset` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `_bytes_uncompressed` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `_bytes_compressed` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `_record_count` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `pattern` String,
    `pattern_version` UInt8
)
ENGINE = MergeTree()
PARTITION BY toDate(original_expiry_timestamp)
PRIMARY KEY (team_id, time_bucket, service_name, resource_fingerprint, severity_text, timestamp)
ORDER BY (team_id, time_bucket, service_name, resource_fingerprint, severity_text, timestamp);

CREATE TABLE `logs34`
(
    `time_bucket` DateTime MATERIALIZED toStartOfDay(timestamp),
    `original_expiry_timestamp` DateTime64(6),
    `uuid` String,
    `team_id` Int32,
    `trace_id` String,
    `span_id` String,
    `trace_flags` Int32,
    `timestamp` DateTime64(6) CODEC(DoubleDelta),
    `observed_timestamp` DateTime64(6),
    `created_at` DateTime64(6) MATERIALIZED now(),
    `body` String,
    `severity_text` LowCardinality(String),
    `severity_number` Int32,
    `service_name` LowCardinality(String),
    `resource_attributes` Map(LowCardinality(String), String),
    `resource_fingerprint` UInt64 MATERIALIZED cityHash64(resource_attributes),
    `instrumentation_scope` String,
    `event_name` String,
    `attributes_map_str` Map(LowCardinality(String), String),
    `level` String ALIAS severity_text,
    `mat_body_ipv4_matches` Array(String) ALIAS extractAll(body, '(\\d\\.((25[0-5]|(2[0-4]|1(0, 1)[0-9])(0, 1)[0-9])\\.)(2, 2)([0-9]))'),
    `time_minute` DateTime ALIAS toStartOfMinute(timestamp),
    `attributes` Map(LowCardinality(String), String) ALIAS mapApply((k, v) -> (left(k, -5), v), attributes_map_str),
    `attributes_map_float` Map(LowCardinality(String), Float64) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__float'), toFloat64OrNull(v)), attributes_map_str)),
    `attributes_map_datetime` Map(LowCardinality(String), DateTime64(6)) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__datetime'), parseDateTimeBestEffortOrNull(v, 6)), attributes_map_str)),
    `_partition` UInt32,
    `_topic` String,
    `_offset` UInt64,
    `_bytes_uncompressed` UInt64,
    `_bytes_compressed` UInt64,
    `_record_count` UInt64,
    `pattern` String,
    `pattern_version` UInt8,
    `internal_source` LowCardinality(String) DEFAULT '',
    `auth_type` LowCardinality(String) DEFAULT '',
    `_source_topic` String,
    `_source_partition` UInt32
)
ENGINE = MergeTree()
PARTITION BY toDate(original_expiry_timestamp)
PRIMARY KEY (team_id, time_bucket, service_name, resource_fingerprint, severity_text, timestamp)
ORDER BY (team_id, time_bucket, service_name, resource_fingerprint, severity_text, timestamp);

CREATE TABLE `metric_attributes`
(
    `team_id` Int32,
    `time_bucket` DateTime64(0),
    `service_name` LowCardinality(String),
    `resource_fingerprint` UInt64 DEFAULT 0,
    `attribute_key` LowCardinality(String),
    `attribute_value` String,
    `attribute_count` SimpleAggregateFunction(sum, UInt64),
    `attribute_type` LowCardinality(String)
)
ENGINE = AggregatingMergeTree()
PARTITION BY toDate(time_bucket)
ORDER BY (team_id, attribute_type, time_bucket, resource_fingerprint, attribute_key, attribute_value);

CREATE TABLE `metric_samples1`
(
    `team_id` Int32,
    `metric_name` LowCardinality(String),
    `series_fingerprint` UInt64 CODEC(DoubleDelta),
    `timestamp` DateTime64(6) CODEC(DoubleDelta),
    `value` Float64 CODEC(Gorilla(8)),
    `count` UInt64 DEFAULT 1,
    `histogram_bounds` Array(Float64),
    `histogram_counts` Array(UInt64),
    `trace_id` String,
    `span_id` String,
    `trace_flags` Int32
)
ENGINE = MergeTree()
PARTITION BY toDate(timestamp)
ORDER BY (team_id, metric_name, series_fingerprint, timestamp);

CREATE TABLE `metrics1`
(
    `time_bucket` DateTime MATERIALIZED toStartOfDay(timestamp),
    `uuid` String,
    `team_id` Int32,
    `trace_id` String,
    `span_id` String,
    `trace_flags` Int32,
    `timestamp` DateTime64(6),
    `observed_timestamp` DateTime64(6),
    `created_at` DateTime64(6) MATERIALIZED now(),
    `service_name` LowCardinality(String),
    `metric_name` LowCardinality(String),
    `metric_type` LowCardinality(String),
    `value` Float64 CODEC(Gorilla(8)),
    `count` UInt64 DEFAULT 1 CODEC(T64),
    `histogram_bounds` Array(Float64),
    `histogram_counts` Array(UInt64),
    `unit` LowCardinality(String),
    `aggregation_temporality` LowCardinality(String),
    `is_monotonic` Bool DEFAULT false,
    `resource_attributes` Map(LowCardinality(String), String),
    `resource_fingerprint` UInt64 MATERIALIZED cityHash64(resource_attributes),
    `instrumentation_scope` String,
    `attributes_map_str` Map(LowCardinality(String), String),
    `attributes_map_float` Map(LowCardinality(String), Float64),
    `time_minute` DateTime ALIAS toStartOfMinute(timestamp),
    `attributes` Map(String, String) ALIAS mapApply((k, v) -> (left(k, -5), v), attributes_map_str)
)
ENGINE = MergeTree()
PARTITION BY toDate(timestamp)
PRIMARY KEY (team_id, time_bucket, service_name, metric_name, resource_fingerprint, timestamp)
ORDER BY (team_id, time_bucket, service_name, metric_name, resource_fingerprint, timestamp);

CREATE TABLE `metrics4_samples`
(
    `team_id` Int32,
    `metric_name` LowCardinality(String),
    `time_bucket` DateTime,
    `series_fingerprint` UInt64 CODEC(Delta(8), Default),
    `original_expiry_date` Date32,
    `resource_fingerprint` SimpleAggregateFunction(any, UInt64),
    `service_name` SimpleAggregateFunction(any, LowCardinality(String)),
    `metric_type` SimpleAggregateFunction(any, LowCardinality(String)),
    `unit` SimpleAggregateFunction(any, LowCardinality(String)),
    `aggregation_temporality` SimpleAggregateFunction(any, LowCardinality(String)),
    `is_monotonic` SimpleAggregateFunction(max, UInt8),
    `has_labels` SimpleAggregateFunction(max, UInt8),
    `instrumentation_scope` SimpleAggregateFunction(any, String),
    `histogram_bounds` SimpleAggregateFunction(anyLast, Array(Float64)),
    `histogram_bounds_hash` UInt64,
    `_topic` SimpleAggregateFunction(any, LowCardinality(String)),
    `timestamp_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(DateTime64(6))) CODEC(Delta(8), Default),
    `observed_timestamp_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(DateTime64(6))) CODEC(DoubleDelta, Default),
    `value_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(Float64)) CODEC(Gorilla(8), Default),
    `count_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(UInt64)) CODEC(T64, Default),
    `histogram_counts_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(Array(UInt64))) CODEC(T64, Default),
    `trace_id_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(String)),
    `span_id_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(String)),
    `trace_flags_arr` SimpleAggregateFunction(groupArrayArray(10000), Array(Int32)),
    `timestamp_min` DateTime64(6) ALIAS arrayMin(timestamp_arr),
    `timestamp_max` DateTime64(6) ALIAS arrayMax(timestamp_arr)
)
ENGINE = AggregatingMergeTree()
PARTITION BY original_expiry_date
PRIMARY KEY (team_id, metric_name, time_bucket, series_fingerprint)
ORDER BY (team_id, metric_name, time_bucket, series_fingerprint, histogram_bounds_hash);

CREATE TABLE `person`
(
    `id` UUID,
    `created_at` DateTime64(3),
    `team_id` Int64,
    `properties` String,
    `is_identified` Int8,
    `is_deleted` Int8,
    `version` UInt64,
    `last_seen_at` Nullable(DateTime64(3)),
    `_timestamp` DateTime,
    `_offset` UInt64
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, id);

CREATE TABLE `person_distinct_id`
(
    `distinct_id` String COMMENT 'skip_0003_fill_person_distinct_id2',
    `person_id` UUID,
    `team_id` Int64,
    `_sign` Int8 DEFAULT 1,
    `is_deleted` Int8 ALIAS if(_sign = -1, 1, 0),
    `_timestamp` DateTime,
    `_offset` UInt64
)
ENGINE = CollapsingMergeTree(_sign)
ORDER BY (team_id, distinct_id, person_id);

CREATE TABLE `person_distinct_id2`
(
    `team_id` Int64,
    `distinct_id` String,
    `person_id` UUID,
    `is_deleted` Int8,
    `version` Int64,
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, distinct_id);

CREATE TABLE `person_distinct_id_overrides`
(
    `team_id` Int64,
    `distinct_id` String,
    `person_id` UUID,
    `is_deleted` Int8,
    `version` Int64,
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, distinct_id);

CREATE TABLE `person_group_membership_config`
(
    `team_id` Int64,
    `group_type_index` UInt8,
    `enabled` UInt8,
    `version` UInt64
)
ENGINE = ReplacingMergeTree(version)
ORDER BY team_id;

CREATE TABLE `person_overrides`
(
    `team_id` Int32,
    `old_person_id` UUID,
    `override_person_id` UUID,
    `merged_at` DateTime64(6, 'UTC'),
    `oldest_event` DateTime64(6, 'UTC'),
    `created_at` DateTime64(6, 'UTC') DEFAULT now(),
    `version` Int32
)
ENGINE = ReplacingMergeTree(version)
PARTITION BY toYYYYMM(oldest_event)
ORDER BY (team_id, old_person_id);

CREATE TABLE `person_static_cohort`
(
    `id` UUID,
    `person_id` UUID,
    `cohort_id` Int64,
    `team_id` Int64,
    `_timestamp` DateTime,
    `_offset` UInt64
)
ENGINE = ReplacingMergeTree(_timestamp)
ORDER BY (team_id, cohort_id, person_id, id);

CREATE TABLE `property_definitions`
(
    `team_id` UInt32,
    `project_id` Nullable(UInt32),
    `name` String,
    `property_type` Nullable(String),
    `event` Nullable(String),
    `group_type_index` Nullable(UInt8),
    `type` UInt8 DEFAULT 1,
    `last_seen_at` DateTime,
    `version` UInt64 MATERIALIZED (bitShiftLeft(toUInt64(NOT isNull(property_type)), 48) + toUInt64(toUnixTimestamp(last_seen_at)))
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, type, coalesce(event, ''), name, coalesce(group_type_index, 255));

CREATE TABLE `property_values`
(
    `team_id` Int64 CODEC(DoubleDelta, ZSTD(1)),
    `property_type` LowCardinality(String),
    `property_key` LowCardinality(String),
    `property_value` String,
    `property_count` SimpleAggregateFunction(sum, UInt64),
    `last_seen` SimpleAggregateFunction(max, DateTime) DEFAULT now()
)
ENGINE = AggregatingMergeTree()
ORDER BY (team_id, property_type, property_key, property_value);

CREATE TABLE `sharded_ai_events`
(
    `uuid` UUID,
    `event` LowCardinality(String),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `person_id` UUID,
    `properties` String,
    `retention_days` Int16 DEFAULT 30,
    `drop_date` Date MATERIALIZED toDate(timestamp) + toIntervalDay(retention_days),
    `trace_id` String,
    `session_id` Nullable(String),
    `parent_id` Nullable(String),
    `span_id` Nullable(String),
    `span_type` LowCardinality(Nullable(String)),
    `generation_id` Nullable(String),
    `experiment_id` Nullable(String),
    `span_name` Nullable(String),
    `trace_name` Nullable(String),
    `prompt_name` Nullable(String),
    `model` LowCardinality(Nullable(String)),
    `provider` LowCardinality(Nullable(String)),
    `framework` LowCardinality(Nullable(String)),
    `total_tokens` Nullable(Int64),
    `input_tokens` Nullable(Int64),
    `output_tokens` Nullable(Int64),
    `text_input_tokens` Nullable(Int64),
    `text_output_tokens` Nullable(Int64),
    `image_input_tokens` Nullable(Int64),
    `image_output_tokens` Nullable(Int64),
    `audio_input_tokens` Nullable(Int64),
    `audio_output_tokens` Nullable(Int64),
    `video_input_tokens` Nullable(Int64),
    `video_output_tokens` Nullable(Int64),
    `reasoning_tokens` Nullable(Int64),
    `cache_read_input_tokens` Nullable(Int64),
    `cache_creation_input_tokens` Nullable(Int64),
    `web_search_count` Nullable(Int64),
    `input_cost_usd` Nullable(Float64),
    `output_cost_usd` Nullable(Float64),
    `total_cost_usd` Nullable(Float64),
    `request_cost_usd` Nullable(Float64),
    `web_search_cost_usd` Nullable(Float64),
    `audio_cost_usd` Nullable(Float64),
    `image_cost_usd` Nullable(Float64),
    `video_cost_usd` Nullable(Float64),
    `latency` Nullable(Float64),
    `time_to_first_token` Nullable(Float64),
    `is_error` UInt8,
    `error` Nullable(String),
    `error_type` LowCardinality(Nullable(String)),
    `error_normalized` Nullable(String),
    `input` Nullable(String),
    `output` Nullable(String),
    `output_choices` Nullable(String),
    `input_state` Nullable(String),
    `output_state` Nullable(String),
    `tools` Nullable(String),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toYYYYMM(drop_date)
ORDER BY (team_id, trace_id, timestamp, uuid);

CREATE TABLE `sharded_app_metrics`
(
    `team_id` Int64,
    `timestamp` DateTime64(6, 'UTC'),
    `plugin_config_id` Int64,
    `category` LowCardinality(String),
    `job_id` String,
    `successes` SimpleAggregateFunction(sum, Int64),
    `successes_on_retry` SimpleAggregateFunction(sum, Int64),
    `failures` SimpleAggregateFunction(sum, Int64),
    `error_uuid` UUID,
    `error_type` String,
    `error_details` String CODEC(ZSTD(3)),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = AggregatingMergeTree()
PARTITION BY toYYYYMM(timestamp)
ORDER BY (team_id, plugin_config_id, job_id, category, toStartOfHour(timestamp), error_type, error_uuid);

CREATE TABLE `sharded_app_metrics2`
(
    `team_id` Int64,
    `timestamp` DateTime64(6, 'UTC'),
    `app_source` LowCardinality(String),
    `app_source_id` String,
    `instance_id` String,
    `metric_kind` LowCardinality(String),
    `metric_name` LowCardinality(String),
    `count` SimpleAggregateFunction(sum, Int64),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = AggregatingMergeTree()
PARTITION BY toYYYYMM(timestamp)
ORDER BY (team_id, app_source, app_source_id, instance_id, toStartOfHour(timestamp), metric_kind, metric_name);

CREATE TABLE `sharded_events`
(
    `uuid` UUID,
    `event` String,
    `properties` String CODEC(ZSTD(3)),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `elements_chain` String,
    `created_at` DateTime64(6, 'UTC'),
    `person_id` UUID,
    `person_created_at` DateTime64(3),
    `person_properties` String CODEC(ZSTD(3)),
    `group0_properties` String CODEC(ZSTD(3)),
    `group1_properties` String CODEC(ZSTD(3)),
    `group2_properties` String CODEC(ZSTD(3)),
    `group3_properties` String CODEC(ZSTD(3)),
    `group4_properties` String CODEC(ZSTD(3)),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `historical_migration` Bool,
    `dmat_string_0` Nullable(String),
    `dmat_string_1` Nullable(String),
    `dmat_string_2` Nullable(String),
    `dmat_string_3` Nullable(String),
    `dmat_string_4` Nullable(String),
    `dmat_string_5` Nullable(String),
    `dmat_string_6` Nullable(String),
    `dmat_string_7` Nullable(String),
    `dmat_string_8` Nullable(String),
    `dmat_string_9` Nullable(String),
    `$group_0` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$group_0'), '^"|"$', '') COMMENT 'column_materializer::$group_0',
    `$group_1` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$group_1'), '^"|"$', '') COMMENT 'column_materializer::$group_1',
    `$group_2` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$group_2'), '^"|"$', '') COMMENT 'column_materializer::$group_2',
    `$group_3` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$group_3'), '^"|"$', '') COMMENT 'column_materializer::$group_3',
    `$group_4` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$group_4'), '^"|"$', '') COMMENT 'column_materializer::$group_4',
    `$window_id` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$window_id'), '^"|"$', '') COMMENT 'column_materializer::$window_id',
    `$session_id` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$session_id'), '^"|"$', '') COMMENT 'column_materializer::$session_id',
    `$session_id_uuid` Nullable(UInt128) MATERIALIZED toUInt128(JSONExtract(properties, '$session_id', 'Nullable(UUID)')),
    `elements_chain_href` String MATERIALIZED extract(elements_chain, '(?::|")href="(.*?)"'),
    `elements_chain_texts` Array(String) MATERIALIZED arrayDistinct(extractAll(elements_chain, '(?::|")text="(.*?)"')),
    `elements_chain_elements` Array(Enum8('a' = 1, 'button' = 2, 'form' = 3, 'input' = 4, 'select' = 5, 'textarea' = 6, 'label' = 7)) MATERIALIZED arrayDistinct(extractAll(elements_chain, '(?:^|;)(a|button|form|input|select|textarea|label)(?:\\.|$|:)')),
    `properties_group_custom` Map(String, String) MATERIALIZED mapSort(mapFilter((key, _) -> ((key NOT LIKE '$%') AND (key NOT IN ('token', 'distinct_id', 'utm_source', 'utm_medium', 'utm_campaign', 'utm_content', 'utm_term', 'gclid', 'gad_source', 'gclsrc', 'dclid', 'gbraid', 'wbraid', 'fbclid', 'msclkid', 'twclid', 'li_fat_id', 'mc_cid', 'igshid', 'ttclid', 'rdt_cid', 'epik', 'qclid', 'sccid', 'irclid', '_kx'))), CAST(JSONExtractKeysAndValues(properties, 'String'), 'Map(String, String)'))) CODEC(ZSTD(1)),
    `properties_group_ai` Map(String, String) MATERIALIZED mapSort(mapFilter((key, _) -> ((key LIKE '$ai_%') AND (key NOT IN ('$ai_input', '$ai_input_state', '$ai_output', '$ai_output_choices', '$ai_output_state', '$ai_tools'))), CAST(JSONExtractKeysAndValues(properties, 'String'), 'Map(String, String)'))) CODEC(ZSTD(1)),
    `properties_group_feature_flags` Map(String, String) MATERIALIZED mapSort(mapFilter((key, _) -> (key LIKE '$feature/%'), CAST(JSONExtractKeysAndValues(properties, 'String'), 'Map(String, String)'))) CODEC(ZSTD(1)),
    `person_properties_map_custom` Map(String, String) MATERIALIZED mapSort(mapFilter((key, _) -> (key NOT LIKE '$%'), CAST(JSONExtractKeysAndValues(person_properties, 'String'), 'Map(String, String)'))) CODEC(ZSTD(1)),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `inserted_at` Nullable(DateTime64(6, 'UTC')) DEFAULT now64(),
    `consumer_breadcrumbs` Array(String),
    `elements_chain_ids` Array(String) MATERIALIZED arrayDistinct(extractAll(elements_chain, '(?::|")attr_id="(.*?)"')),
    `is_deleted` Bool,
    `properties_map_ephemeral` Map(String, String) EPHEMERAL CAST(JSONExtractKeysAndValues(properties, 'String'), 'Map(String, String)'),
    `person_properties_map_ephemeral` Map(String, String) EPHEMERAL CAST(JSONExtractKeysAndValues(person_properties, 'String'), 'Map(String, String)'),
    `mat_$ai_trace_id` Nullable(String) MATERIALIZED JSONExtract(properties, '$ai_trace_id', 'Nullable(String)'),
    `mat_$ai_session_id` Nullable(String) MATERIALIZED JSONExtract(properties, '$ai_session_id', 'Nullable(String)'),
    `mat_$ai_is_error` Nullable(String) MATERIALIZED JSONExtract(properties, '$ai_is_error', 'Nullable(String)'),
    `mat_$ai_prompt_name` Nullable(String) MATERIALIZED JSONExtract(properties, '$ai_prompt_name', 'Nullable(String)'),
    `mat_$ai_experiment_id` Nullable(String) DEFAULT JSONExtract(properties, '$ai_experiment_id', 'Nullable(String)')
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toYYYYMM(timestamp)
ORDER BY (team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid))
SAMPLE BY cityHash64(distinct_id);

CREATE TABLE `sharded_events_json`
(
    `uuid` UUID,
    `event` String,
    `properties` JSON(`$browser` LowCardinality(String), `$browser_language` LowCardinality(String), `$browser_version` LowCardinality(String), `$config_defaults` LowCardinality(String), `$current_url` String, `$device_type` LowCardinality(String), `$feature_flags` Map(LowCardinality(String), LowCardinality(String)), `$geoip_city_name` LowCardinality(String), `$geoip_continent_code` LowCardinality(String), `$geoip_continent_name` LowCardinality(String), `$geoip_country_code` LowCardinality(String), `$geoip_country_name` LowCardinality(String), `$geoip_subdivision_1_name` LowCardinality(String), `$geoip_time_zone` LowCardinality(String), `$group_0` String, `$group_1` String, `$group_2` String, `$group_3` String, `$group_4` String, `$host` String, `$lib` LowCardinality(String), `$lib_version` LowCardinality(String), `$os` LowCardinality(String), `$os_version` LowCardinality(String), `$pathname` String, `$session_id` String, `$timezone` LowCardinality(String), `$window_id` String),
    `temporary_properties` JSON(max_dynamic_paths = 32) TTL toDateTime(inserted_at) + toIntervalDay(60),
    `properties_null_keys` Array(LowCardinality(String)),
    `temporary_properties_null_keys` Array(LowCardinality(String)) TTL toDateTime(inserted_at) + toIntervalDay(60),
    `timestamp` DateTime64(6, 'UTC') CODEC(GCD, Default),
    `team_id` Int64,
    `distinct_id` String,
    `created_at` DateTime64(6, 'UTC') DEFAULT now() CODEC(GCD, Default),
    `_timestamp` DateTime CODEC(T64, Default),
    `_offset` UInt64 CODEC(T64, Default),
    `elements_chain` String,
    `person_id` UUID,
    `person_properties` JSON(max_dynamic_paths = 256, `$browser` LowCardinality(String), `$browser_language` LowCardinality(String), `$browser_version` LowCardinality(String), `$device_type` LowCardinality(String), `$geoip_city_name` LowCardinality(String), `$geoip_continent_code` LowCardinality(String), `$geoip_continent_name` LowCardinality(String), `$geoip_country_code` LowCardinality(String), `$geoip_country_name` LowCardinality(String), `$geoip_subdivision_1_name` LowCardinality(String), `$geoip_time_zone` LowCardinality(String), `$initial_browser` LowCardinality(String), `$initial_browser_language` LowCardinality(String), `$initial_browser_version` LowCardinality(String), `$initial_device_type` LowCardinality(String), `$initial_geoip_city_name` LowCardinality(String), `$initial_geoip_continent_code` LowCardinality(String), `$initial_geoip_continent_name` LowCardinality(String), `$initial_geoip_country_code` LowCardinality(String), `$initial_geoip_country_name` LowCardinality(String), `$initial_geoip_subdivision_1_name` LowCardinality(String), `$initial_geoip_time_zone` LowCardinality(String), `$initial_os` LowCardinality(String), `$initial_os_version` LowCardinality(String), `$os` LowCardinality(String), `$os_version` LowCardinality(String)),
    `person_properties_null_keys` Array(LowCardinality(String)),
    `group0_properties` String,
    `group1_properties` String,
    `group2_properties` String,
    `group3_properties` String,
    `group4_properties` String,
    `person_created_at` DateTime64(3) CODEC(GCD, Default),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `inserted_at` DateTime64(6, 'UTC') DEFAULT now64() CODEC(GCD, Default),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `consumer_breadcrumbs` Array(String),
    `historical_migration` Bool,
    `total_event_size` UInt32 CODEC(T64, Default),
    `captured_at` DateTime64(6, 'UTC') DEFAULT now() CODEC(GCD, Default),
    `_partition` UInt64 CODEC(T64, Default),
    `elements_chain_href` String MATERIALIZED extract(elements_chain, '(?::|")href="(.*?)"'),
    `elements_chain_texts` Array(String) MATERIALIZED arrayDistinct(extractAll(elements_chain, '(?::|")text="(.*?)"')),
    `elements_chain_ids` Array(String) MATERIALIZED arrayDistinct(extractAll(elements_chain, '(?::|")attr_id="(.*?)"')),
    `elements_chain_elements` Array(Enum8('a' = 1, 'button' = 2, 'form' = 3, 'input' = 4, 'select' = 5, 'textarea' = 6, 'label' = 7)) MATERIALIZED arrayDistinct(extractAll(elements_chain, '(?:^|;)(a|button|form|input|select|textarea|label)(?:\\.|$|:)'))
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY clamp(toYYYYMM(timestamp), 202001, 203512)
PRIMARY KEY (team_id, toDate(timestamp), event, cityHash64(distinct_id))
ORDER BY (team_id, toDate(timestamp), event, cityHash64(distinct_id), timestamp, uuid)
SAMPLE BY cityHash64(distinct_id);

CREATE TABLE `sharded_events_json_recent`
(
    `uuid` UUID,
    `event` String,
    `properties` String,
    `temporary_properties` String,
    `properties_null_keys` Array(LowCardinality(String)),
    `temporary_properties_null_keys` Array(LowCardinality(String)),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `created_at` DateTime64(6, 'UTC') DEFAULT now(),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `elements_chain` String,
    `person_id` UUID,
    `person_properties` String,
    `person_properties_null_keys` Array(LowCardinality(String)),
    `group0_properties` String,
    `group1_properties` String,
    `group2_properties` String,
    `group3_properties` String,
    `group4_properties` String,
    `person_created_at` DateTime64(3),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `inserted_at` DateTime64(6, 'UTC') DEFAULT now64(),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `consumer_breadcrumbs` Array(String),
    `historical_migration` Bool,
    `total_event_size` UInt32,
    `captured_at` DateTime64(6, 'UTC') DEFAULT now(),
    `_partition` UInt64
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toStartOfDay(inserted_at)
ORDER BY (team_id, toStartOfHour(inserted_at), event, cityHash64(distinct_id), cityHash64(uuid));

CREATE TABLE `sharded_events_recent`
(
    `uuid` UUID,
    `event` String,
    `properties` String CODEC(ZSTD(3)),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `elements_chain` String,
    `created_at` DateTime64(6, 'UTC'),
    `person_id` UUID,
    `person_created_at` DateTime64(3),
    `person_properties` String CODEC(ZSTD(3)),
    `group0_properties` String CODEC(ZSTD(3)),
    `group1_properties` String CODEC(ZSTD(3)),
    `group2_properties` String CODEC(ZSTD(3)),
    `group3_properties` String CODEC(ZSTD(3)),
    `group4_properties` String CODEC(ZSTD(3)),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `historical_migration` Bool,
    `_timestamp` DateTime,
    `_offset` UInt64,
    `inserted_at` DateTime64(6, 'UTC') DEFAULT now64()
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toStartOfDay(inserted_at)
ORDER BY (team_id, toStartOfHour(inserted_at), event, cityHash64(distinct_id), cityHash64(uuid));

CREATE TABLE `sharded_heatmaps`
(
    `session_id` String,
    `team_id` Int64,
    `distinct_id` String,
    `timestamp` DateTime64(6, 'UTC'),
    `x` Int16,
    `y` Int16,
    `scale_factor` Int16,
    `viewport_width` Int16,
    `viewport_height` Int16,
    `pointer_target_fixed` Bool,
    `current_url` String,
    `type` LowCardinality(String),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = MergeTree()
PARTITION BY toYYYYMM(timestamp)
ORDER BY (type, team_id, toDate(timestamp), current_url, viewport_width);

CREATE TABLE `sharded_ingestion_warnings`
(
    `team_id` Int64,
    `source` LowCardinality(String),
    `type` String,
    `details` String CODEC(ZSTD(3)),
    `timestamp` DateTime64(6, 'UTC'),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = MergeTree()
PARTITION BY toYYYYMMDD(timestamp)
ORDER BY (team_id, toHour(timestamp), type, source, timestamp);

CREATE TABLE `sharded_log_entries`
(
    `team_id` UInt64,
    `log_source` LowCardinality(String),
    `log_source_id` String,
    `instance_id` String,
    `timestamp` DateTime64(6, 'UTC'),
    `level` LowCardinality(String),
    `message` String,
    `_timestamp` DateTime,
    `_offset` UInt64
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toYYYYMMDD(timestamp)
ORDER BY (team_id, log_source, log_source_id, instance_id, timestamp);

CREATE TABLE `sharded_person_group_membership`
(
    `team_id` Int64,
    `group_type_index` UInt8,
    `group_key` String,
    `distinct_id` String,
    `first_seen` SimpleAggregateFunction(min, DateTime64(6, 'UTC')),
    `last_seen` SimpleAggregateFunction(max, DateTime64(6, 'UTC'))
)
ENGINE = AggregatingMergeTree()
ORDER BY (team_id, group_type_index, group_key, distinct_id);

CREATE TABLE `sharded_precalculated_events`
(
    `team_id` Int64,
    `date` Date,
    `distinct_id` String,
    `person_id` UUID,
    `condition` String,
    `uuid` UUID,
    `source` String,
    `_timestamp` DateTime64(6),
    `_partition` UInt64,
    `_offset` UInt64
)
ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toYYYYMM(date)
ORDER BY (team_id, condition, date, distinct_id, uuid);

CREATE TABLE `sharded_precalculated_person_properties`
(
    `team_id` Int64,
    `distinct_id` String,
    `person_id` UUID,
    `condition` String,
    `matches` Bool,
    `source` String,
    `_timestamp` DateTime64(6),
    `_offset` UInt64
)
ENGINE = ReplacingMergeTree(_timestamp)
ORDER BY (team_id, condition, distinct_id);

CREATE TABLE `sharded_session_replay_events`
(
    `session_id` String,
    `team_id` Int64,
    `distinct_id` String,
    `min_first_timestamp` SimpleAggregateFunction(min, DateTime64(6, 'UTC')),
    `max_last_timestamp` SimpleAggregateFunction(max, DateTime64(6, 'UTC')),
    `block_first_timestamps` SimpleAggregateFunction(groupArrayArray, Array(DateTime64(6, 'UTC'))),
    `block_last_timestamps` SimpleAggregateFunction(groupArrayArray, Array(DateTime64(6, 'UTC'))),
    `block_urls` SimpleAggregateFunction(groupArrayArray, Array(String)),
    `first_url` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `all_urls` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `click_count` SimpleAggregateFunction(sum, Int64),
    `keypress_count` SimpleAggregateFunction(sum, Int64),
    `mouse_activity_count` SimpleAggregateFunction(sum, Int64),
    `active_milliseconds` SimpleAggregateFunction(sum, Int64),
    `console_log_count` SimpleAggregateFunction(sum, Int64),
    `console_warn_count` SimpleAggregateFunction(sum, Int64),
    `console_error_count` SimpleAggregateFunction(sum, Int64),
    `size` SimpleAggregateFunction(sum, Int64),
    `message_count` SimpleAggregateFunction(sum, Int64),
    `event_count` SimpleAggregateFunction(sum, Int64),
    `snapshot_source` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `snapshot_library` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `snapshot_mode_v2` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `_timestamp` SimpleAggregateFunction(max, DateTime),
    `is_deleted` SimpleAggregateFunction(max, UInt8) DEFAULT 0,
    `ai_tags_fixed` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `ai_tags_freeform` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `ai_highlighted` SimpleAggregateFunction(max, UInt8) DEFAULT 0,
    `retention_period_days` SimpleAggregateFunction(max, Nullable(Int64))
)
ENGINE = AggregatingMergeTree()
PARTITION BY toYYYYMM(min_first_timestamp)
ORDER BY (toDate(min_first_timestamp), team_id, session_id);

CREATE TABLE `sharded_sessions`
(
    `session_id` String,
    `team_id` Int64,
    `distinct_id` SimpleAggregateFunction(any, String),
    `min_timestamp` SimpleAggregateFunction(min, DateTime64(6, 'UTC')),
    `max_timestamp` SimpleAggregateFunction(max, DateTime64(6, 'UTC')),
    `urls` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `entry_url` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `exit_url` AggregateFunction(argMax, String, DateTime64(6, 'UTC')),
    `initial_referring_domain` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_source` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_campaign` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_medium` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_term` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_content` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gad_source` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gclsrc` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_dclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gbraid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_wbraid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_fbclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_msclkid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_twclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_li_fat_id` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_mc_cid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_igshid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_ttclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_epik` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_qclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_sccid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `event_count_map` SimpleAggregateFunction(sumMap, Map(String, Int64)),
    `pageview_count` SimpleAggregateFunction(sum, Int64),
    `autocapture_count` SimpleAggregateFunction(sum, Int64)
)
ENGINE = AggregatingMergeTree()
PARTITION BY toYYYYMM(min_timestamp)
ORDER BY (toStartOfDay(min_timestamp), team_id, session_id);

CREATE TABLE `trace_attributes`
(
    `team_id` Int32,
    `original_expiry_time_bucket` DateTime64(0),
    `time_bucket` DateTime64(0),
    `service_name` LowCardinality(String),
    `resource_fingerprint` UInt64 DEFAULT 0,
    `attribute_key` LowCardinality(String),
    `attribute_value` String,
    `attribute_type` LowCardinality(String),
    `attribute_count` SimpleAggregateFunction(sum, UInt64)
)
ENGINE = MergeTree()
PARTITION BY toDate(original_expiry_time_bucket)
ORDER BY (team_id, attribute_type, time_bucket, resource_fingerprint, attribute_key, attribute_value);

CREATE TABLE `trace_spans`
(
    `time_bucket` DateTime MATERIALIZED toStartOfInterval(timestamp, toIntervalHour(4)),
    `original_expiry_timestamp` DateTime64(6),
    `uuid` String,
    `team_id` Int32,
    `trace_id` String,
    `span_id` String,
    `parent_span_id` String,
    `is_root_span` Bool MATERIALIZED replaceAll(trimRight(parent_span_id, '='), 'A', '') = '',
    `trace_state` String,
    `name` LowCardinality(String),
    `kind` Int8,
    `flags` UInt32,
    `timestamp` DateTime64(6),
    `end_time` DateTime64(6),
    `observed_timestamp` DateTime64(6),
    `created_at` DateTime64(6) MATERIALIZED now(),
    `duration_nano` UInt64 MATERIALIZED toUInt64(dateDiff('microsecond', timestamp, end_time)) * 1000,
    `status_code` Int16,
    `service_name` LowCardinality(String),
    `resource_attributes` Map(LowCardinality(String), String),
    `resource_fingerprint` UInt64 MATERIALIZED cityHash64(resource_attributes),
    `instrumentation_scope` String,
    `attributes_map_str` Map(LowCardinality(String), String),
    `attributes` Map(LowCardinality(String), String) ALIAS mapApply((k, v) -> (left(k, -5), v), attributes_map_str),
    `attributes_map_float` Map(LowCardinality(String), Float64) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__float'), toFloat64OrNull(v)), attributes_map_str)),
    `attributes_map_datetime` Map(LowCardinality(String), DateTime64(6)) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__datetime'), parseDateTimeBestEffortOrNull(v, 6)), attributes_map_str)),
    `dropped_attributes_count` UInt32,
    `dropped_events_count` UInt32,
    `dropped_links_count` UInt32,
    `events` Array(String),
    `links` Array(String),
    `_partition` UInt32,
    `_topic` String,
    `_offset` UInt64,
    `_bytes_uncompressed` UInt64,
    `_bytes_compressed` UInt64,
    `_record_count` UInt64
)
ENGINE = MergeTree()
PARTITION BY toDate(original_expiry_timestamp)
PRIMARY KEY (team_id, time_bucket, service_name, resource_fingerprint, status_code, name, timestamp)
ORDER BY (team_id, time_bucket, service_name, resource_fingerprint, status_code, name, timestamp);

CREATE TABLE `ai_events`
(
    `uuid` UUID,
    `event` LowCardinality(String),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `person_id` UUID,
    `properties` String,
    `retention_days` Int16 DEFAULT 30,
    `drop_date` Date MATERIALIZED toDate(timestamp) + toIntervalDay(retention_days),
    `trace_id` String,
    `session_id` Nullable(String),
    `parent_id` Nullable(String),
    `span_id` Nullable(String),
    `span_type` LowCardinality(Nullable(String)),
    `generation_id` Nullable(String),
    `experiment_id` Nullable(String),
    `span_name` Nullable(String),
    `trace_name` Nullable(String),
    `prompt_name` Nullable(String),
    `model` LowCardinality(Nullable(String)),
    `provider` LowCardinality(Nullable(String)),
    `framework` LowCardinality(Nullable(String)),
    `total_tokens` Nullable(Int64),
    `input_tokens` Nullable(Int64),
    `output_tokens` Nullable(Int64),
    `text_input_tokens` Nullable(Int64),
    `text_output_tokens` Nullable(Int64),
    `image_input_tokens` Nullable(Int64),
    `image_output_tokens` Nullable(Int64),
    `audio_input_tokens` Nullable(Int64),
    `audio_output_tokens` Nullable(Int64),
    `video_input_tokens` Nullable(Int64),
    `video_output_tokens` Nullable(Int64),
    `reasoning_tokens` Nullable(Int64),
    `cache_read_input_tokens` Nullable(Int64),
    `cache_creation_input_tokens` Nullable(Int64),
    `web_search_count` Nullable(Int64),
    `input_cost_usd` Nullable(Float64),
    `output_cost_usd` Nullable(Float64),
    `total_cost_usd` Nullable(Float64),
    `request_cost_usd` Nullable(Float64),
    `web_search_cost_usd` Nullable(Float64),
    `audio_cost_usd` Nullable(Float64),
    `image_cost_usd` Nullable(Float64),
    `video_cost_usd` Nullable(Float64),
    `latency` Nullable(Float64),
    `time_to_first_token` Nullable(Float64),
    `is_error` UInt8,
    `error` Nullable(String),
    `error_type` LowCardinality(Nullable(String)),
    `error_normalized` Nullable(String),
    `input` Nullable(String),
    `output` Nullable(String),
    `output_choices` Nullable(String),
    `input_state` Nullable(String),
    `output_state` Nullable(String),
    `tools` Nullable(String),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_ai_events', rand());

CREATE TABLE `app_metrics`
(
    `team_id` Int64,
    `timestamp` DateTime64(6, 'UTC'),
    `plugin_config_id` Int64,
    `category` LowCardinality(String),
    `job_id` String,
    `successes` SimpleAggregateFunction(sum, Int64),
    `successes_on_retry` SimpleAggregateFunction(sum, Int64),
    `failures` SimpleAggregateFunction(sum, Int64),
    `error_uuid` UUID,
    `error_type` String,
    `error_details` String CODEC(ZSTD(3)),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_app_metrics', rand());

CREATE TABLE `app_metrics2`
(
    `team_id` Int64,
    `timestamp` DateTime64(6, 'UTC'),
    `app_source` LowCardinality(String),
    `app_source_id` String,
    `instance_id` String,
    `metric_kind` LowCardinality(String),
    `metric_name` LowCardinality(String),
    `count` SimpleAggregateFunction(sum, Int64),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_app_metrics2', rand());

CREATE TABLE `events`
(
    `uuid` UUID,
    `event` String,
    `properties` String CODEC(ZSTD(3)),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `elements_chain` String,
    `created_at` DateTime64(6, 'UTC'),
    `person_id` UUID,
    `person_created_at` DateTime64(3),
    `person_properties` String CODEC(ZSTD(3)),
    `group0_properties` String CODEC(ZSTD(3)),
    `group1_properties` String CODEC(ZSTD(3)),
    `group2_properties` String CODEC(ZSTD(3)),
    `group3_properties` String CODEC(ZSTD(3)),
    `group4_properties` String CODEC(ZSTD(3)),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `historical_migration` Bool,
    `dmat_string_0` Nullable(String),
    `dmat_string_1` Nullable(String),
    `dmat_string_2` Nullable(String),
    `dmat_string_3` Nullable(String),
    `dmat_string_4` Nullable(String),
    `dmat_string_5` Nullable(String),
    `dmat_string_6` Nullable(String),
    `dmat_string_7` Nullable(String),
    `dmat_string_8` Nullable(String),
    `dmat_string_9` Nullable(String),
    `$group_0` String COMMENT 'column_materializer::$group_0',
    `$group_1` String COMMENT 'column_materializer::$group_1',
    `$group_2` String COMMENT 'column_materializer::$group_2',
    `$group_3` String COMMENT 'column_materializer::$group_3',
    `$group_4` String COMMENT 'column_materializer::$group_4',
    `$window_id` String COMMENT 'column_materializer::$window_id',
    `$session_id` String COMMENT 'column_materializer::$session_id',
    `$session_id_uuid` Nullable(UInt128),
    `elements_chain_href` String COMMENT 'column_materializer::elements_chain::href',
    `elements_chain_texts` Array(String) COMMENT 'column_materializer::elements_chain::texts',
    `elements_chain_ids` Array(String) COMMENT 'column_materializer::elements_chain::ids',
    `elements_chain_elements` Array(Enum8('a' = 1, 'button' = 2, 'form' = 3, 'input' = 4, 'select' = 5, 'textarea' = 6, 'label' = 7)) COMMENT 'column_materializer::elements_chain::elements',
    `properties_group_custom` Map(String, String),
    `properties_group_ai` Map(String, String),
    `properties_group_feature_flags` Map(String, String),
    `person_properties_map_custom` Map(String, String),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `inserted_at` Nullable(DateTime64(6, 'UTC')) DEFAULT now64(),
    `consumer_breadcrumbs` Array(String),
    `is_deleted` Bool,
    `mat_$ai_trace_id` Nullable(String) COMMENT 'column_materializer::properties::$ai_trace_id',
    `mat_$ai_session_id` Nullable(String) COMMENT 'column_materializer::properties::$ai_session_id',
    `mat_$ai_is_error` Nullable(String) COMMENT 'column_materializer::properties::$ai_is_error',
    `mat_$ai_prompt_name` Nullable(String) COMMENT 'column_materializer::properties::$ai_prompt_name',
    `mat_$ai_experiment_id` Nullable(String) COMMENT 'column_materializer::properties::$ai_experiment_id'
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_events', sipHash64(distinct_id));

CREATE TABLE `events_json`
(
    `uuid` UUID,
    `event` String,
    `properties` JSON(`$browser` LowCardinality(String), `$browser_language` LowCardinality(String), `$browser_version` LowCardinality(String), `$config_defaults` LowCardinality(String), `$current_url` String, `$device_type` LowCardinality(String), `$feature_flags` Map(LowCardinality(String), LowCardinality(String)), `$geoip_city_name` LowCardinality(String), `$geoip_continent_code` LowCardinality(String), `$geoip_continent_name` LowCardinality(String), `$geoip_country_code` LowCardinality(String), `$geoip_country_name` LowCardinality(String), `$geoip_subdivision_1_name` LowCardinality(String), `$geoip_time_zone` LowCardinality(String), `$group_0` String, `$group_1` String, `$group_2` String, `$group_3` String, `$group_4` String, `$host` String, `$lib` LowCardinality(String), `$lib_version` LowCardinality(String), `$os` LowCardinality(String), `$os_version` LowCardinality(String), `$pathname` String, `$session_id` String, `$timezone` LowCardinality(String), `$window_id` String),
    `temporary_properties` JSON(max_dynamic_paths = 32),
    `properties_null_keys` Array(LowCardinality(String)),
    `temporary_properties_null_keys` Array(LowCardinality(String)),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `created_at` DateTime64(6, 'UTC') DEFAULT now(),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `elements_chain` String,
    `person_id` UUID,
    `person_properties` JSON(max_dynamic_paths = 256, `$browser` LowCardinality(String), `$browser_language` LowCardinality(String), `$browser_version` LowCardinality(String), `$device_type` LowCardinality(String), `$geoip_city_name` LowCardinality(String), `$geoip_continent_code` LowCardinality(String), `$geoip_continent_name` LowCardinality(String), `$geoip_country_code` LowCardinality(String), `$geoip_country_name` LowCardinality(String), `$geoip_subdivision_1_name` LowCardinality(String), `$geoip_time_zone` LowCardinality(String), `$initial_browser` LowCardinality(String), `$initial_browser_language` LowCardinality(String), `$initial_browser_version` LowCardinality(String), `$initial_device_type` LowCardinality(String), `$initial_geoip_city_name` LowCardinality(String), `$initial_geoip_continent_code` LowCardinality(String), `$initial_geoip_continent_name` LowCardinality(String), `$initial_geoip_country_code` LowCardinality(String), `$initial_geoip_country_name` LowCardinality(String), `$initial_geoip_subdivision_1_name` LowCardinality(String), `$initial_geoip_time_zone` LowCardinality(String), `$initial_os` LowCardinality(String), `$initial_os_version` LowCardinality(String), `$os` LowCardinality(String), `$os_version` LowCardinality(String)),
    `person_properties_null_keys` Array(LowCardinality(String)),
    `group0_properties` String,
    `group1_properties` String,
    `group2_properties` String,
    `group3_properties` String,
    `group4_properties` String,
    `person_created_at` DateTime64(3),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `inserted_at` DateTime64(6, 'UTC') DEFAULT now64(),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `consumer_breadcrumbs` Array(String),
    `historical_migration` Bool,
    `total_event_size` UInt32,
    `captured_at` DateTime64(6, 'UTC') DEFAULT now(),
    `_partition` UInt64,
    `elements_chain_href` String,
    `elements_chain_texts` Array(String),
    `elements_chain_ids` Array(String),
    `elements_chain_elements` Array(Enum8('a' = 1, 'button' = 2, 'form' = 3, 'input' = 4, 'select' = 5, 'textarea' = 6, 'label' = 7))
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_events_json', sipHash64(distinct_id));

CREATE TABLE `events_json_recent`
(
    `uuid` UUID,
    `event` String,
    `properties` String,
    `temporary_properties` String,
    `properties_null_keys` Array(LowCardinality(String)),
    `temporary_properties_null_keys` Array(LowCardinality(String)),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `created_at` DateTime64(6, 'UTC') DEFAULT now(),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `elements_chain` String,
    `person_id` UUID,
    `person_properties` String,
    `person_properties_null_keys` Array(LowCardinality(String)),
    `group0_properties` String,
    `group1_properties` String,
    `group2_properties` String,
    `group3_properties` String,
    `group4_properties` String,
    `person_created_at` DateTime64(3),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `inserted_at` DateTime64(6, 'UTC') DEFAULT now64(),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `consumer_breadcrumbs` Array(String),
    `historical_migration` Bool,
    `total_event_size` UInt32,
    `captured_at` DateTime64(6, 'UTC') DEFAULT now(),
    `_partition` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_events_json_recent', sipHash64(distinct_id));

CREATE TABLE `events_recent`
(
    `uuid` UUID,
    `event` String,
    `properties` String CODEC(ZSTD(3)),
    `timestamp` DateTime64(6, 'UTC'),
    `team_id` Int64,
    `distinct_id` String,
    `elements_chain` String,
    `created_at` DateTime64(6, 'UTC'),
    `person_id` UUID,
    `person_created_at` DateTime64(3),
    `person_properties` String CODEC(ZSTD(3)),
    `group0_properties` String CODEC(ZSTD(3)),
    `group1_properties` String CODEC(ZSTD(3)),
    `group2_properties` String CODEC(ZSTD(3)),
    `group3_properties` String CODEC(ZSTD(3)),
    `group4_properties` String CODEC(ZSTD(3)),
    `group0_created_at` DateTime64(3),
    `group1_created_at` DateTime64(3),
    `group2_created_at` DateTime64(3),
    `group3_created_at` DateTime64(3),
    `group4_created_at` DateTime64(3),
    `person_mode` Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    `historical_migration` Bool,
    `_timestamp` DateTime,
    `_offset` UInt64,
    `inserted_at` DateTime64(6, 'UTC') DEFAULT now64()
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_events_recent', sipHash64(distinct_id));

CREATE TABLE `heatmaps`
(
    `session_id` String,
    `team_id` Int64,
    `distinct_id` String,
    `timestamp` DateTime64(6, 'UTC'),
    `x` Int16,
    `y` Int16,
    `scale_factor` Int16,
    `viewport_width` Int16,
    `viewport_height` Int16,
    `pointer_target_fixed` Bool,
    `current_url` String,
    `type` LowCardinality(String),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_heatmaps', cityHash64(concat(toString(team_id), '-', session_id, '-', toString(toDate(timestamp)))));

CREATE TABLE `ingestion_warnings`
(
    `team_id` Int64,
    `source` LowCardinality(String),
    `type` String,
    `details` String CODEC(ZSTD(3)),
    `timestamp` DateTime64(6, 'UTC'),
    `_timestamp` DateTime,
    `_offset` UInt64,
    `_partition` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_ingestion_warnings', rand());

CREATE TABLE `log_entries`
(
    `team_id` UInt64,
    `log_source` LowCardinality(String),
    `log_source_id` String,
    `instance_id` String,
    `timestamp` DateTime64(6, 'UTC'),
    `level` LowCardinality(String),
    `message` String,
    `_timestamp` DateTime,
    `_offset` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'log_entries_data');

CREATE TABLE `logs`
(
    `time_bucket` DateTime MATERIALIZED toStartOfDay(timestamp) CODEC(DoubleDelta, ZSTD(1)),
    `original_expiry_timestamp` DateTime64(6) CODEC(DoubleDelta, ZSTD(1)),
    `uuid` String CODEC(ZSTD(1)),
    `team_id` Int32 CODEC(ZSTD(1)),
    `trace_id` String CODEC(ZSTD(1)),
    `span_id` String CODEC(ZSTD(1)),
    `trace_flags` Int32 CODEC(ZSTD(1)),
    `timestamp` DateTime64(6) CODEC(DoubleDelta, ZSTD(1)),
    `observed_timestamp` DateTime64(6) CODEC(DoubleDelta, ZSTD(1)),
    `created_at` DateTime64(6) MATERIALIZED now() CODEC(DoubleDelta, ZSTD(1)),
    `body` String CODEC(ZSTD(1)),
    `severity_text` LowCardinality(String) CODEC(ZSTD(1)),
    `severity_number` Int32 CODEC(ZSTD(1)),
    `service_name` LowCardinality(String) CODEC(ZSTD(1)),
    `resource_attributes` Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    `resource_fingerprint` UInt64 MATERIALIZED cityHash64(resource_attributes) CODEC(DoubleDelta, ZSTD(1)),
    `instrumentation_scope` String CODEC(ZSTD(1)),
    `event_name` String CODEC(ZSTD(1)),
    `attributes_map_str` Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    `level` String ALIAS severity_text,
    `mat_body_ipv4_matches` Array(String) ALIAS extractAll(body, '(\\d\\.((25[0-5]|(2[0-4]|1(0, 1)[0-9])(0, 1)[0-9])\\.)(2, 2)([0-9]))'),
    `time_minute` DateTime ALIAS toStartOfMinute(timestamp),
    `attributes` Map(LowCardinality(String), String) ALIAS mapApply((k, v) -> (left(k, -5), v), attributes_map_str),
    `attributes_map_float` Map(LowCardinality(String), Float64) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__float'), toFloat64OrNull(v)), attributes_map_str)) CODEC(ZSTD(1)),
    `attributes_map_datetime` Map(LowCardinality(String), DateTime64(6)) MATERIALIZED mapFilter((k, v) -> (v IS NOT NULL), mapApply((k, v) -> (concat(left(k, -5), '__datetime'), parseDateTimeBestEffortOrNull(v, 6)), attributes_map_str)) CODEC(ZSTD(1)),
    `_partition` UInt32 CODEC(DoubleDelta, ZSTD(1)),
    `_topic` String,
    `_offset` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `_bytes_uncompressed` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `_bytes_compressed` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `_record_count` UInt64 CODEC(DoubleDelta, ZSTD(1)),
    `pattern` String,
    `pattern_version` UInt8
)
ENGINE = Distributed('default', currentDatabase(), 'logs32');

CREATE TABLE `metric_samples`
(
    `team_id` Int32,
    `metric_name` LowCardinality(String),
    `series_fingerprint` UInt64 CODEC(DoubleDelta),
    `timestamp` DateTime64(6) CODEC(DoubleDelta),
    `value` Float64 CODEC(Gorilla(8)),
    `count` UInt64 DEFAULT 1,
    `histogram_bounds` Array(Float64),
    `histogram_counts` Array(UInt64),
    `trace_id` String,
    `span_id` String,
    `trace_flags` Int32
)
ENGINE = Distributed('default', currentDatabase(), 'metric_samples1');

CREATE TABLE `metrics`
(
    `time_bucket` DateTime MATERIALIZED toStartOfDay(timestamp),
    `uuid` String,
    `team_id` Int32,
    `trace_id` String,
    `span_id` String,
    `trace_flags` Int32,
    `timestamp` DateTime64(6),
    `observed_timestamp` DateTime64(6),
    `created_at` DateTime64(6) MATERIALIZED now(),
    `service_name` LowCardinality(String),
    `metric_name` LowCardinality(String),
    `metric_type` LowCardinality(String),
    `value` Float64 CODEC(Gorilla(8)),
    `count` UInt64 DEFAULT 1 CODEC(T64),
    `histogram_bounds` Array(Float64),
    `histogram_counts` Array(UInt64),
    `unit` LowCardinality(String),
    `aggregation_temporality` LowCardinality(String),
    `is_monotonic` Bool DEFAULT false,
    `resource_attributes` Map(LowCardinality(String), String),
    `resource_fingerprint` UInt64 MATERIALIZED cityHash64(resource_attributes),
    `instrumentation_scope` String,
    `attributes_map_str` Map(LowCardinality(String), String),
    `attributes_map_float` Map(LowCardinality(String), Float64),
    `time_minute` DateTime ALIAS toStartOfMinute(timestamp),
    `attributes` Map(String, String) ALIAS mapApply((k, v) -> (left(k, -5), v), attributes_map_str)
)
ENGINE = Distributed('default', currentDatabase(), 'metrics1');

CREATE TABLE `person_group_membership`
(
    `team_id` Int64,
    `group_type_index` UInt8,
    `group_key` String,
    `distinct_id` String,
    `first_seen` SimpleAggregateFunction(min, DateTime64(6, 'UTC')),
    `last_seen` SimpleAggregateFunction(max, DateTime64(6, 'UTC'))
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_person_group_membership', sipHash64(team_id, group_type_index, group_key));

CREATE TABLE `precalculated_events`
(
    `team_id` Int64,
    `date` Date,
    `distinct_id` String,
    `person_id` UUID,
    `condition` String,
    `uuid` UUID,
    `source` String,
    `_timestamp` DateTime64(6),
    `_partition` UInt64,
    `_offset` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_precalculated_events', sipHash64(distinct_id));

CREATE TABLE `precalculated_person_properties`
(
    `team_id` Int64,
    `distinct_id` String,
    `person_id` UUID,
    `condition` String,
    `matches` Bool,
    `source` String,
    `_timestamp` DateTime64(6),
    `_offset` UInt64
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_precalculated_person_properties', sipHash64(distinct_id));

CREATE TABLE `session_replay_events`
(
    `session_id` String,
    `team_id` Int64,
    `distinct_id` String,
    `min_first_timestamp` SimpleAggregateFunction(min, DateTime64(6, 'UTC')),
    `max_last_timestamp` SimpleAggregateFunction(max, DateTime64(6, 'UTC')),
    `block_first_timestamps` SimpleAggregateFunction(groupArrayArray, Array(DateTime64(6, 'UTC'))),
    `block_last_timestamps` SimpleAggregateFunction(groupArrayArray, Array(DateTime64(6, 'UTC'))),
    `block_urls` SimpleAggregateFunction(groupArrayArray, Array(String)),
    `first_url` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `all_urls` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `click_count` SimpleAggregateFunction(sum, Int64),
    `keypress_count` SimpleAggregateFunction(sum, Int64),
    `mouse_activity_count` SimpleAggregateFunction(sum, Int64),
    `active_milliseconds` SimpleAggregateFunction(sum, Int64),
    `console_log_count` SimpleAggregateFunction(sum, Int64),
    `console_warn_count` SimpleAggregateFunction(sum, Int64),
    `console_error_count` SimpleAggregateFunction(sum, Int64),
    `size` SimpleAggregateFunction(sum, Int64),
    `message_count` SimpleAggregateFunction(sum, Int64),
    `event_count` SimpleAggregateFunction(sum, Int64),
    `snapshot_source` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `snapshot_library` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `snapshot_mode_v2` AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')),
    `_timestamp` SimpleAggregateFunction(max, DateTime),
    `is_deleted` SimpleAggregateFunction(max, UInt8) DEFAULT 0,
    `ai_tags_fixed` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `ai_tags_freeform` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `ai_highlighted` SimpleAggregateFunction(max, UInt8) DEFAULT 0,
    `retention_period_days` SimpleAggregateFunction(max, Nullable(Int64))
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_session_replay_events', sipHash64(distinct_id));

CREATE TABLE `sessions`
(
    `session_id` String,
    `team_id` Int64,
    `distinct_id` SimpleAggregateFunction(any, String),
    `min_timestamp` SimpleAggregateFunction(min, DateTime64(6, 'UTC')),
    `max_timestamp` SimpleAggregateFunction(max, DateTime64(6, 'UTC')),
    `urls` SimpleAggregateFunction(groupUniqArrayArray, Array(String)),
    `entry_url` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `exit_url` AggregateFunction(argMax, String, DateTime64(6, 'UTC')),
    `initial_referring_domain` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_source` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_campaign` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_medium` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_term` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_utm_content` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gad_source` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gclsrc` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_dclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_gbraid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_wbraid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_fbclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_msclkid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_twclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_li_fat_id` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_mc_cid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_igshid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_ttclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_epik` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_qclid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `initial_sccid` AggregateFunction(argMin, String, DateTime64(6, 'UTC')),
    `event_count_map` SimpleAggregateFunction(sumMap, Map(String, Int64)),
    `pageview_count` SimpleAggregateFunction(sum, Int64),
    `autocapture_count` SimpleAggregateFunction(sum, Int64)
)
ENGINE = Distributed('default', currentDatabase(), 'sharded_sessions', sipHash64(session_id));
