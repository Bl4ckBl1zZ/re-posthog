-- What lists of AI traces need, so that they do not read prompts and answers. Empty for
-- all other events. Events that are stored already get their values when they are merged
-- next, and until then when they are read.
ALTER TABLE events
    ADD COLUMN IF NOT EXISTS ai_trace_id String
        MATERIALIZED if(startsWith(event, '$ai_'), JSONExtractString(properties, '$ai_trace_id'), '') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_session_id String
        MATERIALIZED if(startsWith(event, '$ai_'), JSONExtractString(properties, '$ai_session_id'), '') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_model String
        MATERIALIZED if(startsWith(event, '$ai_'), JSONExtractString(properties, '$ai_model'), '') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_provider String
        MATERIALIZED if(startsWith(event, '$ai_'), JSONExtractString(properties, '$ai_provider'), '') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_cost Nullable(Float64)
        MATERIALIZED if(startsWith(event, '$ai_'), toFloat64OrNull(trim(BOTH '"' FROM JSONExtractRaw(properties, '$ai_total_cost_usd'))), NULL) CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_input_tokens Nullable(Float64)
        MATERIALIZED if(startsWith(event, '$ai_'), toFloat64OrNull(trim(BOTH '"' FROM JSONExtractRaw(properties, '$ai_input_tokens'))), NULL) CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_output_tokens Nullable(Float64)
        MATERIALIZED if(startsWith(event, '$ai_'), toFloat64OrNull(trim(BOTH '"' FROM JSONExtractRaw(properties, '$ai_output_tokens'))), NULL) CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_latency Nullable(Float64)
        MATERIALIZED if(startsWith(event, '$ai_'), toFloat64OrNull(trim(BOTH '"' FROM JSONExtractRaw(properties, '$ai_latency'))), NULL) CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS ai_is_error Bool
        MATERIALIZED if(startsWith(event, '$ai_'), JSONExtractRaw(properties, '$ai_is_error') IN ('true', '"true"'), false) CODEC(ZSTD(1)),
    ADD INDEX IF NOT EXISTS ai_trace_id_index ai_trace_id TYPE bloom_filter(0.01) GRANULARITY 1;
