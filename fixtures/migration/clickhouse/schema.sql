-- The part of a PostHog source ClickHouse that a migration reads. A real source has Replicated engines and
-- Distributed tables in front of the sharded_ ones; here they are plain, with the same keys and versions.
CREATE TABLE infi_clickhouse_orm_migrations (package_name String, module_name String, applied Date) ENGINE = MergeTree PARTITION BY toYYYYMM(applied) ORDER BY (package_name, module_name);

CREATE TABLE sharded_events (
  uuid UUID, event String, properties String CODEC(ZSTD(3)), timestamp DateTime64(6, 'UTC'), team_id Int64, distinct_id String, elements_chain String, created_at DateTime64(6, 'UTC'),
  person_id UUID, person_created_at DateTime64(3), person_properties String CODEC(ZSTD(3)),
  group0_properties String CODEC(ZSTD(3)), group1_properties String CODEC(ZSTD(3)), group2_properties String CODEC(ZSTD(3)), group3_properties String CODEC(ZSTD(3)), group4_properties String CODEC(ZSTD(3)),
  group0_created_at DateTime64(3), group1_created_at DateTime64(3), group2_created_at DateTime64(3), group3_created_at DateTime64(3), group4_created_at DateTime64(3),
  person_mode Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2), historical_migration Bool,
  `$session_id` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, '$session_id'), '^"|"$', '') COMMENT 'column_materializer::$session_id',
  `mat_plan` String MATERIALIZED replaceRegexpAll(JSONExtractRaw(properties, 'plan'), '^"|"$', '') COMMENT 'column_materializer::properties::plan',
  properties_map_ephemeral Map(String, String) EPHEMERAL CAST(JSONExtractKeysAndValues(properties, 'String'), 'Map(String, String)'),
  person_properties_map_ephemeral Map(String, String) EPHEMERAL CAST(JSONExtractKeysAndValues(person_properties, 'String'), 'Map(String, String)'),
  fork_only_column String DEFAULT '',
  _timestamp DateTime, _offset UInt64, is_deleted Bool DEFAULT false, inserted_at Nullable(DateTime64(6, 'UTC')) DEFAULT now64()
) ENGINE = ReplacingMergeTree(_timestamp)
PARTITION BY toYYYYMM(timestamp)
ORDER BY (team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid))
SAMPLE BY cityHash64(distinct_id);

CREATE TABLE person (id UUID, created_at DateTime64(3), team_id Int64, properties String, is_identified Int8, is_deleted Int8, version UInt64, _timestamp DateTime, _offset UInt64) ENGINE = ReplacingMergeTree(version) ORDER BY (team_id, id);
CREATE TABLE person_distinct_id2 (team_id Int64, distinct_id String, person_id UUID, is_deleted Int8, version Int64 DEFAULT 1, _timestamp DateTime, _offset UInt64, _partition UInt64) ENGINE = ReplacingMergeTree(version) ORDER BY (team_id, distinct_id);
CREATE TABLE person_distinct_id_overrides (team_id Int64, distinct_id String, person_id UUID, is_deleted Int8, version Int64 DEFAULT 1, _timestamp DateTime, _offset UInt64, _partition UInt64) ENGINE = ReplacingMergeTree(version) ORDER BY (team_id, distinct_id);
CREATE TABLE adhoc_events_deletion (team_id Int64, uuid UUID, data_deletion_request_id Nullable(UUID), created_at DateTime64(6, 'UTC') DEFAULT now64(), deleted_at DateTime, is_deleted UInt8 DEFAULT 0) ENGINE = ReplacingMergeTree(deleted_at, is_deleted) ORDER BY (team_id, uuid) TTL deleted_at + INTERVAL 3 MONTH WHERE is_deleted = 1;
CREATE TABLE groups (group_type_index UInt8, group_key String, created_at DateTime64, team_id Int64, group_properties String, _timestamp DateTime, _offset UInt64) ENGINE = ReplacingMergeTree(_timestamp) ORDER BY (team_id, group_type_index, group_key);
CREATE TABLE cohortpeople (person_id UUID, cohort_id Int64, team_id Int64, sign Int8, version UInt64) ENGINE = CollapsingMergeTree(sign) ORDER BY (team_id, cohort_id, person_id, version);
CREATE TABLE person_static_cohort (id UUID, person_id UUID, cohort_id Int64, team_id Int64, _timestamp DateTime, _offset UInt64) ENGINE = ReplacingMergeTree(_timestamp) ORDER BY (team_id, cohort_id, person_id, id);

CREATE TABLE sharded_session_replay_events (
  session_id String, team_id Int64, distinct_id String,
  min_first_timestamp SimpleAggregateFunction(min, DateTime64(6, 'UTC')), max_last_timestamp SimpleAggregateFunction(max, DateTime64(6, 'UTC')),
  block_first_timestamps SimpleAggregateFunction(groupArrayArray, Array(DateTime64(6, 'UTC'))), block_last_timestamps SimpleAggregateFunction(groupArrayArray, Array(DateTime64(6, 'UTC'))), block_urls SimpleAggregateFunction(groupArrayArray, Array(String)),
  first_url AggregateFunction(argMin, Nullable(String), DateTime64(6, 'UTC')), click_count SimpleAggregateFunction(sum, Int64), event_count SimpleAggregateFunction(sum, Int64),
  retention_period_days SimpleAggregateFunction(max, Nullable(Int64)), is_deleted SimpleAggregateFunction(max, UInt8) DEFAULT 0, _timestamp SimpleAggregateFunction(max, DateTime)
) ENGINE = AggregatingMergeTree PARTITION BY toYYYYMM(min_first_timestamp) ORDER BY (toDate(min_first_timestamp), team_id, session_id);

-- Only the columns that cannot be read back from properties, plus the key
CREATE TABLE sharded_ai_events (
  uuid UUID, event LowCardinality(String), timestamp DateTime64(6, 'UTC'), team_id Int64, distinct_id String, person_id UUID, properties String,
  retention_days Int16 DEFAULT 30, drop_date Date MATERIALIZED toDate(timestamp) + toIntervalDay(retention_days), trace_id String,
  input Nullable(String), output Nullable(String), output_choices Nullable(String), input_state Nullable(String), output_state Nullable(String), tools Nullable(String), _timestamp DateTime, _offset UInt64
) ENGINE = ReplacingMergeTree(_timestamp) PARTITION BY toYYYYMM(drop_date) ORDER BY (team_id, trace_id, timestamp, uuid);

CREATE TABLE fork_only_table (note String) ENGINE = MergeTree ORDER BY note;
