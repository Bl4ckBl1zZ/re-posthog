-- How many page views, clicks, screens and URLs a session has. Not as numbers, since the same event
-- can come twice, late, and in any order: these are the sets of its events, and what counts is
-- their size. An event is what `events` keeps one row of: its day, distinct id, uuid and name.
-- With 64 bits, two events of a session are not taken for one.
ALTER TABLE sessions
    ADD COLUMN IF NOT EXISTS views SimpleAggregateFunction(groupUniqArrayArray, Array(UInt64)) CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS clicks SimpleAggregateFunction(groupUniqArrayArray, Array(UInt64)) CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS screens SimpleAggregateFunction(groupUniqArrayArray, Array(UInt64)) CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS urls SimpleAggregateFunction(groupUniqArrayArray, Array(UInt64)) CODEC(ZSTD(1));

-- Rows from before are without them until a job has filled them: see crates/persons/src/sessions.rs.
-- Then there is a row with `has_counts`, and queries read them.
ALTER TABLE sessions_ready ADD COLUMN IF NOT EXISTS has_counts Bool DEFAULT false;

-- The same as in 0013, with the new columns at the end. The view is never away.
ALTER TABLE sessions_from_events MODIFY QUERY
WITH bitShiftLeft(toUInt64(greatest(toUnixTimestamp64Micro(timestamp), 0)), 12)
    + cityHash64(uuid) % 4096 AS place
SELECT
    team_id,
    multiIf(substring(e.session_id, 15, 1) != '7', 2,
        abs(dateDiff('day', UUIDv7ToDateTime(toUUIDOrZero(e.session_id), 'UTC'), timestamp)) > 1, 1, 0) AS apart,
    toDate(timestamp) AS day,
    cityHash64(e.session_id) AS session_key,
    distinct_id,
    any(e.session_id) AS session_id,
    any(e.person_id) AS person_id,
    min(timestamp) AS started_at,
    max(timestamp) AS ended_at,
    groupUniqArrayIf(place, event IN ('$pageview', '$screen')) AS pages,
    minIf(toNullable(place), event = '$pageview') AS least_page,
    maxIf(toNullable(place), event = '$pageview') AS greatest_page,
    max(event = '$autocapture') AS is_clicked,
    min(CAST((place, ifNull(p_referring_domain, ''), ifNull(p_utm_source, ''), ifNull(p_utm_medium, ''),
        ifNull(p_utm_campaign, ''), ifNull(p_utm_term, ''), ifNull(p_utm_content, ''), ifNull(p_gclid, ''),
        ifNull(p_fbclid, ''), ifNull(p_gad_source, ''), p_ad_ids),
        'Tuple(place UInt64, domain String, utm_source String, utm_medium String, utm_campaign String, utm_term String, utm_content String, gclid String, fbclid String, gad_source String, ad_ids String)')) AS first_event,
    min(CAST((isNull(p_current_url), place, ifNull(p_current_url, '')),
        'Tuple(is_missing Bool, place UInt64, url String)')) AS entry_url,
    max(CAST((isNotNull(p_current_url), place, ifNull(p_current_url, '')),
        'Tuple(is_known Bool, place UInt64, url String)')) AS end_url,
    max(CAST((place, ifNull(p_external_click_url, '')), 'Tuple(place UInt64, url String)')) AS click_url,
    groupUniqArrayIf(cityHash64(toDate(timestamp), distinct_id, uuid), event = '$pageview') AS views,
    groupUniqArrayIf(cityHash64(toDate(timestamp), distinct_id, uuid), event = '$autocapture') AS clicks,
    groupUniqArrayIf(cityHash64(toDate(timestamp), distinct_id, uuid), event = '$screen') AS screens,
    groupUniqArrayIf(cityHash64(assumeNotNull(p_current_url)), isNotNull(p_current_url)) AS urls
FROM events AS e
WHERE e.session_id != ''
GROUP BY team_id, apart, day, session_key, distinct_id;
