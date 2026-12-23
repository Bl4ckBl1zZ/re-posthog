-- For the lists of error tracking, as in 0003. The properties of an exception are large.
ALTER TABLE events
    ADD COLUMN IF NOT EXISTS p_exception_fingerprint Nullable(String)
        MATERIALIZED JSONExtract(properties, '$exception_fingerprint', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_exception_issue_id Nullable(String)
        MATERIALIZED JSONExtract(properties, '$exception_issue_id', 'Nullable(String)') CODEC(ZSTD(1));
