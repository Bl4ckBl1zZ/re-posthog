-- Common event properties as columns, so that queries do not read the whole JSON. The
-- list and the way to read them are also in crates/query/src/hogql/schema.rs, and a
-- test compares the two. Events that are stored already get their values when they are
-- merged next, and until then when they are read.
ALTER TABLE events
    ADD COLUMN IF NOT EXISTS p_current_url Nullable(String)
        MATERIALIZED JSONExtract(properties, '$current_url', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_pathname Nullable(String)
        MATERIALIZED JSONExtract(properties, '$pathname', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_host Nullable(String)
        MATERIALIZED JSONExtract(properties, '$host', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_referring_domain Nullable(String)
        MATERIALIZED JSONExtract(properties, '$referring_domain', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_browser Nullable(String)
        MATERIALIZED JSONExtract(properties, '$browser', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_os Nullable(String)
        MATERIALIZED JSONExtract(properties, '$os', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_device_type Nullable(String)
        MATERIALIZED JSONExtract(properties, '$device_type', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_lib Nullable(String)
        MATERIALIZED JSONExtract(properties, '$lib', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_screen_name Nullable(String)
        MATERIALIZED JSONExtract(properties, '$screen_name', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_geoip_country_code Nullable(String)
        MATERIALIZED JSONExtract(properties, '$geoip_country_code', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_geoip_subdivision_1_code Nullable(String)
        MATERIALIZED JSONExtract(properties, '$geoip_subdivision_1_code', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_geoip_city_name Nullable(String)
        MATERIALIZED JSONExtract(properties, '$geoip_city_name', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_browser_language Nullable(String)
        MATERIALIZED JSONExtract(properties, '$browser_language', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_timezone Nullable(String)
        MATERIALIZED JSONExtract(properties, '$timezone', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_utm_source Nullable(String)
        MATERIALIZED JSONExtract(properties, 'utm_source', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_utm_medium Nullable(String)
        MATERIALIZED JSONExtract(properties, 'utm_medium', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_utm_campaign Nullable(String)
        MATERIALIZED JSONExtract(properties, 'utm_campaign', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_utm_content Nullable(String)
        MATERIALIZED JSONExtract(properties, 'utm_content', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_utm_term Nullable(String)
        MATERIALIZED JSONExtract(properties, 'utm_term', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_window_id Nullable(String)
        MATERIALIZED JSONExtract(properties, '$window_id', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_event_type Nullable(String)
        MATERIALIZED JSONExtract(properties, '$event_type', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_feature_flag Nullable(String)
        MATERIALIZED JSONExtract(properties, '$feature_flag', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_feature_flag_response Nullable(String)
        MATERIALIZED JSONExtract(properties, '$feature_flag_response', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_gclid Nullable(String)
        MATERIALIZED JSONExtract(properties, 'gclid', 'Nullable(String)') CODEC(ZSTD(1));

-- min_columns_to_activate_adaptive_write_buffer: without it, the columns above need 400 MB
-- of write buffers for every insert.
-- min_age_to_force_merge: a month that got no events for a day becomes one part. Reading
-- one part with FINAL costs nothing extra; ten parts made queries 3 to 12 times slower.
ALTER TABLE events MODIFY SETTING min_columns_to_activate_adaptive_write_buffer = 1,
    min_age_to_force_merge_seconds = 86400, min_age_to_force_merge_on_partition_only = 1;
