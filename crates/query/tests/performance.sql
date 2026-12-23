INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, properties, elements_chain, person_id, person_created_at, person_properties, person_mode, group_0, session_id, historical_migration, version)
WITH cityHash64(number) AS h, cityHash64(number, 1) AS h1, cityHash64(number, 2) AS h2, intDiv(h, 7) % 200000 AS person,
 toDateTime64('2024-01-01 00:00:00', 6, 'UTC') + toIntervalSecond(h2 % (90 * 86400)) AS ts,
 ['/','/pricing','/docs','/blog','/login','/signup','/app/dashboard','/app/settings'][1 + h1 % 8] AS path
SELECT {team:Int64}, reinterpretAsUUID(concat(reinterpretAsFixedString(h), reinterpretAsFixedString(h1))),
 ['$pageview','$pageview','$pageview','$pageview','$autocapture','$autocapture','$autocapture','$pageleave','signed up','purchase'][1 + h % 10],
 concat('user-', toString(person)), ts, ts + 1,
 concat('{"$os":"', ['Windows','Mac OS X','iOS','Android','Linux'][1 + h1 % 5], '","$os_version":"', toString(h1 % 17), '","$browser":"', ['Chrome','Safari','Firefox','Edge'][1 + h2 % 4],
  '","$browser_version":', toString(100 + h1 % 30), ',"$device_type":"', ['Desktop','Mobile','Tablet'][1 + h1 % 3], '","$current_url":"https://example.com', path, '?ref=', toString(h1 % 5000), '","$host":"example.com","$pathname":"', path,
  '","$screen_height":', toString(700 + h1 % 700), ',"$screen_width":', toString(1000 + h2 % 1500), ',"$viewport_height":', toString(600 + h1 % 700), ',"$viewport_width":', toString(900 + h2 % 1500),
  ',"$lib":"web","$lib_version":"1.300.1","$insert_id":"', lower(hex(h)), '","$time":', toString(toUnixTimestamp(ts)), '.123,"distinct_id":"user-', toString(person), '","$device_id":"', lower(hex(h1)), '-', lower(hex(h2)),
  '","$session_id":"', toString(intDiv(h2, 1000) % 1000000), '","$window_id":"', lower(hex(h1 % 100000)), '","$referrer":"$direct","$referring_domain":"', ['$direct','www.google.com','t.co','github.com'][1 + h2 % 4],
  '","$geoip_country_code":"', ['US','DE','FR','GB','IN','BR'][1 + person % 6], '","$geoip_city_name":"City ', toString(person % 300), '","utm_source":', if(h1 % 4 = 0, '"newsletter"', 'null'), ',"price":', toString(h2 % 10000 / 100), ',"is_member":', if(h1 % 2 = 0, 'true', 'false'), ',"plan":"', ['free','pro','team'][1 + person % 3], '"}'),
 '', toUUID(concat('00000000-0000-4000-8000-', leftPad(hex(person), 12, '0'))), toDateTime64('2023-12-01 00:00:00', 3, 'UTC'), concat('{"email":"user-', toString(person), '@example.com","plan":"', ['free','pro','team'][1 + person % 3], '"}'),
 'full', concat('org-', toString(person % 5000)), toString(intDiv(h2, 1000) % 1000000), 0, 1
FROM numbers({from:UInt64}, {count:UInt64})
