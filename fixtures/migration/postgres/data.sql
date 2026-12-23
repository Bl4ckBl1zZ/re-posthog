-- Synthetic rows. Team 1 is a project with a second environment (team 2). Team 3 belongs to another organisation.
BEGIN;
INSERT INTO django_migrations (app, name, applied) VALUES
  ('posthog', '1051_backfill_holdout_format', '2026-01-01Z'), ('posthog', '1078_backfill_feature_enrollment_fix', '2026-01-02Z'),
  ('posthog', '1471_example_latest', '2026-12-01Z'), ('posthog', '9001_fork_only_change', '2026-12-02Z');
INSERT INTO posthog_organization VALUES
  ('00000000-0000-4000-8000-00000000000a', 'Example Org', 'example-org', '2023-01-01Z', false, false, NULL),
  ('00000000-0000-4000-8000-00000000000b', 'Öther ørg 🦔', 'other-org', '2024-01-01Z', NULL, true, true);
INSERT INTO posthog_project VALUES
  (1, '00000000-0000-4000-8000-00000000000a', 'Shop', '2023-01-01Z'), (3, '00000000-0000-4000-8000-00000000000b', 'Leaving', '2024-01-01Z');
INSERT INTO posthog_team (id, uuid, organization_id, project_id, parent_team_id, api_token, secret_api_token, name, timezone, test_account_filters, modifiers, created_at, fork_only_setting) VALUES
  (1, '00000000-0000-4000-8000-000000000101', '00000000-0000-4000-8000-00000000000a', 1, NULL, 'phc_' || 'FixtureProjectTokenOne', 'phs_' || 'FixtureOldPlainSecret', 'Shop', 'Pacific/Auckland',
   '[{"key": "email", "type": "person", "value": "@example.test", "operator": "not_icontains"}]', NULL, '2023-01-01Z', 'fork value'),
  -- A child environment. Its token is an old one without prefix
  (2, '00000000-0000-4000-8000-000000000102', '00000000-0000-4000-8000-00000000000a', 1, 1, 'OldFixtureTokenWithoutAnyPrefixAtAll000000', NULL, 'Shop staging', 'UTC', '[]',
   '{"personsOnEventsMode": "person_id_override_properties_on_events"}', '2024-01-01Z', NULL),
  (3, '00000000-0000-4000-8000-000000000103', '00000000-0000-4000-8000-00000000000b', 3, NULL, 'phc_' || 'FixtureProjectTokenThree', NULL, 'Leaving', 'UTC', '[]', NULL, '2024-01-01Z', NULL);
INSERT INTO posthog_user VALUES
  (1, '00000000-0000-4000-8000-000000000201', 'owner@example.test', 'pbkdf2_sha256$1500000$fixturesaltAAAA$TS/uYpTFx0Cc6AmUZkZNUO8W9sbz0wPrNzj6wXvnf3o=', 'Owner', true, true, 'u1', '2023-01-01Z'),
  (2, '00000000-0000-4000-8000-000000000202', 'member@example.test', 'pbkdf2_sha256$260000$fixturesaltAAAA$RBfCfGPEVhwQqh18gmNFOnb0/pYN6ROKzNi6QT+egmY=', 'Member', true, NULL, 'u2', '2023-02-01Z'),
  (3, '00000000-0000-4000-8000-000000000203', 'sso@example.test', '!FixtureUnusablePasswordXXXXXXXXXXXXXXXXXXX', 'Social', true, true, 'u3', '2023-03-01Z'),
  (4, '00000000-0000-4000-8000-000000000204', 'gone@example.test', 'pbkdf2_sha1$260000$fixturesaltCCCC$xVHjH2TWc1597QYUMqSQFREoolg=', 'Gone', false, true, 'u4', '2023-04-01Z'),
  -- Differs from user 2 only by case
  (5, '00000000-0000-4000-8000-000000000205', 'Member@Example.test', 'argon2$argon2id$v=19$m=102400,t=2,p=8$Zml4dHVyZXNhbHRERERE$oeDqiFDjOBAPoFBnq5oLQwyHyWKDDPdxtYNc43vtdR4', 'Twin', true, false, 'u5', '2023-05-01Z');
