-- The AI properties that queries use most, as columns like those of 0003, so that
-- insights read them instead of the prompts. The ai_ columns of 0006_ai become other
-- ways to read these, and take no space any more.
ALTER TABLE events DROP INDEX IF EXISTS ai_trace_id_index;
ALTER TABLE events
    ADD COLUMN IF NOT EXISTS p_ai_trace_id Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_trace_id', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_session_id Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_session_id', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_parent_id Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_parent_id', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_model Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_model', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_provider Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_provider', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_total_cost_usd Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_total_cost_usd', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_input_tokens Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_input_tokens', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_output_tokens Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_output_tokens', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_latency Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_latency', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ai_is_error Nullable(String)
        MATERIALIZED JSONExtract(properties, '$ai_is_error', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD INDEX IF NOT EXISTS p_ai_trace_id_index p_ai_trace_id TYPE bloom_filter(0.01) GRANULARITY 1;
ALTER TABLE events
    DROP COLUMN IF EXISTS ai_trace_id,
    DROP COLUMN IF EXISTS ai_session_id,
    DROP COLUMN IF EXISTS ai_model,
    DROP COLUMN IF EXISTS ai_provider,
    DROP COLUMN IF EXISTS ai_cost,
    DROP COLUMN IF EXISTS ai_input_tokens,
    DROP COLUMN IF EXISTS ai_output_tokens,
    DROP COLUMN IF EXISTS ai_latency,
    DROP COLUMN IF EXISTS ai_is_error;
ALTER TABLE events
    ADD COLUMN IF NOT EXISTS ai_trace_id String ALIAS ifNull(p_ai_trace_id, ''),
    ADD COLUMN IF NOT EXISTS ai_session_id String ALIAS ifNull(p_ai_session_id, ''),
    ADD COLUMN IF NOT EXISTS ai_model String ALIAS ifNull(p_ai_model, ''),
    ADD COLUMN IF NOT EXISTS ai_provider String ALIAS ifNull(p_ai_provider, ''),
    ADD COLUMN IF NOT EXISTS ai_cost Nullable(Float64) ALIAS toFloat64OrNull(p_ai_total_cost_usd),
    ADD COLUMN IF NOT EXISTS ai_input_tokens Nullable(Float64) ALIAS toFloat64OrNull(p_ai_input_tokens),
    ADD COLUMN IF NOT EXISTS ai_output_tokens Nullable(Float64) ALIAS toFloat64OrNull(p_ai_output_tokens),
    ADD COLUMN IF NOT EXISTS ai_latency Nullable(Float64) ALIAS toFloat64OrNull(p_ai_latency),
    ADD COLUMN IF NOT EXISTS ai_is_error Bool ALIAS ifNull(p_ai_is_error, '') = 'true';
