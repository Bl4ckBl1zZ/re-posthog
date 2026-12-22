-- Rows with the same sorting key are one event. The key is PostHog's, so
-- mirrored and copied events meet. The highest version stays: live rows use the
-- ingestion time in microseconds, copied rows use 0.
-- The deduplication window drops a batch that is inserted twice with the same
-- insert_deduplication_token.
-- Rows are fsynced, because the log forgets a batch once it is stored here.
-- Any date is accepted, so an insert can span many months. Inserts into events
-- need the setting max_partitions_per_insert_block = 0, and very old or far
-- dates share a partition. toDate wraps outside 1970 to 2149, as it does in PostHog.
CREATE TABLE IF NOT EXISTS events
(
    team_id Int64,
    uuid UUID,
    event LowCardinality(String),
    distinct_id String CODEC(ZSTD(1)),
    timestamp DateTime64(6, 'UTC') CODEC(Delta, ZSTD(1)),
    created_at DateTime64(6, 'UTC') CODEC(Delta, ZSTD(1)),
    -- JSON text exactly as normalised at intake. May hold \u0000.
    properties String CODEC(ZSTD(3)),
    elements_chain String CODEC(ZSTD(3)),
    -- The person at ingestion. person_overrides has later merges.
    person_id UUID,
    person_created_at DateTime64(3, 'UTC') CODEC(Delta, ZSTD(1)),
    person_properties String CODEC(ZSTD(3)),
    person_mode Enum8('full' = 0, 'propertyless' = 1, 'force_upgrade' = 2),
    group_0 String CODEC(ZSTD(1)),
    group_1 String CODEC(ZSTD(1)),
    group_2 String CODEC(ZSTD(1)),
    group_3 String CODEC(ZSTD(1)),
    group_4 String CODEC(ZSTD(1)),
    session_id String CODEC(ZSTD(1)),
    historical_migration Bool,
    version UInt64 CODEC(Delta, ZSTD(1)),
    INDEX session_id_index session_id TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX distinct_id_index distinct_id TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX uuid_index uuid TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX created_at_index created_at TYPE minmax
)
ENGINE = ReplacingMergeTree(version)
PARTITION BY toYYYYMM(least(greatest(timestamp, toDateTime64('2010-01-01', 6, 'UTC')),
    toDateTime64('2040-01-01', 6, 'UTC')))
ORDER BY (team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid))
SETTINGS non_replicated_deduplication_window = 1000, fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;

CREATE TABLE IF NOT EXISTS persons
(
    team_id Int64,
    id UUID,
    properties String CODEC(ZSTD(3)),
    is_identified Bool,
    created_at DateTime64(3, 'UTC'),
    version UInt64,
    is_deleted UInt8
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, id)
SETTINGS fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;

-- Distinct ids whose stored events belong to another person than person_id says.
CREATE TABLE IF NOT EXISTS person_overrides
(
    team_id Int64,
    distinct_id String,
    person_id UUID,
    version UInt64,
    is_deleted UInt8
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, distinct_id)
SETTINGS fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;

CREATE TABLE IF NOT EXISTS groups
(
    team_id Int64,
    type_index UInt8,
    group_key String,
    properties String CODEC(ZSTD(3)),
    created_at DateTime64(3, 'UTC'),
    version UInt64,
    is_deleted UInt8
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, type_index, group_key)
SETTINGS fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;

-- Read only at the version in Postgres cohort_calculations.
CREATE TABLE IF NOT EXISTS cohort_members
(
    team_id Int64,
    cohort_id Int64,
    version UInt64,
    person_id UUID
)
ENGINE = ReplacingMergeTree
PARTITION BY tuple()
ORDER BY (team_id, cohort_id, version, person_id);
