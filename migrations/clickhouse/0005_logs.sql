-- One row per log record. A batch of the disk log is one insert with its own token, so
-- the deduplication window drops it when it is sent again after a crash. Partitions are
-- by the time of the log and not by expiry: they must be the same the second time.
CREATE TABLE IF NOT EXISTS logs
(
    team_id Int64,
    uuid UUID CODEC(ZSTD(1)),
    timestamp DateTime64(6, 'UTC') CODEC(Delta, ZSTD(1)),
    -- When we received it.
    observed_timestamp DateTime64(6, 'UTC') CODEC(Delta, ZSTD(1)),
    -- Upper-case hex, zeros if there is none.
    trace_id String CODEC(ZSTD(1)),
    span_id String CODEC(ZSTD(1)),
    trace_flags UInt32 CODEC(ZSTD(1)),
    body String CODEC(ZSTD(3)),
    severity_text LowCardinality(String),
    severity_number Int32 CODEC(ZSTD(1)),
    service_name LowCardinality(String),
    -- Text as it is, everything else as JSON.
    attributes Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    resource_attributes Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    resource_fingerprint UInt64 CODEC(ZSTD(1)),
    instrumentation_scope String CODEC(ZSTD(1)),
    event_name String CODEC(ZSTD(1)),
    bytes UInt64 CODEC(ZSTD(1)),
    expires_at DateTime('UTC') CODEC(Delta, ZSTD(1)),
    INDEX body_index lower(body) TYPE ngrambf_v1(3, 25000, 2, 0) GRANULARITY 1,
    INDEX trace_index trace_id TYPE bloom_filter(0.001) GRANULARITY 1,
    INDEX attribute_keys mapKeys(attributes) TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX attribute_values mapValues(attributes) TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX resource_values mapValues(resource_attributes) TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX severity_index severity_text TYPE set(10) GRANULARITY 1,
    INDEX observed_index observed_timestamp TYPE minmax
)
ENGINE = MergeTree
PARTITION BY toDate(timestamp)
ORDER BY (team_id, timestamp, uuid)
TTL expires_at
SETTINGS non_replicated_deduplication_window = 1000, fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1,
    min_columns_to_activate_adaptive_write_buffer = 1;

CREATE TABLE IF NOT EXISTS trace_spans
(
    team_id Int64,
    uuid UUID CODEC(ZSTD(1)),
    trace_id String CODEC(ZSTD(1)),
    span_id String CODEC(ZSTD(1)),
    parent_span_id String CODEC(ZSTD(1)),
    is_root_span Bool,
    trace_state String CODEC(ZSTD(1)),
    name String CODEC(ZSTD(1)),
    kind Int32 CODEC(ZSTD(1)),
    flags UInt32 CODEC(ZSTD(1)),
    timestamp DateTime64(6, 'UTC') CODEC(Delta, ZSTD(1)),
    end_time DateTime64(6, 'UTC') CODEC(Delta, ZSTD(1)),
    duration_nano UInt64 CODEC(ZSTD(1)),
    observed_timestamp DateTime64(6, 'UTC') CODEC(Delta, ZSTD(1)),
    service_name LowCardinality(String),
    attributes Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    resource_attributes Map(LowCardinality(String), String) CODEC(ZSTD(1)),
    resource_fingerprint UInt64 CODEC(ZSTD(1)),
    instrumentation_scope String CODEC(ZSTD(1)),
    status_code Int32 CODEC(ZSTD(1)),
    status_message String CODEC(ZSTD(1)),
    -- JSON arrays.
    events String CODEC(ZSTD(3)),
    links String CODEC(ZSTD(3)),
    bytes UInt64 CODEC(ZSTD(1)),
    expires_at DateTime('UTC') CODEC(Delta, ZSTD(1)),
    INDEX trace_index trace_id TYPE bloom_filter(0.001) GRANULARITY 1,
    INDEX name_index name TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX attribute_keys mapKeys(attributes) TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX attribute_values mapValues(attributes) TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX resource_values mapValues(resource_attributes) TYPE bloom_filter(0.01) GRANULARITY 1,
    INDEX observed_index observed_timestamp TYPE minmax
)
ENGINE = MergeTree
PARTITION BY toDate(timestamp)
ORDER BY (team_id, timestamp, trace_id, span_id)
TTL expires_at
SETTINGS non_replicated_deduplication_window = 1000, fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1,
    min_columns_to_activate_adaptive_write_buffer = 1;

-- Names and values of attributes for each hour, for suggestions in filters.
CREATE TABLE IF NOT EXISTS log_attributes
(
    team_id Int64,
    -- log, resource, span or span_resource
    attribute_type LowCardinality(String),
    hour DateTime('UTC') CODEC(Delta, ZSTD(1)),
    attribute_key LowCardinality(String),
    -- Empty if it is long.
    attribute_value String CODEC(ZSTD(1)),
    service_name LowCardinality(String),
    attribute_count SimpleAggregateFunction(sum, UInt64),
    expires_at SimpleAggregateFunction(max, DateTime('UTC'))
)
ENGINE = AggregatingMergeTree
PARTITION BY toDate(hour)
ORDER BY (team_id, attribute_type, hour, attribute_key, attribute_value, service_name)
TTL expires_at
SETTINGS non_replicated_deduplication_window = 1000, fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;