INSERT INTO posthog_organizationmembership VALUES
  ('00000000-0000-4000-8000-000000000301', '00000000-0000-4000-8000-00000000000a', 1, 15, '2023-01-01Z'),
  ('00000000-0000-4000-8000-000000000302', '00000000-0000-4000-8000-00000000000a', 2, 1, '2023-02-01Z'),
  ('00000000-0000-4000-8000-000000000303', '00000000-0000-4000-8000-00000000000a', 3, 8, '2023-03-01Z'),
  ('00000000-0000-4000-8000-000000000304', '00000000-0000-4000-8000-00000000000b', 1, 15, '2024-01-01Z');
INSERT INTO posthog_organizationinvite VALUES
  ('00000000-0000-4000-8000-000000000311', '00000000-0000-4000-8000-00000000000a', 'new@example.test', 1, '[{"id": 1, "level": "member"}]', '2020-01-01Z');
INSERT INTO ee_role VALUES ('00000000-0000-4000-8000-000000000321', '00000000-0000-4000-8000-00000000000a', 'Analysts');
INSERT INTO ee_rolemembership VALUES ('00000000-0000-4000-8000-000000000322', '00000000-0000-4000-8000-000000000321', 2, '00000000-0000-4000-8000-000000000302');
-- Team 2 is closed to everybody but one role. One dashboard is read-only by default
INSERT INTO ee_accesscontrol VALUES
  ('00000000-0000-4000-8000-000000000331', 2, 'project', '2', 'none', NULL, NULL),
  ('00000000-0000-4000-8000-000000000332', 2, 'project', '2', 'member', NULL, '00000000-0000-4000-8000-000000000321'),
  ('00000000-0000-4000-8000-000000000333', 1, 'dashboard', '1', 'viewer', NULL, NULL);
INSERT INTO posthog_personalapikey VALUES
  ('key-sha256', 1, 'current', NULL, 'sha256$51ea3a359a8ee27ee7b7a30000022b98632eae8ec6b9dc981ee456aa5a1f8470', 'phx_...xxxx', '{insight:read}', NULL, NULL, '2025-01-01Z', '2026-01-01Z'),
  ('key-390000', 2, 'older', NULL, 'pbkdf2_sha256$390000$posthog_personal_api_key$nC/QvLGnbqu+HwYbyZadKHuV9acV3mIGWwf3JuGZv1U=', NULL, '{*}', '{1}', NULL, '2023-06-01Z', NULL),
  ('key-260000', 4, 'user is disabled', NULL, 'pbkdf2_sha256$260000$posthog_personal_api_key$RgiPIkw1vmDSszA4Q8gUqPBuF3sH1ylnP4SZKPFU6p0=', NULL, NULL, NULL, NULL, '2022-06-01Z', NULL);
INSERT INTO posthog_projectsecretapikey VALUES ('psak-1', 1, 'Migrated legacy secret API key', 'sha256$65c3f97804c3146cffd8d4d7be4824b7b679351ab0ba2b85c87984f2f31baf12', '{feature_flag:read}', '2026-01-01Z');
INSERT INTO otp_totp_totpdevice VALUES
  (1, 1, 'default', true, '3132333435363738393031323334353637383930', 30, 0, 6, 1, 0, 0),
  (2, 2, 'never finished', false, '3132333435363738393031323334353637383930', 30, 0, 6, 1, 0, -1);

INSERT INTO posthog_person (id, uuid, team_id, created_at, properties, is_identified, version, is_deleted) VALUES
  (1, 'a6e21b41-7154-5e34-ae20-47017c663318', 1, '2025-01-01Z', '{"email": "alice@customer.test", "plan": "pro"}', true, 3, false),
  (2, '00000000-0000-4000-8000-000000000402', 1, '2025-01-02Z', '{"name": "Zoë 🦔", "nothing": null, "nested": {"a": [1, null, "x"]}, "$initial_utm_source": "ad"}', false, 0, false),
  -- Deleted: a tombstone without properties, with a higher version
  (3, '00000000-0000-4000-8000-000000000403', 1, '2025-01-03Z', '{}', false, 101, true),
  -- Same uuid twice in one team
  (4, '00000000-0000-4000-8000-000000000404', 1, '2025-01-04Z', '{"copy": 1}', false, 0, false),
  (5, '00000000-0000-4000-8000-000000000404', 1, '2025-01-05Z', '{"copy": 2}', false, 1, false),
  (6, '20c26c94-d3ad-5703-96d6-27c0878c783e', 2, '2025-02-01Z', '{}', false, NULL, false);
INSERT INTO posthog_persondistinctid VALUES
  (1, 'alice', 1, 1, 0, false),
  (2, 'anon-1', 1, 1, 1, false), -- merged into alice
  (3, 'usér 🦔', 2, 1, 0, false),
  (4, 'erased', 3, 1, 100, true),
  (5, 'no-person', 999, 1, 0, false), -- points to nobody
  (6, 'alice', 6, 2, 0, false), -- same id in another team
  (7, 'copy', 5, 1, 0, false);
