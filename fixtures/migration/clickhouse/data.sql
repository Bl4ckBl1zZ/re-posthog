-- Synthetic rows that belong to ../postgres/data.sql. Merges are off, so duplicates stay visible as in a busy source.
SYSTEM STOP MERGES;
INSERT INTO infi_clickhouse_orm_migrations VALUES ('posthog.clickhouse.migrations', '0404_example_latest', '2026-12-01'), ('posthog.clickhouse.migrations', '9001_fork_only_change', '2026-12-02');

-- First version of a row that is written again below
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e01', '$pageview', '{"$current_url":"https://example.test/","plan":"free"}', '2026-03-01 10:00:00.123456', 1, 'alice', '', '2026-03-01 10:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{"plan":"free"}', 'full', '2026-03-01 10:00:02', '2026-03-01 10:00:02');
-- From before anon-1 was merged into alice: still has the old person
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e02', '$pageview', '{"$session_id":"session-a","$window_id":"win-1"}', '2026-03-01 09:00:00', 1, 'anon-1', '', '2026-03-01 09:00:01', 'cfa956a0-5af4-51c6-9ef5-cb3c80e09b69', '{}', 'full', '2026-03-01 09:00:02', '2026-03-01 09:00:02');
-- One uuid, three different keys: another event name, another day. PostHog counts all three
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e03', 'signup', '{}', '2026-03-01 23:59:59.999999', 1, 'alice', '', '2026-03-02 00:00:00', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 00:00:01', '2026-03-02 00:00:01'),
 ('00000000-0000-7000-8000-000000000e03', 'signup again', '{}', '2026-03-01 23:59:59.999999', 1, 'alice', '', '2026-03-02 00:00:00', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 00:00:01', '2026-03-02 00:00:01'),
 ('00000000-0000-7000-8000-000000000e03', 'signup', '{}', '2026-03-02 00:00:00', 1, 'alice', '', '2026-03-02 00:00:00', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 00:00:01', '2026-03-02 00:00:01');
-- Same content, different uuids: two events
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e04', 'purchase', '{"price":19.99,"$group_0":"acme"}', '2026-03-02 12:00:00', 1, 'alice', '', '2026-03-02 12:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 12:00:02', '2026-03-02 12:00:02'),
 ('00000000-0000-7000-8000-000000000e05', 'purchase', '{"price":19.99,"$group_0":"acme"}', '2026-03-02 12:00:00', 1, 'alice', '', '2026-03-02 12:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 12:00:02', '2026-03-02 12:00:02');
-- Null, nested, unicode, an escaped NUL, half a surrogate pair, a number above 2^53, one key twice
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e06', 'ünïcode 🦔', '{"nothing":null,"nested":{"a":[1,null,"x"]},"emoji":"🦔","nul":"a\\u0000b","half":"\\ud83d","big":9007199254740993,"twice":1,"twice":2,"empty":"","number":"1"}', '2026-03-02 13:00:00', 1, 'usér 🦔', '', '2026-03-02 13:00:01', '00000000-0000-4000-8000-000000000402', '{"name":"Zoë 🦔"}', 'full', '2026-03-02 13:00:02', '2026-03-02 13:00:02');
-- Not valid JSON
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e07', 'broken', '{"cut":"of', '2026-03-02 14:00:00', 1, 'alice', '', '2026-03-02 14:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 14:00:02', '2026-03-02 14:00:02');
-- No person
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e08', '$pageview', '{"$process_person_profile":false}', '2026-03-02 15:00:00', 1, 'visitor-1', '', '2026-03-02 15:00:01', '00000000-0000-4000-8000-000000000499', '{}', 'propertyless', '2026-03-02 15:00:02', '2026-03-02 15:00:02');
-- The deleted person came back two months after the delete of 1 January, and has the same uuid again: must be copied
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e09', '$pageview', '{}', '2026-03-02 16:00:00', 1, 'erased', '', '2026-03-02 16:00:01', '00000000-0000-4000-8000-000000000403', '{"email":"erased@customer.test"}', 'full', '2026-03-02 16:00:02', '2026-03-02 16:00:02');
-- Clocks that were wrong
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e10', '$pageview', '{}', '1970-01-01 00:00:00', 1, 'alice', '', '2026-03-02 17:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 17:00:02', '2026-03-02 17:00:02'),
 ('00000000-0000-7000-8000-000000000e11', '$pageview', '{}', '2035-06-01 00:00:00', 1, 'alice', '', '2026-03-02 17:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 17:00:02', NULL);
-- Autocapture. The text has quotes, a colon and a semicolon, and ends in a backslash
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e12', '$autocapture', '{"$event_type":"click"}', '2026-03-02 18:00:00', 1, 'alice', 'a.btn.md:flex:attr__data-id="7"href="/x;y"nth-child="1"nth-of-type="1"text="Sign \\"up\\": now;\\\\";div:nth-child="2"nth-of-type="2"', '2026-03-02 18:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 18:00:02', '2026-03-02 18:00:02');
-- AI event: prompt and answer are only in sharded_ai_events
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e13', '$ai_generation', '{"$ai_trace_id":"trace-1","$ai_model":"example-model","$ai_input_tokens":12}', '2026-03-02 19:00:00', 1, 'alice', '', '2026-03-02 19:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 19:00:02', '2026-03-02 19:00:02'),
 ('00000000-0000-7000-8000-000000000e14', '$exception', '{"$exception_list":[{"type":"Error","value":"boom"}],"$exception_fingerprint":"fp-1","$exception_issue_id":"00000000-0000-4000-8000-000000000801"}', '2026-03-02 20:00:00', 1, 'alice', '', '2026-03-02 20:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 20:00:02', '2026-03-02 20:00:02');
-- Second environment, and a team that is to be deleted
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e15', '$pageview', '{}', '2026-03-02 10:00:00', 2, 'alice', '', '2026-03-02 10:00:01', '20c26c94-d3ad-5703-96d6-27c0878c783e', '{}', 'full', '2026-03-02 10:00:02', '2026-03-02 10:00:02'),
 ('00000000-0000-7000-8000-000000000e16', '$pageview', '{}', '2026-03-02 10:00:00', 3, 'x', '', '2026-03-02 10:00:01', '00000000-0000-4000-8000-000000000498', '{}', 'full', '2026-03-02 10:00:02', '2026-03-02 10:00:02');
-- The first row again, with other content and a higher _timestamp: this one counts
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e01', '$pageview', '{"$current_url":"https://example.test/","plan":"pro"}', '2026-03-01 10:00:00.123456', 1, 'alice', '', '2026-03-01 10:00:01', 'a6e21b41-7154-5e34-ae20-47017c663318', '{"plan":"pro"}', 'full', '2026-03-01 10:05:00', '2026-03-01 10:05:00');
-- Happened on 1 March, arrived ten days later
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e17', '$pageview', '{"late":true}', '2026-03-01 08:00:00', 1, 'alice', '', '2026-03-11 08:00:00', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-11 08:00:01', '2026-03-11 08:00:01');
-- Outside the range of the type Date: toDate() gives 2129-11-05 and 2020-07-27
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e18', '$pageview', '{}', '1950-06-01 00:00:00', 1, 'alice', '', '2026-03-02 17:00:02', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 17:00:02', '2026-03-02 17:00:02'),
 ('00000000-0000-7000-8000-000000000e19', '$pageview', '{}', '2200-01-01 05:00:00', 1, 'alice', '', '2026-03-02 17:00:02', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-03-02 17:00:02', '2026-03-02 17:00:02');
-- The deleted person before the delete: must not be copied. The second row is older than the column inserted_at
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e20', '$pageview', '{}', '2025-12-20 10:00:00', 1, 'erased', '', '2025-12-20 10:00:02', '00000000-0000-4000-8000-000000000403', '{}', 'full', '2025-12-20 10:00:02', '2025-12-20 10:00:02'),
 ('00000000-0000-7000-8000-000000000e21', '$pageview', '{}', '2025-12-21 10:00:00', 1, 'erased', '', '2025-12-21 10:00:02', '00000000-0000-4000-8000-000000000403', '{}', 'full', '2025-12-21 10:00:02', NULL);
-- The same person: happened before the delete, but arrived after it. PostHog keeps this one
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e22', '$pageview', '{}', '2025-12-22 10:00:00', 1, 'erased', '', '2026-01-05 10:00:00', '00000000-0000-4000-8000-000000000403', '{}', 'full', '2026-01-05 10:00:00', '2026-01-05 10:00:00');
-- Stored with another person. The first id was merged into the deleted person before the delete, the second one after it
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e23', '$pageview', '{}', '2025-12-23 10:00:00', 1, 'erased-anon', '', '2025-12-23 10:00:02', '00000000-0000-4000-8000-000000000410', '{}', 'full', '2025-12-23 10:00:02', '2025-12-23 10:00:02'),
 ('00000000-0000-7000-8000-000000000e24', '$pageview', '{}', '2025-12-24 10:00:00', 1, 'merged-later', '', '2025-12-24 10:00:02', '00000000-0000-4000-8000-000000000411', '{}', 'full', '2025-12-24 10:00:02', '2025-12-24 10:00:02');
-- Deleted one by one: e25 by posthog_asyncdeletion type 5, although it arrived after the request. The others are in adhoc_events_deletion: e26 and e29 count, e27 was taken back, e28 arrived after the request
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000e25', '$pageview', '{}', '2025-12-25 10:00:00', 1, 'alice', '', '2026-01-02 10:00:00', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-01-02 10:00:00', '2026-01-02 10:00:00'),
 ('00000000-0000-7000-8000-000000000e26', '$pageview', '{}', '2025-12-26 10:00:00', 1, 'alice', '', '2025-12-26 10:00:02', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2025-12-26 10:00:02', '2025-12-26 10:00:02'),
 ('00000000-0000-7000-8000-000000000e27', '$pageview', '{}', '2025-12-27 10:00:00', 1, 'alice', '', '2025-12-27 10:00:02', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2025-12-27 10:00:02', '2025-12-27 10:00:02'),
 ('00000000-0000-7000-8000-000000000e28', '$pageview', '{}', '2025-12-28 10:00:00', 1, 'alice', '', '2026-01-02 10:00:00', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2026-01-02 10:00:00', '2026-01-02 10:00:00'),
 ('00000000-0000-7000-8000-000000000e29', '$pageview', '{}', '2025-12-29 10:00:00', 1, 'alice', '', '2025-12-29 10:00:02', 'a6e21b41-7154-5e34-ae20-47017c663318', '{}', 'full', '2025-12-29 10:00:02', NULL);
INSERT INTO adhoc_events_deletion (team_id, uuid, created_at, deleted_at, is_deleted) VALUES
 (1, '00000000-0000-7000-8000-000000000e26', '2026-01-01 00:00:00', '2026-01-01 00:00:00', 0), (1, '00000000-0000-7000-8000-000000000e27', '2026-01-01 00:00:00', '2026-01-01 00:00:00', 0),
 (1, '00000000-0000-7000-8000-000000000e28', '2026-01-01 00:00:00', '2026-01-01 00:00:00', 0), (1, '00000000-0000-7000-8000-000000000e29', '2026-01-01 00:00:00', '2026-01-01 00:00:00', 0);
INSERT INTO adhoc_events_deletion (team_id, uuid, created_at, deleted_at, is_deleted) VALUES (1, '00000000-0000-7000-8000-000000000e27', '2026-01-01 00:00:00', now(), 1);

-- Team 2 while events are mirrored (target.sql has our side). The cut-off C is 2026-04-02 12:00.
-- From us. f01 has our key with the time cut to milliseconds. The others have another key: f02 cookieless, f03 a name cut at 200 UTF-16 units, f04 renamed by a transformation. f05 is missing at our side
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000f01', '$pageview', '{"$mirrored_by":"fixture-1"}', '2026-04-02 09:00:00.123', 2, 'bob', '', '2026-04-02 09:00:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 09:00:02', '2026-04-02 09:00:02'),
 ('00000000-0000-7000-8000-000000000f02', '$pageview', '{"$mirrored_by":"fixture-1","$cookieless_mode":true}', '2026-04-02 09:01:00', 2, 'cookieless_AAAAAAAAAAAAAAAAAAAAAA', '', '2026-04-02 09:01:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 09:01:02', '2026-04-02 09:01:02'),
 ('00000000-0000-7000-8000-000000000f03', '🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔🦔', '{"$mirrored_by":"fixture-1"}', '2026-04-02 09:02:00', 2, 'bob', '', '2026-04-02 09:02:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 09:02:02', '2026-04-02 09:02:02'),
 ('00000000-0000-7000-8000-000000000f04', 'order_done', '{"$mirrored_by":"fixture-1"}', '2026-04-02 09:03:00', 2, 'bob', '', '2026-04-02 09:03:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 09:03:02', '2026-04-02 09:03:02'),
 ('00000000-0000-7000-8000-000000000f05', '$pageview', '{"$mirrored_by":"fixture-1"}', '2026-04-02 09:04:00', 2, 'bob', '', '2026-04-02 09:04:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 09:04:02', '2026-04-02 09:04:02');
-- From clients that still used the old address. f07 and f08 waited in the queue of the old instance until after C. f09 has a marker that is not ours. f10 was sent to both sides around midnight
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000f06', '$pageview', '{}', '2026-04-02 11:59:00', 2, 'carol', '', '2026-04-02 11:59:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 11:59:02', '2026-04-02 11:59:02'),
 ('00000000-0000-7000-8000-000000000f07', '$pageview', '{}', '2026-04-02 11:59:30', 2, 'carol', '', '2026-04-02 12:07:00', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 12:07:00', '2026-04-02 12:07:00'),
 ('00000000-0000-7000-8000-000000000f08', '$pageview', '{}', '2026-04-02 11:59:40', 2, 'carol', '', '2026-04-02 12:08:00', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 12:08:00', NULL),
 ('00000000-0000-7000-8000-000000000f09', '$pageview', '{"$mirrored_by":"someone else"}', '2026-04-02 11:00:00', 2, 'carol', '', '2026-04-02 11:00:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 11:00:02', '2026-04-02 11:00:02'),
 ('00000000-0000-7000-8000-000000000f10', '$pageview', '{}', '2026-04-02 00:00:00.100', 2, 'carol', '', '2026-04-02 00:00:02', '00000000-0000-4000-8000-000000000420', '{}', 'full', '2026-04-02 00:00:02', '2026-04-02 00:00:02');

-- Team 4: verify_db.py adds rows to it while it reads
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain, created_at, person_id, person_properties, person_mode, _timestamp, inserted_at) VALUES
 ('00000000-0000-7000-8000-000000000a01', '$pageview', '{}', '2026-05-01 10:00:00', 4, 'dave', '', '2026-05-01 10:00:02', '00000000-0000-4000-8000-000000000431', '{}', 'full', '2026-05-01 10:00:02', '2026-05-01 10:00:02'),
 ('00000000-0000-7000-8000-000000000a02', '$pageview', '{}', '2026-05-02 10:00:00', 4, 'erin', '', '2026-05-02 10:00:02', '00000000-0000-4000-8000-000000000432', '{}', 'full', '2026-05-02 10:00:02', '2026-05-02 10:00:02'),
 ('00000000-0000-7000-8000-000000000a03', '$pageview', '{}', '2026-05-03 10:00:00', 4, 'frank', '', '2026-05-03 10:00:02', '00000000-0000-4000-8000-000000000433', '{}', 'full', '2026-05-03 10:00:02', '2026-05-03 10:00:02');
INSERT INTO person_distinct_id_overrides (team_id, distinct_id, person_id, is_deleted, version, _timestamp) VALUES
 (4, 'erin', '00000000-0000-4000-8000-000000000441', 0, 1, '2026-05-02 11:00:00'), (4, 'frank', '00000000-0000-4000-8000-000000000442', 0, 1, '2026-05-02 11:00:00');

-- The override of anon-1 was never written back into events. The second one was taken back
INSERT INTO person_distinct_id_overrides (team_id, distinct_id, person_id, is_deleted, version) VALUES (1, 'anon-1', 'a6e21b41-7154-5e34-ae20-47017c663318', 0, 1), (1, 'copy', 'a6e21b41-7154-5e34-ae20-47017c663318', 0, 1);
INSERT INTO person_distinct_id_overrides (team_id, distinct_id, person_id, is_deleted, version) VALUES (1, 'copy', 'a6e21b41-7154-5e34-ae20-47017c663318', 1, 2);
INSERT INTO person_distinct_id_overrides (team_id, distinct_id, person_id, is_deleted, version, _timestamp) VALUES
 (1, 'erased-anon', '00000000-0000-4000-8000-000000000403', 0, 1, '2025-12-25 00:00:00'), (1, 'merged-later', '00000000-0000-4000-8000-000000000403', 0, 1, '2026-02-01 00:00:00');
INSERT INTO person (id, created_at, team_id, properties, is_identified, is_deleted, version) VALUES
 ('a6e21b41-7154-5e34-ae20-47017c663318', '2025-01-01', 1, '{"plan":"free"}', 1, 0, 2), ('00000000-0000-4000-8000-000000000403', '2025-01-03', 1, '{}', 0, 1, 101);
INSERT INTO person (id, created_at, team_id, properties, is_identified, is_deleted, version) VALUES ('a6e21b41-7154-5e34-ae20-47017c663318', '2025-01-01', 1, '{"email":"alice@customer.test","plan":"pro"}', 1, 0, 3);
INSERT INTO groups (group_type_index, group_key, created_at, team_id, group_properties, _timestamp) VALUES (0, 'acme', '2025-01-01', 1, '{"name":"Acme","size":5}', '2025-01-02 00:00:00');
-- Version 7 is current. Version 6 is left over
INSERT INTO cohortpeople VALUES ('a6e21b41-7154-5e34-ae20-47017c663318', 1, 1, 1, 7), ('00000000-0000-4000-8000-000000000402', 1, 1, 1, 6);
INSERT INTO person_static_cohort (id, person_id, cohort_id, team_id, _timestamp) VALUES
 ('00000000-0000-4000-8000-000000000901', 'a6e21b41-7154-5e34-ae20-47017c663318', 3, 1, '2025-01-01 00:00:00'), ('00000000-0000-4000-8000-000000000902', 'a6e21b41-7154-5e34-ae20-47017c663318', 3, 1, '2025-01-02 00:00:00'), ('00000000-0000-4000-8000-000000000903', '00000000-0000-4000-8000-000000000402', 3, 1, '2025-01-01 00:00:00');
INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, person_id, properties, trace_id, input, output_choices, _timestamp) VALUES
 ('00000000-0000-7000-8000-000000000e13', '$ai_generation', '2026-03-02 19:00:00', 1, 'alice', 'a6e21b41-7154-5e34-ae20-47017c663318', '{"$ai_trace_id":"trace-1","$ai_model":"example-model","$ai_input_tokens":12}', 'trace-1',
  '[{"role":"user","content":"Hëllo"},{"role":"user","content":"phaiblob://v1/sha256/2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae?mime=image%2Fpng&size=3"}]', '"plain text"', '2026-03-02 19:00:02');
-- The rows of ../recordings/expected.json: one insert per flush, not in order
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-a', 1, 'alice', fromUnixTimestamp64Milli(1760000120000, 'UTC'), fromUnixTimestamp64Milli(1760000120000, 'UTC'), [fromUnixTimestamp64Milli(1760000120000, 'UTC')], [fromUnixTimestamp64Milli(1760000120000, 'UTC')], ['s3://posthog/session_recordings/30d/1760000129000-00000000000000cc?range=bytes=0-94'], 1, 30, 0;
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-a', 1, 'alice', fromUnixTimestamp64Milli(1760000000000, 'UTC'), fromUnixTimestamp64Milli(1760000000500, 'UTC'), [fromUnixTimestamp64Milli(1760000000000, 'UTC')], [fromUnixTimestamp64Milli(1760000000500, 'UTC')], ['s3://posthog/session_recordings/30d/1760000009000-00000000000000aa?range=bytes=298-786'], 1, 30, 0;
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-b', 1, 'alice', fromUnixTimestamp64Milli(1760000000005, 'UTC'), fromUnixTimestamp64Milli(1760000000006, 'UTC'), [fromUnixTimestamp64Milli(1760000000005, 'UTC')], [fromUnixTimestamp64Milli(1760000000006, 'UTC')], ['s3://posthog/session_recordings/30d/1760000009000-00000000000000aa?range=bytes=0-297'], 1, 30, 0;
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-a', 1, 'alice', fromUnixTimestamp64Milli(1760000060000, 'UTC'), fromUnixTimestamp64Milli(1760000060200, 'UTC'), [fromUnixTimestamp64Milli(1760000060000, 'UTC')], [fromUnixTimestamp64Milli(1760000060200, 'UTC')], ['s3://posthog/session_recordings/30d/1760000069000-00000000000000bb?range=bytes=0-530'], 1, 30, 0;
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-lost', 1, 'alice', fromUnixTimestamp64Milli(1760000000000, 'UTC'), fromUnixTimestamp64Milli(1760000000000, 'UTC'), [fromUnixTimestamp64Milli(1760000000000, 'UTC')], [fromUnixTimestamp64Milli(1760000000000, 'UTC')], ['s3://posthog/session_recordings/30d/1760000000000-00000000000000dd?range=bytes=0-99'], 1, 30, 0;
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-v1', 1, 'alice', fromUnixTimestamp64Milli(1760000000000, 'UTC'), fromUnixTimestamp64Milli(1760000060200, 'UTC'), [], [], [], 1, 30, 0;
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-erased', 1, 'erased', fromUnixTimestamp64Milli(1760000000000, 'UTC'), fromUnixTimestamp64Milli(1760000000000, 'UTC'), [fromUnixTimestamp64Milli(1760000000000, 'UTC')], [fromUnixTimestamp64Milli(1760000000000, 'UTC')], ['s3://posthog/session_recordings/30d/1760000000000-00000000000000ee?range=bytes=0-99'], 1, 30, 0;
-- Its delete is a row of its own, dated on the day of the delete
INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, block_urls, event_count, retention_period_days, is_deleted)
SELECT 'session-erased', 1, '', toDateTime64('2025-10-25 12:00:00', 6, 'UTC'), toDateTime64('2025-10-25 12:00:00', 6, 'UTC'), [], [], [], 0, NULL, 1;
INSERT INTO fork_only_table VALUES ('unknown to PostHog');
