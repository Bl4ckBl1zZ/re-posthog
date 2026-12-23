-- The properties without a `$` in front, which are those that the team made up. They are what
-- people filter by, and about a tenth of the whole JSON. The text is JSON again, with every
-- value as it was written, so that queries read it like `properties`. As with the columns
-- of 0003, stored events get theirs when they are merged next.
ALTER TABLE events ADD COLUMN IF NOT EXISTS p_custom String
    MATERIALIZED concat('{', arrayStringConcat(arrayMap(kv -> concat(toJSONString(kv.1), ':', kv.2),
        arrayFilter(kv -> NOT startsWith(kv.1, '$'), JSONExtractKeysAndValuesRaw(properties))), ','), '}')
    CODEC(ZSTD(1));