INSERT INTO posthog_personlessdistinctid VALUES (1, 'visitor-1', 1, false, 0), (2, 'anon-1', 1, true, 1);
INSERT INTO posthog_grouptypemapping VALUES (1, 1, 1, 'company', 0, 'Company', 'Companies'), (2, 1, 1, 'project', 1, NULL, NULL);
INSERT INTO posthog_group VALUES
  (1, 1, 0, 'acme', '{"name": "Acme", "size": 5}', '2025-01-01Z', 2), (2, 1, 1, 'acme', '{}', '2025-01-01Z', 0);

INSERT INTO posthog_cohort (id, team_id, name, deleted, filters, groups, is_static, version, count, created_at) VALUES
  (1, 1, 'Current form', false, '{"properties": {"type": "OR", "values": [{"type": "AND", "values": [
      {"type": "person", "key": "plan", "value": ["pro"], "operator": "exact", "negation": false},
      {"type": "behavioral", "key": "purchase", "value": "performed_event", "event_type": "events", "time_value": "30", "time_interval": "day", "negation": false},
      {"type": "cohort", "key": "id", "value": 3, "negation": true}]}]}}', '[]', false, 7, 1, '2025-01-01Z'),
  -- Oldest form. The first group holds the wrong type "event". In the third one the action is ignored, since properties win
  (2, 1, 'Groups only', false, NULL, '[{"properties": [{"key": "email", "value": "@customer.test", "operator": "icontains", "type": "event"}]},
      {"event_id": "purchase", "days": 7, "count": 2, "count_operator": "gte"},
      {"properties": {"plan": "pro"}, "action_id": 1}]', false, NULL, NULL, '2021-01-01Z'),
  (3, 1, 'Static', false, '{}', '[]', true, NULL, 3, '2025-01-01Z'),
  (4, 1, 'Deleted', true, NULL, '[]', false, NULL, NULL, '2025-01-01Z'),
  (5, 1, 'Groups, one of them empty: cannot be converted', false, NULL, '[{"event_id": "purchase", "days": 7}, {}]', false, NULL, NULL, '2021-01-01Z');
-- Members of the static cohort: 1 is in both databases, 2 only in ClickHouse, 5 only here
INSERT INTO posthog_cohortpeople VALUES (1, 3, 1, NULL), (2, 3, 5, NULL);
INSERT INTO posthog_asyncdeletion VALUES
  (1, 1, 1, '00000000-0000-4000-8000-000000000403', '2026-01-01Z', NULL), -- not done yet
  (2, 1, 1, '00000000-0000-4000-8000-0000000004ff', '2025-01-01Z', '2025-01-08Z'),
  (3, 0, 3, '3', '2026-02-01Z', NULL), -- a whole team
  (4, 5, 1, '00000000-0000-7000-8000-000000000e25', '2026-01-01Z', NULL); -- one event

INSERT INTO posthog_featureflag (id, team_id, key, name, filters, rollout_percentage, active, deleted, ensure_experience_continuity, is_remote_configuration, has_encrypted_payloads, created_at) VALUES
  (1, 1, 'beta-ui', 'Multivariate with payload', '{"groups": [{"properties": [{"key": "plan", "type": "person", "value": ["pro"], "operator": "exact"}], "rollout_percentage": 50, "variant": null}, {"properties": [{"key": "id", "type": "cohort", "value": 3}], "rollout_percentage": 100}],
      "multivariate": {"variants": [{"key": "control", "rollout_percentage": 30}, {"key": "test", "rollout_percentage": 50}]}, "payloads": {"test": "{\"color\": \"blue\"}"}}', NULL, true, false, true, false, false, '2025-01-01Z'),
  (2, 1, 'oldest', 'Column only', '{}', 25, true, false, NULL, NULL, NULL, '2020-06-01Z'),
  (3, 1, 'groups', 'By company, one group set for persons', '{"groups": [{"properties": [], "rollout_percentage": 10}, {"properties": [], "rollout_percentage": 20, "aggregation_group_type_index": null}], "aggregation_group_type_index": 0}', NULL, true, false, false, false, false, '2025-01-01Z'),
  (4, 1, 'remote', 'Encrypted remote config', '{"groups": [{"properties": [], "rollout_percentage": 100}], "payloads": {"true": "gAAAAABlU_EAP-lkivZIPPvXqLnvNqBnGKyfAx9lsGmn54yPqpjNzgG-UIQf962HVrcBNmxe-rPkEI_7c1yJP3_fuXyBpE72YQ=="}}', NULL, true, false, false, true, true, '2025-01-01Z'),
  (5, 1, 'depends', 'Needs flag 1; old holdout and enrolment keys', '{"groups": [{"properties": [{"key": "1", "type": "flag", "value": "test", "operator": "flag_evaluates_to"}], "rollout_percentage": null}],
      "holdout_groups": [{"properties": [], "rollout_percentage": 10, "variant": "holdout-42"}], "super_groups": [{"properties": [{"key": "$feature_enrollment/depends", "type": "person", "value": ["true"], "operator": "exact"}], "rollout_percentage": 100}]}', NULL, true, false, false, false, false, '2024-01-01Z'),
  (6, 1, 'beta-ui:deleted:6', 'Deleted, key was used again', '{"groups": []}', NULL, false, true, false, false, false, '2023-01-01Z'),
  (7, 1, 'format-two', 'New filter format', '{"version": 2, "return_type": "boolean", "default_value": false, "rules": []}', NULL, true, false, false, false, false, '2026-11-01Z');
