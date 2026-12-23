INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, properties, elements_chain, person_id, person_created_at, person_properties, person_mode, group_0, session_id, historical_migration, version,
 p_current_url, p_pathname, p_host, p_referring_domain, p_browser, p_os, p_device_type, p_lib, p_geoip_country_code, p_geoip_city_name, p_utm_source, p_window_id, p_event_type, p_custom,
 p_prev_pageview_pathname, p_prev_pageview_duration, p_external_click_url, p_fbclid, p_gad_source, p_ad_ids, p_raw_user_agent, p_dollar)
-- Sessions of 12 events, in the order of their time, so that a batch has few months.
-- Some persons come often and most of them rarely.
WITH intDiv(number, 12) AS session, number % 12 AS place,
 cityHash64(number, 7) AS h1, cityHash64(number, 8) AS h2, cityHash64(session, 9) AS hs,
 toUInt64(500000 * pow((hs % 1000003) / 1000003, 1.5)) AS person,
 {start:UInt32} + intDiv(session * {seconds:UInt64}, intDiv({total:UInt64}, 12)) + hs % 3600 AS begun,
 toDateTime64(begun + place * (5 + hs % 80), 6, 'UTC') AS ts,
 -- A UUID of version 7 begins with the time in milliseconds, as those of the SDKs.
 lower(leftPad(hex(begun * 1000 + hs % 1000), 12, '0')) AS since, lower(leftPad(hex(hs), 16, '0')) AS dice,
 concat(substring(since, 1, 8), '-', substring(since, 9, 4), '-7', substring(dice, 1, 3), '-a', substring(dice, 4, 3), '-', substring(dice, 5, 12)) AS session_text,
 multiIf(h1 % 300 = 0, 'signed up', h1 % 60 = 1, 'purchase', h1 % 20 = 2, '$feature_flag_called', place = 11, '$pageleave', h1 % 10 < 5, '$pageview', h1 % 10 < 8, '$autocapture', 'item viewed') AS name,
 if(h2 % 4 = 0, concat('/product/', toString(h2 % 2000)), concat('/', ['', 'pricing', 'docs', 'blog', 'login', 'signup', 'app', 'app/settings', 'app/reports', 'cart'][1 + h2 % 10])) AS path,
 concat('https://example.com', path) AS url,
 ['Chrome','Chrome','Safari','Firefox','Edge'][1 + hs % 5] AS browser, ['Windows','Mac OS X','iOS','Android','Linux'][1 + person % 5] AS os,
 ['Desktop','Mobile','Tablet'][1 + person % 3] AS device, ['US','DE','FR','GB','IN','BR','JP','ES'][1 + person % 8] AS country,
 ['$direct','www.google.com','t.co','github.com'][1 + hs % 4] AS referrer, lower(hex(hs)) AS window_id, ['free','free','free','pro','team'][1 + person % 5] AS plan,
 if(hs % 4 = 0, ['newsletter','ads','partner'][1 + hs % 3], NULL) AS utm
SELECT {team:Int64}, reinterpretAsUUID(concat(reinterpretAsFixedString(h2), reinterpretAsFixedString(h1))), name, concat('user-', toString(person)), ts, ts + 1,
 concat('{"$os":"', os, '","$os_version":"', toString(person % 17), '","$browser":"', browser, '","$browser_version":', toString(100 + hs % 30), ',"$device_type":"', device, '","$current_url":"', url,
  '","$host":"example.com","$pathname":"', path, '","$screen_height":', toString(700 + person % 700), ',"$screen_width":', toString(1000 + person % 1500), ',"$viewport_height":', toString(600 + person % 700), ',"$viewport_width":', toString(900 + person % 1500),
  ',"$lib":"web","$lib_version":"1.300.1","$insert_id":"', lower(hex(h1)), '","$time":', toString(toUnixTimestamp(ts)), '.123,"distinct_id":"user-', toString(person), '","$device_id":"', lower(hex(cityHash64(person))),
  '","$session_id":"', session_text, '","$window_id":"', window_id, '","$referrer":"', referrer, '","$referring_domain":"', referrer, '","$raw_user_agent":"Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/', toString(100 + hs % 30), '.0.0.0 Safari/537.36',
  '","$timezone":"Europe/Berlin","$browser_language":"en-US","$geoip_country_code":"', country, '","$geoip_city_name":"City ', toString(person % 300), '","$geoip_latitude":', toString(person % 90), '.25,"$geoip_longitude":', toString(person % 180), '.75',
  if(utm IS NULL, '', concat(',"utm_source":"', ifNull(utm, ''), '"')), if(name = 'purchase', concat(',"price":', toString(h2 % 10000 / 100)), ''), ',"plan":"', plan, '","is_member":', if(person % 2 = 0, 'true', 'false'), '}'),
 if(name = '$autocapture', 'button.primary:attr__class="primary"nth-child="1"nth-of-type="1"text="Buy";div:nth-child="2"nth-of-type="1"', ''),
 toUUID(concat('00000000-0000-4000-8000-', leftPad(hex(person), 12, '0'))), toDateTime64({start:UInt32} + cityHash64(person) % {seconds:UInt64}, 3, 'UTC'),
 concat('{"email":"user-', toString(person), '@example.com","plan":"', plan, '"}'), 'full', concat('org-', toString(person % 5000)), session_text, 0, 1,
 url, path, 'example.com', referrer, browser, os, device, 'web', country, concat('City ', toString(person % 300)), utm, window_id, if(name = '$autocapture', 'click', NULL),
 concat('{"distinct_id":"user-', toString(person), '"', if(utm IS NULL, '', concat(',"utm_source":"', ifNull(utm, ''), '"')),
  if(name = 'purchase', concat(',"price":', toString(h2 % 10000 / 100)), ''), ',"plan":"', plan, '","is_member":', if(person % 2 = 0, 'true', 'false'), '}'),
 NULL, NULL, NULL, NULL, NULL, '',
 concat('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/', toString(100 + hs % 30), '.0.0.0 Safari/537.36'),
 concat('{"$os_version":"', toString(person % 17), '","$browser_version":', toString(100 + hs % 30), ',"$screen_height":', toString(700 + person % 700), ',"$screen_width":', toString(1000 + person % 1500), ',"$viewport_height":', toString(600 + person % 700), ',"$viewport_width":', toString(900 + person % 1500),
  ',"$lib_version":"1.300.1","$referrer":"', referrer, '","$geoip_latitude":', toString(person % 90), '.25,"$geoip_longitude":', toString(person % 180), '.75}')
FROM numbers({from:UInt64}, {count:UInt64})
SETTINGS insert_allow_materialized_columns = 1, max_partitions_per_insert_block = 0
