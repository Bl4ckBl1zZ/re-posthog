-- Sessions, made from events, which stay the only truth: this can be thrown away and made
-- again at any time. Every insert into events adds rows here, and merges join them.
-- There are no counts and sums: the same event can come twice, late, and in any order, and
-- the result is the same. What deletes or changes stored events makes the sessions again
-- that it touched: see crates/core/src/sessions.rs.
-- A session has a row for each of its days and distinct ids, also over the end of a month.
CREATE TABLE IF NOT EXISTS sessions
(
    team_id Int64,
    -- 0 when the day is at most one away from that of the time in the session's id. 1 when
    -- it is further, as from a device with a wrong clock, and 2 when the id has no time.
    -- First in the order, so that queries read their days, and besides them only the rare
    -- rows that can be of any day.
    apart UInt8,
    day Date,
    -- cityHash64(session_id)
    session_key UInt64,
    distinct_id String CODEC(ZSTD(1)),
    session_id SimpleAggregateFunction(any, String) CODEC(ZSTD(1)),
    person_id SimpleAggregateFunction(any, UUID),
    started_at SimpleAggregateFunction(min, DateTime64(6, 'UTC')) CODEC(ZSTD(1)),
    ended_at SimpleAggregateFunction(max, DateTime64(6, 'UTC')) CODEC(ZSTD(1)),
    -- The `place` of each page view and screen: see the view.
    pages SimpleAggregateFunction(groupUniqArrayArray, Array(UInt64)) CODEC(ZSTD(1)),
    -- The first and the last of the page views. Different ones mean more than one.
    least_page SimpleAggregateFunction(min, Nullable(UInt64)) CODEC(ZSTD(1)),
    greatest_page SimpleAggregateFunction(max, Nullable(UInt64)) CODEC(ZSTD(1)),
    is_clicked SimpleAggregateFunction(max, Bool),
    -- What the first event has: the least by `place`, see the view. Empty text for what it does
    -- not have, also if a later event does. Not a state of argMin, here and below: that is read
    -- as a whole, and took 40 times longer than the one part of this that a query needs.
    first_event SimpleAggregateFunction(min, Tuple(place UInt64, domain String, utm_source String,
        utm_medium String, utm_campaign String, utm_term String, utm_content String, gclid String,
        fbclid String, gad_source String, ad_ids String)) CODEC(ZSTD(1)),
    -- The first and the last URL there is.
    entry_url SimpleAggregateFunction(min, Tuple(is_missing Bool, place UInt64, url String)) CODEC(ZSTD(1)),
    end_url SimpleAggregateFunction(max, Tuple(is_known Bool, place UInt64, url String)) CODEC(ZSTD(1)),
    -- Of the last event, or empty.
    click_url SimpleAggregateFunction(max, Tuple(place UInt64, url String)) CODEC(ZSTD(1))
)
ENGINE = AggregatingMergeTree
PARTITION BY toYYYYMM(least(greatest(day, toDate('2010-01-01')), toDate('2040-01-01')))
ORDER BY (team_id, apart, day, session_key, distinct_id)
SETTINGS fsync_after_insert = 1,
    fsync_part_directory = 1, min_compressed_bytes_to_fsync_after_merge = 1;

-- Sessions whose events are being changed or deleted, until they are made again.
CREATE TABLE IF NOT EXISTS sessions_changed
(
    team_id Int64,
    day Date,
    session_key UInt64,
    marked_at DateTime64(6, 'UTC') DEFAULT now64(6, 'UTC')
)
ENGINE = MergeTree
ORDER BY (day, team_id, session_key)
SETTINGS fsync_after_insert = 1, fsync_part_directory = 1;

-- A row when every event that was there before this table is in it. Until then, queries
-- read events.
CREATE TABLE IF NOT EXISTS sessions_ready
(
    ready_at DateTime64(6, 'UTC')
)
ENGINE = MergeTree
ORDER BY ready_at
SETTINGS fsync_after_insert = 1, fsync_part_directory = 1;

-- `place` is the order of events: the microseconds, then twelve bits of the uuid, so that
-- events of the same time always have the same order.
CREATE MATERIALIZED VIEW IF NOT EXISTS sessions_from_events TO sessions AS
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
    max(CAST((place, ifNull(p_external_click_url, '')), 'Tuple(place UInt64, url String)')) AS click_url
FROM events AS e
WHERE e.session_id != ''
GROUP BY team_id, apart, day, session_key, distinct_id;