INSERT INTO posthog_featureflaghashkeyoverride VALUES (1, 1, 1, 'beta-ui', 'anon-1');
INSERT INTO posthog_scheduledchange VALUES (1, 1, 'FeatureFlag', '1', '{"operation": "update_status", "value": false}', '2027-01-01Z', NULL);

INSERT INTO posthog_dashboard (id, team_id, name, deleted, filters, variables, created_at) VALUES
  (1, 1, 'Main', false, '{"date_from": "-30d", "properties": [{"key": "$browser", "type": "event", "value": ["Chrome"], "operator": "exact"}]}',
   '{"00000000-0000-4000-8000-000000000501": {"code_name": "country", "variableId": "00000000-0000-4000-8000-000000000501", "value": "NZ"}}', '2025-01-01Z'),
  (2, 1, 'Deleted', true, '{}', '{}', '2025-01-01Z');
INSERT INTO posthog_insightvariable VALUES ('00000000-0000-4000-8000-000000000501', 1, 'Country', 'country', 'List', '"DE"', '["DE", "NZ"]');
INSERT INTO posthog_dashboarditem (id, team_id, short_id, name, filters, query, saved, deleted, dashboard_id, created_at, last_modified_at) VALUES
  (1, 1, 'trendnew', 'Trend, version 4', '{}', '{"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "version": 4, "series": [{"kind": "EventsNode", "event": "$pageview", "math": "dau"}], "interval": "day", "dateRange": {"date_from": "-7d"}}}', true, false, NULL, '2026-01-01Z', '2026-01-01Z'),
  (2, 1, 'trendold', 'Trend, no version and no kind in series', '{}', '{"kind": "InsightVizNode", "source": {"kind": "TrendsQuery", "series": [{"event": "$pageview"}, {"id": 1}, {}], "trendsFilter": {"hiddenLegendIndexes": [1]}}}', true, false, NULL, '2024-10-01Z', '2024-10-01Z'),
  (3, 1, 'funnelold', 'Funnel, only legacy filters', '{"insight": "FUNNELS", "events": [{"id": "$pageview", "order": 0, "type": "events"}, {"id": "purchase", "order": 2, "type": "events"}], "actions": [{"id": "1", "order": 1, "type": "actions"}], "funnel_window_days": 14, "date_from": "-14d", "filter_test_accounts": "true", "exclusions": [{"id": "refund", "type": "events", "funnel_from_step": 0, "funnel_to_step": 1}]}', NULL, true, false, NULL, '2022-01-01Z', '2022-01-01Z'),
  (4, 1, 'dictprop', 'Oldest property form', '{"insight": "TRENDS", "events": [{"id": null, "type": "events", "order": 0}], "properties": {"utm_medium__icontains": "email"}, "shown_as": "Volume"}', NULL, true, false, 1, '2020-06-01Z', '2020-06-01Z'),
  (5, 1, 'retention1', 'Retention with showMean', '{}', '{"kind": "InsightVizNode", "source": {"kind": "RetentionQuery", "retentionFilter": {"period": "Week", "totalIntervals": 8, "showMean": true}}}', true, false, NULL, '2024-10-01Z', '2024-10-01Z'),
  (6, 1, 'sqlvar', 'SQL with variable', '{}', '{"kind": "DataVisualizationNode", "source": {"kind": "HogQLQuery", "query": "select count() from events where properties.country = {variables.country}", "variables": {"00000000-0000-4000-8000-000000000501": {"code_name": "country", "variableId": "00000000-0000-4000-8000-000000000501"}}}}', true, false, NULL, '2025-01-01Z', '2025-01-01Z'),
  (7, 1, 'lifecycle', 'Kind outside v1', '{}', '{"kind": "InsightVizNode", "source": {"kind": "LifecycleQuery", "series": [{"kind": "EventsNode", "event": "$pageview"}]}}', true, false, NULL, '2025-01-01Z', '2025-01-01Z'),
  (8, 1, 'history', NULL, '{"insight": "TRENDS"}', NULL, false, false, NULL, '2021-01-01Z', '2021-01-01Z'),
  (9, 1, 'bothforms', 'Legacy and current form', '{"insight": "PATHS", "include_event_types": ["$pageview"], "step_limit": 5}', '{"kind": "InsightVizNode", "source": {"kind": "PathsQuery", "pathsFilter": {"includeEventTypes": ["$pageview"], "stepLimit": 5}}}', true, false, NULL, '2023-01-01Z', '2024-10-01Z');
