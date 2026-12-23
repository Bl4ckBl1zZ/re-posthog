-- Search for a part of an e-mail address or name without reading every person.

-- Room for new versions of a row in its page. Postgres then leaves the indexes alone,
-- as long as no indexed column changes. That is why the index below has a column of its
-- own: an index on an expression of `properties` would change with every property.
ALTER TABLE persons SET (fillfactor = 85);
ALTER TABLE persons ADD COLUMN search text GENERATED ALWAYS AS (
    nullif(coalesce(properties->>'email', '') || E'\n' || coalesce(properties->>'name', ''), E'\n')
) STORED;

-- An extension is in one schema of the database, which need not be ours. The lock is
-- for servers that share a database and start together.
DO $$
DECLARE place text;
BEGIN
    PERFORM pg_advisory_xact_lock(hashtext('pg_trgm'));
    CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;
    SELECT nspname INTO place FROM pg_extension JOIN pg_namespace n ON n.oid = extnamespace
    WHERE extname = 'pg_trgm';
    EXECUTE format('CREATE INDEX persons_search ON persons USING gin (search %I.gin_trgm_ops)', place);
END $$;
