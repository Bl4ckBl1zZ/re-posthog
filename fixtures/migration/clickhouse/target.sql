-- Our side: the parts of the target tables that decide whether live and copied rows meet. The key, the engine and the
-- window are those of migrations/clickhouse/0001_events.sql. Live rows have the ingestion time in microseconds as version, copied rows 0.
CREATE DATABASE target;
CREATE TABLE target.events (
  team_id Int64, uuid UUID, event LowCardinality(String), distinct_id String, timestamp DateTime64(6, 'UTC'), properties String, person_id UUID, version UInt64
) ENGINE = ReplacingMergeTree(version) PARTITION BY toYYYYMM(timestamp)
ORDER BY (team_id, toDate(timestamp), event, cityHash64(distinct_id), cityHash64(uuid))
SETTINGS non_replicated_deduplication_window = 1000;
CREATE TABLE target.person_overrides (team_id Int64, distinct_id String, person_id UUID, version UInt64, is_deleted UInt8) ENGINE = ReplacingMergeTree(version) ORDER BY (team_id, distinct_id);

-- Live events of team 2, the ones that we forwarded, and f10, which the client sent to both sides
INSERT INTO target.events (team_id, uuid, event, distinct_id, timestamp, properties, person_id, version) VALUES
 (2, '00000000-0000-7000-8000-000000000f01', '$pageview', 'bob', '2026-04-02 09:00:00.123456', '{"live":true}', '00000000-0000-4000-8000-000000000420', toUInt64(toUnixTimestamp64Micro(toDateTime64('2026-04-02 09:00:00.123456', 6, 'UTC'))) + 1500000),
 (2, '00000000-0000-7000-8000-000000000f02', '$pageview', '$posthog_cookieless', '2026-04-02 09:01:00', '{"$cookieless_mode":true}', '00000000-0000-4000-8000-000000000420', toUInt64(toUnixTimestamp64Micro(toDateTime64('2026-04-02 09:01:00', 6, 'UTC'))) + 1500000),
 (2, '00000000-0000-7000-8000-000000000f03', '🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔', 'bob', '2026-04-02 09:02:00', '{}', '00000000-0000-4000-8000-000000000420', toUInt64(toUnixTimestamp64Micro(toDateTime64('2026-04-02 09:02:00', 6, 'UTC'))) + 1500000),
 (2, '00000000-0000-7000-8000-000000000f04', 'Order Done', 'bob', '2026-04-02 09:03:00', '{}', '00000000-0000-4000-8000-000000000420', toUInt64(toUnixTimestamp64Micro(toDateTime64('2026-04-02 09:03:00', 6, 'UTC'))) + 1500000),
 (2, '00000000-0000-7000-8000-000000000f10', '$pageview', 'carol', '2026-04-01 23:59:59.900', '{}', '00000000-0000-4000-8000-000000000420', toUInt64(toUnixTimestamp64Micro(toDateTime64('2026-04-01 23:59:59.900', 6, 'UTC'))) + 1500000);
