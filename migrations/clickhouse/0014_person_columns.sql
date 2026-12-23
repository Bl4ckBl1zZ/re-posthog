-- The two properties by which people are searched and shown, so that queries do not read
-- the whole JSON of every person. See 0003 for how this works.
ALTER TABLE persons
    ADD COLUMN IF NOT EXISTS p_email Nullable(String)
        MATERIALIZED JSONExtract(properties, 'email', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_name Nullable(String)
        MATERIALIZED JSONExtract(properties, 'name', 'Nullable(String)') CODEC(ZSTD(1));
