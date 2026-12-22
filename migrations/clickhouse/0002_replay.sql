-- One row per stored block of a recording. A block is one upload of one window;
-- the same upload sent twice has the same block_id. The data is in a file, or in
-- S3, under `location`.
CREATE TABLE IF NOT EXISTS replay_blocks
(
    team_id Int64,
    session_id String,
    block_id UUID,
    window_id String,
    distinct_id String,
    first_timestamp DateTime64(3, 'UTC'),
    last_timestamp DateTime64(3, 'UTC'),
    location String,
    offset UInt64,
    length UInt64,
    event_count UInt32,
    click_count UInt32,
    keypress_count UInt32,
    mouse_activity_count UInt32,
    console_log_count UInt32,
    console_warn_count UInt32,
    console_error_count UInt32,
    active_milliseconds UInt64,
    first_url String,
    snapshot_source LowCardinality(String),
    -- Expiry removes the files too, so a job does it and not a TTL.
    expires_at DateTime('UTC'),
    version UInt64,
    is_deleted UInt8,
    INDEX first_timestamp_index first_timestamp TYPE minmax
)
ENGINE = ReplacingMergeTree(version)
ORDER BY (team_id, session_id, block_id)
SETTINGS non_replicated_deduplication_window = 1000, fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;

CREATE TABLE IF NOT EXISTS replay_console_logs
(
    team_id Int64,
    session_id String,
    timestamp DateTime64(3, 'UTC'),
    level LowCardinality(String),
    message String CODEC(ZSTD(3)),
    expires_at DateTime('UTC')
)
ENGINE = ReplacingMergeTree
ORDER BY (team_id, session_id, timestamp, level, cityHash64(message))
TTL expires_at
SETTINGS non_replicated_deduplication_window = 1000, fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;