INSERT INTO posthog_text VALUES (1, 1, E'## Notes\n\n**Ünicode** 🦔 and a [link](https://example.test)');
INSERT INTO posthog_dashboardtile (id, dashboard_id, insight_id, text_id, layouts, color, filters_overrides, deleted) VALUES
  (1, 1, 1, NULL, '{"sm": {"x": 0, "y": 0, "w": 6, "h": 5}, "xs": {"x": 0, "y": 0, "w": 1, "h": 5}}', 'blue', '{"date_from": "-7d"}', NULL), -- live, although deleted is null
  (2, 1, 3, NULL, '{}', NULL, NULL, false),
  (3, 1, NULL, 1, '{}', NULL, NULL, false),
  (4, 1, 6, NULL, '{}', NULL, NULL, true); -- insight 4 has no tile, only the old dashboard_id
INSERT INTO posthog_buttontile VALUES ('00000000-0000-4000-8000-000000000601', 1, '/insights/new', 'New insight', 'right', 'secondary');
INSERT INTO posthog_dashboardwidget VALUES ('00000000-0000-4000-8000-000000000602', 1, 'session_replay_list', 'Replays', '', '{"limit": 5}');
INSERT INTO posthog_dashboardtile (id, dashboard_id, button_tile_id, widget_id, group_key) VALUES
  (5, 1, '00000000-0000-4000-8000-000000000601', NULL, 'sales'), (6, 1, NULL, '00000000-0000-4000-8000-000000000602', NULL);
UPDATE posthog_dashboard SET customization = '{"group_display": "tabs", "groups": {"sales": {"color": "blue"}}, "group_titles": {"sales": "Sales"}}' WHERE id = 1;
INSERT INTO posthog_annotation VALUES (1, 1, NULL, 'project', 'Launch 🚀', '2026-03-01Z', NULL, NULL, false), (2, 1, NULL, 'dashboard_item', 'old', '2026-03-02Z', 1, NULL, true);
INSERT INTO posthog_action VALUES
  (1, 1, 'Signup click', false, '[{"event": "$autocapture", "selector": "a.btn", "text": "Sign \"up\""}]'), (2, 1, 'Steps in the old table', false, NULL);
INSERT INTO posthog_actionstep VALUES (1, 2, '$pageview', '/pricing', NULL, NULL, NULL, '[]');
INSERT INTO posthog_eventdefinition VALUES ('00000000-0000-4000-8000-000000000601', 1, 'purchase', '2025-01-01Z', '2026-03-01Z');
INSERT INTO posthog_propertydefinition VALUES
  ('00000000-0000-4000-8000-000000000611', 1, 'price', 1, NULL, true, 'Numeric'), ('00000000-0000-4000-8000-000000000612', 1, 'name', 3, 0, false, 'String');
INSERT INTO posthog_sessionrecording VALUES
  ('00000000-0000-4000-8000-000000000701', 'session-lts', 1, false, 'session_recordings_lts/team_id/1/session_id/session-lts', '2022-12-22', NULL), ('00000000-0000-4000-8000-000000000702', 'session-erased', 1, true, NULL, NULL, NULL);
INSERT INTO fork_only_table VALUES (1, 'unknown to PostHog');
COMMIT;
