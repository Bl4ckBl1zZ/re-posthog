-- Moves the rows of the tables of schema.sql, which are in the schema `hand`, into those of
-- real.sql. A column that they do not have gets a value that means nothing.
DO $$
DECLARE
  one record;
  names text;
  givens text;
BEGIN
  FOR one IN SELECT c.oid, c.relname, to_regclass('public.' || quote_ident(c.relname)) AS there
    FROM pg_class c WHERE c.relnamespace = 'hand'::regnamespace AND c.relkind = 'r'
  LOOP
    -- Tables of a fork, and those of which we have no real one.
    IF one.there IS NULL THEN
      EXECUTE format('ALTER TABLE hand.%I SET SCHEMA public', one.relname);
      CONTINUE;
    END IF;
    SELECT string_agg(quote_ident(attname), ', ' ORDER BY attnum),
      string_agg(CASE WHEN is_here AND attnotnull AND nothing IS NOT NULL
          THEN format('coalesce(%I::text::%s, %s)', attname, kind, nothing)
        WHEN is_here THEN format('%I::text::%s', attname, kind)
        ELSE nothing END, ', ' ORDER BY attnum)
      INTO names, givens
      FROM (SELECT r.attname, r.attnum, r.attnotnull, h.attname IS NOT NULL AS is_here, r.atthasdef, t.kind,
          CASE WHEN t.kind LIKE '%[]' THEN format('''{}''::%s', t.kind)
            WHEN t.kind LIKE 'character%' OR t.kind = 'text' THEN ''''''
            WHEN t.kind IN ('integer', 'bigint', 'smallint', 'double precision') OR t.kind LIKE 'numeric%' THEN '0'
            WHEN t.kind = 'boolean' THEN 'false'
            WHEN t.kind = 'jsonb' THEN '''{}''::jsonb'
            WHEN t.kind = 'uuid' THEN 'gen_random_uuid()'
            WHEN t.kind LIKE 'timestamp%' OR t.kind = 'date' THEN 'now()' END AS nothing
        FROM pg_attribute r
        CROSS JOIN LATERAL (SELECT format_type(r.atttypid, r.atttypmod) AS kind) t
        LEFT JOIN pg_attribute h ON h.attrelid = one.oid AND h.attname = r.attname AND NOT h.attisdropped
        WHERE r.attrelid = one.there AND r.attnum > 0 AND NOT r.attisdropped) columns
      WHERE is_here OR attnotnull AND NOT atthasdef;
    EXECUTE format('INSERT INTO public.%I (%s) SELECT %s FROM hand.%I', one.relname, names, givens, one.relname);
  END LOOP;
END $$;
DROP SCHEMA hand CASCADE;
-- What a new organisation has in PostHog. The database itself has no default for them.
UPDATE posthog_organization SET members_can_use_personal_api_keys = true, allow_publicly_shared_resources = true;
