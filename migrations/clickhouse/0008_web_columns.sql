-- Properties that web analytics reads for every page view, as columns like those of
-- 0003: see there. The last one has the names of the ad ids that an event came with,
-- separated by commas, and is empty for most events. It reads the short p_custom, since the
-- names of all properties need much more memory than an insert may have.
ALTER TABLE events
    ADD COLUMN IF NOT EXISTS p_prev_pageview_pathname Nullable(String)
        MATERIALIZED JSONExtract(properties, '$prev_pageview_pathname', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_prev_pageview_duration Nullable(String)
        MATERIALIZED JSONExtract(properties, '$prev_pageview_duration', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_external_click_url Nullable(String)
        MATERIALIZED JSONExtract(properties, '$external_click_url', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_fbclid Nullable(String)
        MATERIALIZED JSONExtract(properties, 'fbclid', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_gad_source Nullable(String)
        MATERIALIZED JSONExtract(properties, 'gad_source', 'Nullable(String)') CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS p_ad_ids String
        MATERIALIZED arrayStringConcat(arrayFilter(name -> name IN
            ('gclid', 'gad_source', 'gclsrc', 'dclid', 'gbraid', 'wbraid', 'fbclid', 'msclkid',
             'twclid', 'li_fat_id', 'mc_cid', 'igshid', 'ttclid', '_kx', 'irclid'),
            JSONExtractKeys(p_custom)), ',') CODEC(ZSTD(1));
