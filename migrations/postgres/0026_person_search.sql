-- Search for a part of an e-mail address or name without reading every person.
CREATE EXTENSION IF NOT EXISTS pg_trgm;

-- Room for new versions of a row in its page. Postgres then leaves the indexes alone,
-- as long as no indexed column changes. That is why the index below has a column of its
-- own: an index on an expression of `properties` would change with every property.
ALTER TABLE persons SET (fillfactor = 85);
ALTER TABLE persons ADD COLUMN search text GENERATED ALWAYS AS (
    nullif(coalesce(properties->>'email', '') || E'\n' || coalesce(properties->>'name', ''), E'\n')
) STORED;
CREATE INDEX persons_search ON persons USING gin (search gin_trgm_ops);
