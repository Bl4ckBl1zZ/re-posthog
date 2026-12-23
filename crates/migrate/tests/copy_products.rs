//! `migrate copy` of the newer products, on rows that are made up.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::secrets::Secrets;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE;
use common::Fixture;
use serde_json::{Value, json};
use sqlx::AssertSqlSafe;

/// Accepts everything that was found so far.
async fn accept(fixture: &Fixture) {
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM migration_findings")
        .fetch_all(&fixture.target)
        .await
        .unwrap();
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    let mut args = vec!["accept"];
    args.extend(ids.iter().map(String::as_str));
    assert_eq!(fixture.run(&args).await.code, 0);
}

async fn step(fixture: &Fixture, name: &str) -> Vec<String> {
    let run = Box::pin(fixture.run(&[name, "--format", "json"])).await;
    assert!([0, 3, 4].contains(&run.code), "{} {}", run.code, run.said);
    common::findings(&run.report())
}

/// The answer as JSON, one array per row.
async fn rows(fixture: &Fixture, sql: &str) -> Value {
    let sql = format!("SELECT coalesce(json_agg(t), '[]') FROM ({sql}) t");
    sqlx::query_scalar(AssertSqlSafe(sql))
        .fetch_one(&fixture.target)
        .await
        .unwrap()
}

async fn change(fixture: &Fixture, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_owned()))
        .execute(&fixture.target)
        .await
        .unwrap();
}

#[track_caller]
fn has(found: &[String], start: &str, text: &str) {
    let mut list = found.iter();
    assert!(
        list.any(|f| f.starts_with(start) && f.contains(text)),
        "{start}: {found:#?}"
    );
}

/// Encrypted as PostHog does it, with a key of the fixtures.
fn sealed(text: &str) -> String {
    let key = URL_SAFE.encode("fixture-salt-key-new-00000000001");
    fernet::Fernet::new(&key).unwrap().encrypt(text.as_bytes())
}

const TABLES: &str = r#"
CREATE TABLE posthog_threshold (id uuid PRIMARY KEY, created_at timestamptz, team_id int, insight_id int, name varchar(255), configuration jsonb);
INSERT INTO posthog_threshold VALUES ('00000000-0000-4000-8000-000000000901', '2025-01-01Z', 1, 1, 'Many', '{"type": "absolute", "bounds": {"upper": 10}}');
CREATE TABLE posthog_alertconfiguration (id uuid PRIMARY KEY, created_at timestamptz, team_id int, insight_id int, name varchar(255), condition jsonb, config jsonb, detector_config jsonb,
  calculation_interval varchar(20), threshold_id uuid, state varchar(10), enabled bool, skip_weekend bool, next_check_at timestamptz, created_by_id int);
INSERT INTO posthog_alertconfiguration VALUES
  ('00000000-0000-4000-8000-000000000911', '2025-01-01Z', 1, 1, 'Views', '{"type": "absolute_value"}', '{"type": "TrendsAlertConfig", "series_index": 0}', NULL, 'hourly', '00000000-0000-4000-8000-000000000901', 'Firing', true, true, '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000912', '2025-01-01Z', 1, 1, 'Off', '{"type": "absolute_value"}', NULL, NULL, NULL, '00000000-0000-4000-8000-000000000901', 'Not firing', false, NULL, NULL, 1),
  ('00000000-0000-4000-8000-000000000913', '2025-01-01Z', 1, 1, 'Forest', '{}', NULL, '{"type": "isolation_forest"}', 'daily', NULL, 'Not firing', true, NULL, NULL, 1);
CREATE TABLE posthog_alertsubscription (id uuid PRIMARY KEY, user_id int, alert_configuration_id uuid, subscribed bool);
INSERT INTO posthog_alertsubscription VALUES
  ('00000000-0000-4000-8000-000000000921', 1, '00000000-0000-4000-8000-000000000911', true),
  ('00000000-0000-4000-8000-000000000922', 2, '00000000-0000-4000-8000-000000000911', false);
CREATE TABLE posthog_subscription (id serial PRIMARY KEY, team_id int, dashboard_id int, insight_id int, prompt text, title varchar(100), target_type varchar(10), target_value text,
  frequency varchar(10), "interval" int, count int, byweekday varchar(10)[], bysetpos int, start_date timestamptz, until_date timestamptz, next_delivery_date timestamptz,
  created_at timestamptz, created_by_id int, deleted bool, enabled bool);
INSERT INTO posthog_subscription VALUES
  (1, 1, NULL, 1, NULL, 'Daily', 'email', 'a@example.test,b@example.test', 'daily', 1, NULL, NULL, NULL, '2025-01-01 09:00Z', NULL, '2025-01-02 09:00Z', '2025-01-01Z', 1, false, true),
  (2, 1, NULL, 1, NULL, 'Channel', 'slack', 'C1|#general', 'daily', 1, NULL, NULL, NULL, '2025-01-01 09:00Z', NULL, NULL, '2025-01-01Z', 1, false, true),
  (3, 1, 1, NULL, NULL, 'Board', 'email', 'a@example.test', 'weekly', 2, NULL, '{monday}', NULL, '2025-01-01 09:00Z', NULL, NULL, '2025-01-01Z', 1, false, false),
  (4, 1, NULL, NULL, 'What happened?', 'Written', 'email', 'a@example.test', 'weekly', 1, NULL, NULL, NULL, '2025-01-01 09:00Z', NULL, NULL, '2025-01-01Z', 1, false, true),
  (5, 1, NULL, 1, NULL, 'Gone', 'email', 'a@example.test', 'daily', 1, NULL, NULL, NULL, '2025-01-01 09:00Z', NULL, NULL, '2025-01-01Z', 1, true, true);
CREATE TABLE posthog_subscription_dashboard_export_insights (id serial PRIMARY KEY, subscription_id int, insight_id int);
INSERT INTO posthog_subscription_dashboard_export_insights (subscription_id, insight_id) VALUES (3, 2), (3, 1);
CREATE TABLE posthog_hogfunction (id uuid PRIMARY KEY, team_id int, name varchar(400), description text, type varchar(24), template_id varchar(400), enabled bool, deleted bool, hog text,
  inputs jsonb, encrypted_inputs text, filters jsonb, mappings jsonb, masking jsonb, created_at timestamptz, updated_at timestamptz, created_by_id int);
INSERT INTO posthog_hogfunction VALUES
  ('00000000-0000-4000-8000-000000000931', 1, 'Hook', '', 'destination', 'template-webhook', true, false, 'return 1', '{"url": {"value": "https://hook.example.test/a"}, "body": {"value": {"e": "{event.event}"}, "bytecode": ["_H", 1]}}', 'SEALED', '{"events": [{"id": "$pageview", "type": "events"}], "bytecode": ["_H", 1]}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000932', 1, 'Chat', '', 'destination', 'template-slack', true, false, '', '{"text": {"value": "{event.event}"}, "channel": {"value": "C1|#sales"}}', NULL, '{}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000933', 1, 'Sales', '', 'destination', 'template-hubspot', true, false, '', '{}', NULL, '{}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000934', 1, 'Alert', '', 'internal_destination', 'template-discord', true, false, '', '{"webhookUrl": {"value": "https://discord.com/api/webhooks/1/made-up"}, "content": {"value": "x"}}', NULL, '{"events": [{"id": "$insight_alert_firing", "type": "events"}], "properties": [{"key": "alert_id", "value": "00000000-0000-4000-8000-000000000911"}]}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000935', 1, 'Place', '', 'transformation', 'template-geoip', true, false, '', '{}', NULL, '{}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000936', 1, 'Discord off', '', 'destination', 'template-discord', false, false, '', '{"webhookUrl": {"value": "https://discord.com/api/webhooks/2/made-up"}, "content": {"value": "x"}}', NULL, '{}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1);
CREATE TABLE posthog_batchexportdestination (id uuid PRIMARY KEY, type varchar(64), config jsonb, created_at timestamptz);
CREATE TABLE posthog_batchexport (id uuid PRIMARY KEY, team_id int, name text, destination_id uuid, "interval" varchar(64), model varchar(64), paused bool, deleted bool, created_at timestamptz, last_updated_at timestamptz);
INSERT INTO posthog_batchexport VALUES
  ('00000000-0000-4000-8000-000000000941', 1, 'To S3', '00000000-0000-4000-8000-000000000951', 'hour', 'events', false, false, '2025-01-01Z', '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000942', 1, 'To Snow', '00000000-0000-4000-8000-000000000952', 'day', 'events', false, false, '2025-01-01Z', '2025-01-01Z');
CREATE TABLE posthog_llmprompt (id uuid PRIMARY KEY, team_id int, name varchar(255), prompt jsonb, version int, is_latest bool, deleted bool, version_description varchar(400), config jsonb, created_at timestamptz, created_by_id int);
INSERT INTO posthog_llmprompt VALUES
  ('00000000-0000-4000-8000-000000000961', 1, 'greeting', '"Hello"', 1, false, false, NULL, NULL, '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000962', 1, 'greeting', '"Hello {{name}}"', 2, true, false, 'With a name', '{"model": "m"}', '2025-01-02Z', 1),
  ('00000000-0000-4000-8000-000000000963', 1, 'old', '"x"', 1, true, true, NULL, NULL, '2025-01-01Z', 1);
CREATE TABLE posthog_llmpromptlabel (id uuid PRIMARY KEY, team_id int, name varchar(128), prompt_name varchar(255), prompt_id uuid, created_at timestamptz, updated_at timestamptz);
INSERT INTO posthog_llmpromptlabel VALUES ('00000000-0000-4000-8000-000000000971', 1, 'production', 'greeting', '00000000-0000-4000-8000-000000000961', '2025-01-01Z', '2025-01-01Z');
CREATE TABLE posthog_earlyaccessfeature (id uuid PRIMARY KEY, team_id int, name varchar(200), description text, stage varchar(40), documentation_url varchar(800), created_at timestamptz, feature_flag_id int, payload jsonb);
INSERT INTO posthog_earlyaccessfeature VALUES ('00000000-0000-4000-8000-000000000981', 1, 'New editor', 'Faster', 'beta', 'https://example.test', '2025-01-01Z', 1, '{"a": 1}');
CREATE TABLE posthog_errortrackingissue (id uuid PRIMARY KEY, team_id int, name text, description text, status text, severity text, created_at timestamptz, state_updated_at timestamptz, resolved_at timestamptz);
INSERT INTO posthog_errortrackingissue VALUES
  ('00000000-0000-4000-8000-000000000a01', 1, 'TypeError', NULL, 'active', 'high', '2025-01-05Z', NULL, NULL),
  ('00000000-0000-4000-8000-000000000a02', 1, NULL, NULL, 'archived', NULL, '2025-01-05Z', '2025-01-06Z', NULL),
  ('00000000-0000-4000-8000-000000000a03', 1, 'Quiet', 'x', 'suppressed', NULL, '2025-01-05Z', NULL, NULL);
CREATE TABLE posthog_errortrackingissuefingerprintv2 (id uuid PRIMARY KEY, team_id int, issue_id uuid, fingerprint text, version bigint, first_seen timestamptz, created_at timestamptz);
INSERT INTO posthog_errortrackingissuefingerprintv2 VALUES
  ('00000000-0000-4000-8000-000000000a11', 1, '00000000-0000-4000-8000-000000000a01', 'one', 0, '2025-01-04Z', '2025-01-05Z'),
  ('00000000-0000-4000-8000-000000000a12', 1, '00000000-0000-4000-8000-000000000a01', 'two', 1, '2025-01-03Z', '2025-01-05Z');
CREATE TABLE posthog_errortrackingissueassignment (id uuid PRIMARY KEY, issue_id uuid, user_id int, role_id uuid);
INSERT INTO posthog_errortrackingissueassignment VALUES
  ('00000000-0000-4000-8000-000000000a21', '00000000-0000-4000-8000-000000000a01', 1, NULL),
  ('00000000-0000-4000-8000-000000000a22', '00000000-0000-4000-8000-000000000a03', NULL, '00000000-0000-4000-8000-000000000a99');
CREATE TABLE posthog_errortrackinggroupingrule (id uuid PRIMARY KEY, team_id int, filters jsonb, description text, user_id int, order_key int, disabled_data jsonb, created_at timestamptz, updated_at timestamptz);
INSERT INTO posthog_errortrackinggroupingrule VALUES
  ('00000000-0000-4000-8000-000000000a31', 1, '{"type": "AND", "values": [{"key": "$exception_types", "type": "event", "operator": "icontains", "value": "Type"}]}', 'Types', NULL, 0, NULL, '2025-01-01Z', '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000a32', 1, '{}', 'Broken', NULL, 1, '{"message": "x"}', '2025-01-01Z', '2025-01-01Z');
CREATE TABLE posthog_errortrackingassignmentrule (id uuid PRIMARY KEY, team_id int, filters jsonb, user_id int, role_id uuid, order_key int, disabled_data jsonb, created_at timestamptz, updated_at timestamptz);
INSERT INTO posthog_errortrackingassignmentrule VALUES ('00000000-0000-4000-8000-000000000a41', 1, '{"type": "AND", "values": []}', NULL, '00000000-0000-4000-8000-000000000a99', 0, NULL, '2025-01-01Z', '2025-01-01Z');
CREATE TABLE posthog_errortrackingrelease (id uuid PRIMARY KEY, team_id int, hash_id text, version text, project text, metadata jsonb, created_at timestamptz);
INSERT INTO posthog_errortrackingrelease VALUES ('00000000-0000-4000-8000-000000000a51', 1, 'abc', '1.0', 'web', NULL, '2025-01-01Z');
CREATE TABLE posthog_errortrackingsymbolset (id uuid PRIMARY KEY, team_id int, ref text, release_id uuid, storage_ptr text, content_hash text, failure_reason text, created_at timestamptz, last_used timestamptz);
INSERT INTO posthog_errortrackingsymbolset VALUES
  ('00000000-0000-4000-8000-000000000a61', 1, 'chunk-1', '00000000-0000-4000-8000-000000000a51', 'symbolsets/one', 'made-up-hash', NULL, '2025-01-01Z', NULL),
  ('00000000-0000-4000-8000-000000000a62', 1, 'chunk-2', NULL, 'symbolsets/lost', 'other-hash', NULL, '2025-01-01Z', NULL),
  ('00000000-0000-4000-8000-000000000a64', 1, 'chunk-3', NULL, 'symbolsets/half', NULL, NULL, '2025-01-01Z', NULL),
  ('00000000-0000-4000-8000-000000000a63', 1, 'https://example.test/a.js', NULL, NULL, NULL, 'not found', '2025-01-01Z', NULL);
INSERT INTO posthog_hogfunction VALUES
  ('00000000-0000-4000-8000-000000000938', 1, 'Log', '', 'internal_destination', 'template-discord', true, false, '', '{}', NULL, '{"events": [{"id": "$activity_log_entry_created", "type": "events"}]}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000937', 1, 'New issue', '', 'internal_destination', 'template-discord', true, false, '', '{"webhookUrl": {"value": "https://discord.com/api/webhooks/3/made-up"}, "content": {"value": "{event.properties.name}"}}', NULL, '{"source": "internal-events", "events": [{"id": "$error_tracking_issue_created", "type": "events"}]}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1);
CREATE TABLE posthog_experimentholdout (id serial PRIMARY KEY, team_id int, name varchar(400), filters jsonb, created_at timestamptz);
INSERT INTO posthog_experimentholdout VALUES (3, 1, 'Tenth', '[{"properties": [], "rollout_percentage": 10, "variant": "holdout-3"}]', '2025-01-01Z');
CREATE TABLE posthog_experiment (id serial PRIMARY KEY, team_id int, name varchar(400), feature_flag_id int, holdout_id int, filters jsonb, parameters jsonb, metrics jsonb, start_date timestamptz, end_date timestamptz, conclusion varchar(30), archived bool, deleted bool, created_at timestamptz, variants jsonb);
INSERT INTO posthog_experiment VALUES
  (4, 1, 'Button', 1, 3, '{}', '{"excluded_variants": ["b"]}', '[{"kind": "ExperimentMetric", "metric_type": "mean", "source": {"kind": "EventsNode", "event": "purchase"}}]', '2025-01-02Z', '2025-01-02Z', 'won', false, false, '2025-01-01Z', '{"test": {"transforms": []}}'),
  (5, 1, 'Old form', 1, NULL, '{"insight": "TRENDS", "events": [{"id": "purchase"}]}', NULL, '[]', NULL, '2025-01-09Z', NULL, false, false, '2025-01-01Z', NULL);
CREATE TABLE posthog_experimentsavedmetric (id serial PRIMARY KEY, team_id int, name varchar(400), query jsonb, created_at timestamptz);
INSERT INTO posthog_experimentsavedmetric VALUES
  (6, 1, 'Sales', '{"kind": "ExperimentMetric", "metric_type": "mean", "source": {"kind": "EventsNode", "event": "purchase"}}', '2025-01-01Z'),
  (7, 1, 'SALES', '{"kind": "ExperimentTrendsQuery"}', '2025-01-01Z');
CREATE TABLE posthog_experimenttosavedmetric (id serial PRIMARY KEY, experiment_id int, saved_metric_id int, metadata jsonb, created_at timestamptz);
INSERT INTO posthog_experimenttosavedmetric VALUES (8, 4, 6, '{"type": "primary"}', '2025-01-01Z');
CREATE TABLE posthog_survey (id uuid PRIMARY KEY, team_id int, name varchar(400), description text, type varchar(40), questions jsonb, conditions jsonb, linked_flag_id int, schedule varchar(40), responses_limit int, response_sampling_limit int, start_date timestamptz, archived bool, created_at timestamptz);
INSERT INTO posthog_survey VALUES
  ('00000000-0000-4000-8000-000000000b01', 1, 'Feedback', '', 'popover', '[{"id": "q", "type": "open", "question": "Well?"}]', '{"url": "/a"}', 1, 'once', 0, 5, '2025-01-01Z', false, '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000b02', 1, 'Feedback', '', 'api', '[]', NULL, 999, NULL, 9, NULL, NULL, true, '2025-01-01Z');
ALTER TABLE posthog_survey ADD targeting_flag_id int, ADD internal_targeting_flag_id int, ADD end_date timestamptz, ADD response_sampling_start_date timestamptz, ADD response_sampling_interval_type varchar(6), ADD response_sampling_interval int, ADD iteration_count int, ADD iteration_frequency_days int, ADD current_iteration int, ADD enable_iframe_embedding boolean, ADD headline_summary text, ADD base_language varchar(20);
ALTER TABLE posthog_team ADD COLUMN IF NOT EXISTS surveys_opt_in boolean;
UPDATE posthog_team SET surveys_opt_in = true WHERE id = 1;
INSERT INTO posthog_featureflag (id, team_id, key, name, filters, active, created_at) VALUES
  (30, 1, 'survey-targeting-88af4df282-custom', 'Internal', '{"groups": [{"variant": "", "properties": [{"key": "$survey_dismissed/00000000-0000-4000-8000-000000000c01", "type": "person", "value": "is_not_set", "operator": "is_not_set"}, {"key": "$survey_responded/00000000-0000-4000-8000-000000000c01", "type": "person", "value": "is_not_set", "operator": "is_not_set"}], "rollout_percentage": 100}]}', true, '2025-01-01Z');
INSERT INTO posthog_survey (id, team_id, name, type, conditions, linked_flag_id, internal_targeting_flag_id, start_date, archived, created_at, schedule, response_sampling_start_date, response_sampling_interval_type, response_sampling_interval, response_sampling_limit, iteration_count, iteration_frequency_days, current_iteration, enable_iframe_embedding, headline_summary, base_language) VALUES
  ('00000000-0000-4000-8000-000000000c01', 1, 'Running', 'popover', '{"url": "/a", "actions": {"values": [{"id": 77, "name": "Old", "created_by": {"email": "a@example.test"}}]}}', NULL, 30, '2025-01-02Z', false, '2025-01-01Z', 'once', '2025-01-02Z', 'week', 1, 70, NULL, NULL, NULL, false, 'People like it', 'en'),
  ('00000000-0000-4000-8000-000000000c02', 1, '', 'external_survey', NULL, 1, NULL, '2025-01-02Z', false, '2025-01-01Z', NULL, NULL, 'week', NULL, NULL, 2, 30, 2, true, NULL, 'de');
CREATE TABLE posthog_survey_actions (id serial PRIMARY KEY, survey_id uuid, action_id int);
INSERT INTO posthog_survey_actions (survey_id, action_id) VALUES ('00000000-0000-4000-8000-000000000b01', 1);
CREATE TABLE posthog_surveyresponsearchive (id uuid PRIMARY KEY, team_id int, survey_id uuid, response_uuid uuid, archived_at timestamptz);
INSERT INTO posthog_surveyresponsearchive VALUES ('00000000-0000-4000-8000-000000000b11', 1, '00000000-0000-4000-8000-000000000b01', '00000000-0000-4000-8000-000000000b99', '2025-01-01Z');
ALTER TABLE posthog_action ADD COLUMN IF NOT EXISTS pinned_at timestamptz;
UPDATE posthog_action SET pinned_at = '2025-03-01Z' WHERE id = 1;
ALTER TABLE posthog_team ADD COLUMN IF NOT EXISTS path_cleaning_filters jsonb;
UPDATE posthog_team SET path_cleaning_filters = '[{"regex": "/\\d+", "alias": "/:id"}]',
  modifiers = coalesce(modifiers, '{}') || '{"customChannelTypeRules": [{"id": "r", "items": [], "channel_type": "Partners", "combiner": "AND"}]}' WHERE id = 1;
INSERT INTO posthog_hogfunction VALUES
  ('00000000-0000-4000-8000-000000000939', 1, 'Alert in Slack', '', 'internal_destination', 'template-slack', true, false, '', '{"channel": {"value": "C2|#alerts"}}', NULL, '{"events": [{"id": "$insight_alert_firing", "type": "events"}], "properties": [{"key": "alert_id", "value": "00000000-0000-4000-8000-000000000911"}]}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1);
INSERT INTO ee_role VALUES ('00000000-0000-4000-8000-000000000a98', '00000000-0000-4000-8000-00000000000a', 'Web team');
INSERT INTO ee_rolemembership VALUES ('00000000-0000-4000-8000-000000000a97', '00000000-0000-4000-8000-000000000a98', 1, NULL);
INSERT INTO ee_role VALUES ('00000000-0000-4000-8000-000000000a99', '00000000-0000-4000-8000-00000000000a', 'On call');
INSERT INTO posthog_errortrackingissue VALUES ('00000000-0000-4000-8000-000000000a04', 1, 'Of a role', NULL, 'active', NULL, '2025-01-05Z', NULL, NULL);
INSERT INTO posthog_errortrackingissueassignment VALUES ('00000000-0000-4000-8000-000000000a23', '00000000-0000-4000-8000-000000000a04', NULL, '00000000-0000-4000-8000-000000000a98');
CREATE TABLE posthog_errortrackingstackframe (id uuid PRIMARY KEY, team_id int, raw_id text, part int, created_at timestamptz, contents jsonb, resolved bool, context jsonb);
INSERT INTO posthog_errortrackingstackframe VALUES
  ('00000000-0000-4000-8000-000000000a71', 1, 'java-v2:abc', 0, '2025-01-01Z', '{"raw_id": "java-v2:abc/0", "junk_drawer": {"a": 1}, "in_app": true}', true, '{"before": [], "line": {"number": 7, "line": "throw it"}, "after": []}'),
  ('00000000-0000-4000-8000-000000000a72', 1, 'def', 0, '2025-01-01Z', '{"raw_id": "def/0"}', false, NULL);
INSERT INTO posthog_experiment VALUES
  (9, 1, 'Judged long ago', 1, NULL, '{}', NULL, '[{"kind": "ExperimentTrendsQuery", "name": "Buys", "count_query": {"filterTestAccounts": true, "series": [{"kind": "EventsNode", "event": "purchase", "name": "purchase"}]}},
    {"kind": "ExperimentFunnelsQuery", "funnels_query": {"aggregation_group_type_index": 0, "series": [{"kind": "EventsNode", "event": "purchase"}]}}]', '2025-01-02Z', '2025-01-09Z', 'lost', false, false, '2025-01-01Z');
CREATE TABLE posthog_errortrackingseverityrule (id uuid PRIMARY KEY, team_id int, filters jsonb, severity text, order_key int, disabled_data jsonb, created_at timestamptz, updated_at timestamptz);
INSERT INTO posthog_errortrackingseverityrule VALUES ('00000000-0000-4000-8000-000000000a81', 1, '{"type": "AND", "values": [{"key": "$exception_types", "type": "event", "operator": "icontains", "value": "Type"}]}', 'critical', 0, NULL, '2025-01-01Z', '2025-01-01Z');
CREATE TABLE posthog_errortrackingissuetagrule (id uuid PRIMARY KEY, team_id int, key varchar(64), label varchar(128), description text, filters jsonb, order_key int, disabled_data jsonb, kind varchar(32), created_at timestamptz, updated_at timestamptz);
INSERT INTO posthog_errortrackingissuetagrule VALUES
  ('00000000-0000-4000-8000-000000000a82', 1, 'pay', ' Payment ', 'Money', '{"type": "AND", "values": [{"key": "$exception_types", "type": "event", "operator": "icontains", "value": "Pay"}]}', 0, NULL, 'property', '2025-01-01Z', '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000a83', 1, 'pay2', 'Payment', '', '{"type": "AND", "values": [{"key": "$exception_types", "type": "event", "operator": "icontains", "value": "Paid"}]}', 1, NULL, 'property', '2025-01-01Z', '2025-01-01Z'),
  ('00000000-0000-4000-8000-000000000a84', 1, 'ai', 'Bad for users', '', '{}', 2, NULL, 'decision_model', '2025-01-01Z', '2025-01-01Z');
CREATE TABLE posthog_errortrackingissuetag (id uuid PRIMARY KEY, team_id int, issue_id uuid, key varchar(64), value bool, source varchar(32), created_at timestamptz, updated_at timestamptz);
INSERT INTO posthog_errortrackingissuetag VALUES
  ('00000000-0000-4000-8000-000000000a85', 1, '00000000-0000-4000-8000-000000000a01', 'pay', false, 'manual', '2025-01-01Z', '2025-01-02Z'),
  ('00000000-0000-4000-8000-000000000a86', 1, '00000000-0000-4000-8000-000000000a01', 'pay2', true, 'rule', '2025-01-01Z', '2025-01-03Z'),
  ('00000000-0000-4000-8000-000000000a87', 1, '00000000-0000-4000-8000-000000000a02', 'pay', false, 'manual', '2025-01-01Z', '2025-01-02Z'),
  ('00000000-0000-4000-8000-000000000a88', 1, '00000000-0000-4000-8000-000000000a03', 'pay', false, 'rule', '2025-01-01Z', '2025-01-02Z'),
  ('00000000-0000-4000-8000-000000000a89', 1, '00000000-0000-4000-8000-000000000a03', 'lost', true, 'manual', '2025-01-01Z', '2025-01-02Z');
CREATE TABLE logs_logsview (id uuid PRIMARY KEY, team_id int, short_id varchar(12), name varchar(400), filters jsonb, columns jsonb, pinned bool, created_by_id int, created_at timestamptz, updated_at timestamptz);
INSERT INTO logs_logsview VALUES ('00000000-0000-4000-8000-000000000c01', 1, 'aaaa1111', 'Errors', '{"severityLevels": ["error"], "filterGroup": {"type": "AND", "values": []}}', NULL, true, 1, '2025-01-01Z', '2025-01-02Z');
CREATE TABLE tracing_tracingview (id uuid PRIMARY KEY, team_id int, short_id varchar(12), name varchar(400), filters jsonb, pinned bool, created_by_id int, created_at timestamptz, updated_at timestamptz);
INSERT INTO tracing_tracingview VALUES ('00000000-0000-4000-8000-000000000c02', 1, 'aaaa1111', 'Slow', '{"orderBy": "duration"}', false, NULL, '2025-01-01Z', '2025-01-02Z');
CREATE TABLE logs_logsexclusionrule (id uuid PRIMARY KEY, team_id int, name varchar(255), enabled bool, priority int, rule_type varchar(32), scope_service varchar(512), scope_path_pattern varchar(1024), scope_attribute_filters jsonb, config jsonb, source varchar(16), version int, created_by_id int, created_at timestamptz, updated_at timestamptz);
INSERT INTO logs_logsexclusionrule VALUES ('00000000-0000-4000-8000-000000000c03', 1, 'Less', true, 2, 'severity_sampling', NULL, NULL, '[]', '{"actions": {"DEBUG": {"type": "drop"}}}', 'logs', 3, 1, '2025-01-01Z', '2025-01-02Z');
INSERT INTO logs_logsexclusionrule SELECT '00000000-0000-4000-8000-000000000c04', 1, 'Large', true, 3, 'path_drop', NULL, NULL, '[]', jsonb_build_object('patterns', jsonb_agg(chr(92) || 'w{20}')), 'logs', 1, 1, '2025-01-01Z', '2025-01-02Z' FROM generate_series(1, 60);
CREATE TABLE logs_teamlogsconfig (team_id int PRIMARY KEY, logs_distinct_id_attribute_keys varchar(200)[], logs_session_id_attribute_keys varchar(200)[]);
INSERT INTO logs_teamlogsconfig VALUES (1, '{posthogDistinctId,customer}', '{sessionId}');
CREATE TABLE tracing_teamtracingconfig (team_id int PRIMARY KEY, tracing_distinct_id_attribute_keys varchar(200)[], tracing_session_id_attribute_keys varchar(200)[], retention_days int);
INSERT INTO tracing_teamtracingconfig VALUES (1, '{customer,buyer}', NULL, 30);
"#;

const SENDS: &str = "SELECT 'alerts' AS what, id::text, enabled FROM alerts UNION ALL \
    SELECT 'destinations', id::text, enabled FROM destinations UNION ALL \
    SELECT 'subscriptions', id::text, enabled FROM subscriptions ORDER BY 1, 2";

// Apart, or their JSON would be too much for the stack of one test.
async fn alerts_and_destinations(fixture: &Fixture, found: &[String]) {
    let alerts = "SELECT right(id::text, 3) AS id, insight_id, name, enabled, state, calculation_interval AS every, \
                  threshold #> '{configuration,bounds,upper}' AS upper, skip_weekend FROM alerts ORDER BY id";
    assert_eq!(
        rows(fixture, alerts).await,
        json!([
            {"id": "911", "insight_id": 1, "name": "Views", "enabled": false, "state": "Firing",
             "every": "hourly", "upper": 10, "skip_weekend": true},
            {"id": "912", "insight_id": 1, "name": "Off", "enabled": false, "state": "Not firing",
             "every": "daily", "upper": 10, "skip_weekend": false},
            {"id": "913", "insight_id": 1, "name": "Forest", "enabled": false,
             "state": "Not firing", "every": "daily", "upper": null, "skip_weekend": false},
        ])
    );
    has(found, "warning alerts", "unusual values");
    let people = "SELECT user_id FROM alert_subscribers";
    assert_eq!(rows(fixture, people).await, json!([{"user_id": 1}]));

    // Secrets have our seal now.
    let ours = Secrets::new(fixture.get("SECRET_KEY")).unwrap();
    let channels = "SELECT type, host, sealed_url FROM alert_destinations ORDER BY type";
    let channels = rows(fixture, channels).await;
    assert_eq!(channels.as_array().unwrap().len(), 2);
    let slack = json!({"type": "slack", "host": "#alerts", "sealed_url": null});
    assert_eq!(channels[1], slack);
    assert_eq!(channels[0]["type"], "discord");
    let url = channels[0]["sealed_url"].as_str().unwrap();
    assert_eq!(
        ours.open_text("alert_url", url).unwrap(),
        "https://discord.com/api/webhooks/1/made-up"
    );
    let sent = "SELECT right(id::text, 3) AS id, template_id, enabled, inputs, filters, \
                secret_inputs FROM destinations ORDER BY id";
    let sent = rows(fixture, sent).await;
    let kinds = sent.as_array().unwrap().iter();
    let kinds: Vec<_> = kinds
        .map(|row| (&row["id"], &row["template_id"], &row["enabled"]))
        .collect();
    let off = json!(false);
    assert_eq!(
        kinds,
        [
            (&json!("931"), &json!("webhook"), &off),
            (&json!("932"), &json!("slack"), &off),
            (&json!("936"), &json!("discord"), &off),
            (&json!("937"), &json!("discord"), &off),
        ]
    );
    assert_eq!(sent[0]["inputs"]["body"], json!({"e": "{event.event}"}));
    assert_eq!(
        sent[0]["filters"],
        json!({"events": [{"id": "$pageview", "type": "events"}]})
    );
    let id = "00000000-0000-4000-8000-000000000931";
    let text = sent[0]["secret_inputs"].as_str().unwrap();
    let text = ours.open_text(&format!("destination:{id}"), text).unwrap();
    let text: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        text,
        json!({"secret_headers": {"Authorization": "Bearer made-up"}})
    );
    has(
        found,
        "warning destinations [template-hubspot]",
        "no template",
    );
    has(
        found,
        "warning destinations [template-slack]",
        "incoming webhook",
    );
    has(
        found,
        "warning destinations [template-geoip]",
        "change events",
    );
}

async fn reports_exports_and_prompts(fixture: &Fixture, found: &[String]) {
    let ours = Secrets::new(fixture.get("SECRET_KEY")).unwrap();
    let reports = "SELECT id, insight_id, dashboard_id, dashboard_export_insights AS chosen, \
                   target_value AS \"to\", enabled FROM subscriptions ORDER BY id";
    assert_eq!(
        rows(fixture, reports).await,
        json!([
            {"id": 1, "insight_id": 1, "dashboard_id": null, "chosen": [],
             "to": "a@example.test,b@example.test", "enabled": false},
            {"id": 2, "insight_id": 1, "dashboard_id": null, "chosen": [],
             "to": "#general", "enabled": false},
            {"id": 3, "insight_id": null, "dashboard_id": 1, "chosen": [1, 2],
             "to": "a@example.test", "enabled": false},
        ])
    );
    has(found, "warning subscriptions", "incoming webhook");
    has(found, "warning subscriptions", "written by AI");
    let notes = "SELECT (SELECT moved_note FROM subscriptions WHERE id = 2) AS report, \
                 (SELECT moved_note FROM destinations WHERE id::text LIKE '%932') AS chat, \
                 (SELECT moved_note FROM destinations WHERE id::text LIKE '%931') AS hook, \
                 (SELECT moved_note FROM destinations WHERE id::text LIKE '%936') AS off";
    let notes = rows(fixture, notes).await;
    let note = |name: &str| notes[0][name].as_str().unwrap_or_default().to_owned();
    assert!(
        note("report").starts_with("It went to #general in Slack."),
        "{notes}"
    );
    assert!(note("chat").starts_with("It posted to #sales."), "{notes}");
    assert!(note("hook").starts_with("It waits for the end"), "{notes}");
    assert_eq!(notes[0]["off"], Value::Null);

    let export = "SELECT id, name, \"interval\", format, bucket, region, prefix, exclude_events, \
                  enabled, credentials FROM batch_exports";
    let export = rows(fixture, export).await;
    assert_eq!(export.as_array().unwrap().len(), 1, "{export}");
    let mut export = export[0].clone();
    let keys = export["credentials"].take();
    assert_eq!(
        export,
        json!({"id": "00000000-0000-4000-8000-000000000941", "name": "To S3", "interval": "hour",
            "format": "parquet", "bucket": "exports", "region": "eu-central-1", "prefix": "events",
            "exclude_events": ["$pageview"], "enabled": false, "credentials": null})
    );
    let purpose = "batch_export:00000000-0000-4000-8000-000000000941";
    let keys = ours.open_text(purpose, keys.as_str().unwrap()).unwrap();
    let keys: Value = serde_json::from_str(&keys).unwrap();
    let expected = json!({"access_key_id": "made-up-id", "secret_access_key": "made-up-key"});
    assert_eq!(keys, expected);
    has(found, "warning batch_exports [S3]", "stay switched off");
    has(found, "warning batch_exports [S3]", "until a day");
    has(found, "warning batch_exports [Snowflake]", "does not have");

    let prompts = "SELECT p.version, p.prompt, p.config, l.label FROM ai_prompts p \
                   LEFT JOIN ai_prompt_labels l ON l.prompt_id = p.id ORDER BY version";
    assert_eq!(
        rows(fixture, prompts).await,
        json!([
            {"version": 1, "prompt": "Hello", "config": null, "label": "production"},
            {"version": 2, "prompt": "Hello {{name}}", "config": {"model": "m"}, "label": null},
        ])
    );
    let features = "SELECT name, stage, flag_id, payload FROM early_access_features";
    let expected = json!([{"name": "New editor", "stage": "beta", "flag_id": 1,
                           "payload": {"a": 1}}]);
    assert_eq!(rows(fixture, features).await, expected);
}

async fn issues_and_symbols(fixture: &Fixture, found: &[String], data: &std::path::Path) -> String {
    let issues = "SELECT right(id::text, 3) AS id, name, status, assignee_id AS who, severity AS weight, first_seen::date AS seen, \
                  resolved_at::date AS resolved FROM error_issues ORDER BY id";
    assert_eq!(
        rows(fixture, issues).await,
        json!([
            {"id": "a01", "name": "TypeError", "status": "active", "who": 1, "weight": "high",
             "seen": "2025-01-03", "resolved": null},
            {"id": "a02", "name": "", "status": "resolved", "who": null, "weight": null,
             "seen": "2025-01-05", "resolved": "2025-01-06"},
            {"id": "a03", "name": "Quiet", "status": "suppressed", "who": null, "weight": null,
             "seen": "2025-01-05", "resolved": null},
            {"id": "a04", "name": "Of a role", "status": "active", "who": 1, "weight": null,
             "seen": "2025-01-05", "resolved": null},
        ])
    );
    let prints = "SELECT fingerprint, is_moved FROM error_fingerprints ORDER BY 1";
    let expected = json!([{"fingerprint": "one", "is_moved": false},
                          {"fingerprint": "two", "is_moved": true}]);
    assert_eq!(rows(fixture, prints).await, expected);
    let rules = "SELECT kind, description, right(id::text, 3) AS id, severity, tag \
                 FROM error_rules ORDER BY id";
    let expected = json!([
        {"kind": "grouping", "description": "Types", "id": "a31", "severity": null, "tag": null},
        {"kind": "severity", "description": "", "id": "a81", "severity": "critical", "tag": null},
        {"kind": "tag", "description": "Money", "id": "a82", "severity": null, "tag": "Payment"},
        {"kind": "tag", "description": "", "id": "a83", "severity": null, "tag": "Payment"},
    ]);
    assert_eq!(rows(fixture, rules).await, expected);
    let tags = "SELECT right(issue_id::text, 3) AS issue, name, is_removed AS removed, \
                created_at::date AS at FROM error_issue_tags ORDER BY 1";
    let expected = json!([
        {"issue": "a01", "name": "Payment", "removed": false, "at": "2025-01-03"},
        {"issue": "a02", "name": "Payment", "removed": true, "at": "2025-01-02"},
    ]);
    assert_eq!(rows(fixture, tags).await, expected);
    has(found, "warning error_tag_rules [tag]", "asking an AI");
    has(found, "warning error_assignment_rules [On call]", "role");
    has(found, "warning error_issues [On call]", "no assignee");
    let frames = "SELECT raw_id, contents ? 'junk_drawer' AS junk, is_copied AS kept, context #>> '{line,line}' AS line \
                  FROM error_frames";
    let expected =
        json!([{"raw_id": "java-v2:abc/0", "junk": false, "kept": true, "line": "throw it"}]);
    assert_eq!(rows(fixture, frames).await, expected);
    has(found, "warning error_symbol_sets", "no file");
    has(found, "info error_symbol_sets", "has not ended");
    let symbols = "SELECT ref, size, content_hash, file_key, release_id IS NOT NULL AS released \
                   FROM error_symbol_sets";
    let symbols = rows(fixture, symbols).await;
    assert_eq!(symbols.as_array().unwrap().len(), 1, "{symbols}");
    assert_eq!(symbols[0]["size"], 12);
    assert_eq!(symbols[0]["released"], true);
    let key = symbols[0]["file_key"].as_str().unwrap().to_owned();
    let stored = std::fs::read(data.join("blobs").join(&key)).unwrap();
    assert_eq!(stored, b"a source map");
    key
}

async fn experiments_and_surveys(fixture: &Fixture, found: &[String]) {
    let experiments = "SELECT id, holdout_id, feature_flag_id AS flag, end_date > start_date AS ended, conclusion, \
                       excluded_variants AS without, jsonb_array_length(metrics) AS metrics, \
                       variants IS NOT NULL AS page FROM experiments ORDER BY id";
    assert_eq!(
        rows(fixture, experiments).await,
        json!([
            {"id": 4, "holdout_id": 3, "flag": 1, "ended": true, "conclusion": "won",
             "without": ["b"], "metrics": 1, "page": true},
            {"id": 5, "holdout_id": null, "flag": 1, "ended": null, "conclusion": null,
             "without": [], "metrics": 1, "page": false},
            {"id": 9, "holdout_id": null, "flag": 1, "ended": true, "conclusion": "lost",
             "without": [], "metrics": 2, "page": false},
        ])
    );
    has(found, "warning experiments [metrics]", "as PostHog does it");
    has(found, "warning experiments [end_date]", "no start");
    has(
        found,
        "warning experiments [metrics]",
        "make them again (1)",
    );
    let old = "SELECT conclusion, exposure_criteria ->> 'filterTestAccounts' AS tests, \
               metrics #>> '{0,metric_type}' AS first, metrics #>> '{0,name}' AS name, \
               metrics #>> '{0,converted_from,kind}' AS before, metrics #>> '{1,kind}' AS second, \
               metrics #>> '{0,uuid}' IS NOT NULL AS id FROM experiments WHERE id = 9";
    let expected = json!([{"conclusion": "lost", "tests": "true", "first": "mean", "name": "Buys",
        "before": "ExperimentTrendsQuery", "second": "ExperimentFunnelsQuery", "id": true}]);
    assert_eq!(rows(fixture, old).await, expected);
    has(found, "warning experiment_saved_metrics", "(1)");
    let shared = "SELECT m.name, l.experiment_id AS used FROM experiment_saved_metrics m \
                  LEFT JOIN experiment_saved_metric_links l ON l.saved_metric_id = m.id ORDER BY m.id";
    let expected = json!([{"name": "Sales", "used": 4}, {"name": "SALES (7)", "used": null}]);
    assert_eq!(rows(fixture, shared).await, expected);

    let surveys = "SELECT name, conditions, linked_flag_id AS flag, responses_limit AS most, archived, \
                   (SELECT count(*) FROM survey_response_archives a WHERE a.survey_id = s.id) AS hidden \
                   FROM surveys s WHERE id::text LIKE '%b0_' ORDER BY id";
    assert_eq!(
        rows(fixture, surveys).await,
        json!([
            {"name": "Feedback", "conditions": {"url": "/a", "actions": {"values": [{"id": 1}]}},
             "flag": 1, "most": null, "archived": false, "hidden": 1},
            {"name": "Feedback (00000000)", "conditions": null, "flag": null, "most": 9,
             "archived": true, "hidden": 0},
        ])
    );
    let more = "SELECT name, type, internal_targeting_flag_id AS internal, linked_flag_id AS linked, \
                conditions, schedule, iteration_count AS repeats, current_iteration AS now, \
                response_sampling_limit AS pace, base_language AS lang, \
                enable_iframe_embedding AS embed, resumed_at::date AS resumed \
                FROM surveys WHERE id::text LIKE '%c0_' ORDER BY id";
    assert_eq!(
        rows(fixture, more).await,
        json!([
            {"name": "Running", "type": "popover", "internal": 30, "linked": null,
             "conditions": {"url": "/a", "actions": {"values": [{"id": 77}]}},
             "schedule": "once", "repeats": null, "now": null, "pace": 70,
             "lang": "en", "embed": false, "resumed": null},
            {"name": "Untitled", "type": "external_survey", "internal": null, "linked": null,
             "conditions": null, "schedule": "recurring", "repeats": 2, "now": 2,
             "pace": null, "lang": "de", "embed": true, "resumed": "2025-03-03"},
        ])
    );
    has(found, "info surveys [summaries]", "(1)");
    // Whoever has answered there has this property, and is not asked again.
    let asked = "SELECT active, p->>'key' AS key, p->>'operator' AS operator FROM feature_flags, \
                 jsonb_path_query(filters, '$.groups[*].properties[*]') p WHERE id = 30 ORDER BY key";
    let id = "00000000-0000-4000-8000-000000000c01";
    assert_eq!(
        rows(fixture, asked).await,
        json!([
            {"active": true, "key": format!("$survey_dismissed/{id}"), "operator": "is_not_set"},
            {"active": true, "key": format!("$survey_responded/{id}"), "operator": "is_not_set"},
        ])
    );
    let switch = "SELECT settings->'surveys_opt_in' AS surveys FROM teams WHERE id = 1";
    assert_eq!(rows(fixture, switch).await, json!([{"surveys": true}]));

    // Web analytics: goals, path cleaning and channels.
    let web = "SELECT t.path_cleaning_filters #>> '{0,alias}' AS alias, \
               t.settings #>> '{modifiers,customChannelTypeRules,0,channel_type}' AS channel, \
               (SELECT pinned_at::date FROM actions WHERE id = 1) AS pinned FROM teams t WHERE t.id = 1";
    let expected = json!([{"alias": "/:id", "channel": "Partners", "pinned": "2025-03-01"}]);
    assert_eq!(rows(fixture, web).await, expected);
}

async fn a_second_copy(fixture: &Fixture, key: &str) {
    // Nothing is said about a second copy, except of what somebody has changed here.
    change(
        fixture,
        "UPDATE alerts SET name = 'Mine' WHERE id::text LIKE '%912'",
    )
    .await;
    fixture
        .sql(
            "UPDATE posthog_alertconfiguration SET enabled = false WHERE id::text LIKE '%911'; \
             UPDATE posthog_alertconfiguration SET enabled = true WHERE id::text LIKE '%912'",
        )
        .await;
    let found = step(fixture, "copy").await;
    assert!(
        !found.iter().any(|f| f.contains("on both sides")),
        "{found:#?}"
    );
    // The same file is not stored again.
    let again = rows(fixture, "SELECT file_key FROM error_symbol_sets").await;
    assert_eq!(again, json!([{"file_key": key}]));
    let waits = "SELECT what, right(id, 3) AS id FROM migration_paused ORDER BY 1, 2";
    assert_eq!(
        rows(fixture, waits).await,
        json!([{"what": "alerts", "id": "912"}, {"what": "destinations", "id": "931"},
               {"what": "destinations", "id": "937"},
               {"what": "subscriptions", "id": "1"}])
    );
    let name = "SELECT name FROM alerts WHERE id::text LIKE '%912'";
    assert_eq!(rows(fixture, name).await, json!([{"name": "Mine"}]));
}

async fn something_is_lost(fixture: &Fixture, data: &std::path::Path, key: &str) {
    // The file of a source map is lost, and a secret of a destination is from another key.
    std::fs::remove_file(data.join("blobs").join(key)).unwrap();
    let broken = "UPDATE destinations SET secret_inputs = 'AAAA' WHERE id = \
                  (SELECT id FROM destinations ORDER BY id LIMIT 1); \
                  UPDATE ai_prompts SET prompt = '\"other\"'";
    change(fixture, broken).await;
    let found = step(fixture, "verify").await;
    has(
        &found,
        "blocker error_symbol_sets",
        "have no file in the store",
    );
    has(&found, "blocker destinations", "SECRET_KEY");
    has(&found, "blocker ai_prompts", "not as they were copied");
}

async fn the_cutover(fixture: &Fixture, data: &std::path::Path, key: &str) {
    // Somebody is too fast.
    let early = "UPDATE subscriptions SET enabled = true WHERE id = 1";
    change(fixture, early).await;
    let found = step(fixture, "verify").await;
    has(&found, "warning subscriptions", "before the cutover");
    has(&found, "info experiments [metrics]", "not comparable");
    assert!(
        !found.iter().any(|f| f.starts_with("blocker error_frames")),
        "{found:#?}"
    );
    assert!(
        !found.iter().any(|f| f.contains("SECRET_KEY")),
        "{found:#?}"
    );
    assert!(
        !found
            .iter()
            .any(|f| f.contains("have no file in the store")),
        "{found:#?}"
    );
    Box::pin(something_is_lost(fixture, data, key)).await;
    change(fixture, "UPDATE subscriptions SET enabled = false").await;
    step(fixture, "verify").await;

    accept(fixture).await;
    let args = ["cutover", "--finish", "--without-history"];
    let mut done = Box::pin(fixture.run(&args)).await;
    if done.code != 0 {
        // The last copy has its own findings.
        accept(fixture).await;
        done = Box::pin(fixture.run(&args)).await;
    }
    assert_eq!(done.code, 0, "{} {}", done.said, done.out);
    let said = "Started: 1 alerts, 1 subscriptions, 2 destinations";
    assert!(done.out.contains(said), "{}", done.out);
    // The list of what is left has the real names.
    let (_, list) = done.out.split_once("Do these things by hand").unwrap();
    for line in [
        "- Chat (#sales, project ",
        "- Alert in Slack (#alerts, project ",
        "- Channel (#general, project ",
        "- Sales (template-hubspot, project ",
        "- To S3 (exports, until 2030-01-31 00:00 UTC, project ",
        "not before its first day, and switch it off after its last.",
        "- To Snow (Snowflake, project ",
        "- Judged long ago (project ",
        "- On call\n",
        "- Bad for users (project ",
    ] {
        assert!(list.contains(line), "{line}: {list}");
    }
    assert!(!list.contains("- Hook "), "{list}");
    assert!(!done.out.contains("made-up"), "{}", done.out);
    let on: Vec<String> = rows(fixture, SENDS)
        .await
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["enabled"] == true)
        .map(|row| {
            let id = row["id"].as_str().unwrap();
            format!(
                "{} {}",
                row["what"].as_str().unwrap(),
                &id[id.len().saturating_sub(3)..]
            )
        })
        .collect();
    assert_eq!(
        on,
        [
            "alerts 912",
            "destinations 931",
            "destinations 937",
            "subscriptions 1"
        ]
    );
    // Not the reports of the past.
    let next = "SELECT next_delivery_date > now() AS later FROM subscriptions WHERE id = 1";
    assert_eq!(rows(fixture, next).await, json!([{"later": true}]));
}

async fn views_and_rules_of_logs(fixture: &Fixture, found: &[String]) {
    let views = "SELECT product, short_id, name, filters->>'orderBy' AS sort, pinned, created_by \
                 FROM logs_views ORDER BY product";
    assert_eq!(
        rows(fixture, views).await,
        json!([
            {"product": "logs", "short_id": "aaaa1111", "name": "Errors", "sort": null,
             "pinned": true, "created_by": 1},
            {"product": "tracing", "short_id": "aaaa1111", "name": "Slow", "sort": "duration",
             "pinned": false, "created_by": null},
        ])
    );
    let settings = "SELECT retention_days, traces_retention_days, distinct_id_attribute_keys AS people, \
                    session_id_attribute_keys AS sessions FROM logs_settings";
    assert_eq!(
        rows(fixture, settings).await,
        json!([{"retention_days": null, "traces_retention_days": 30,
                "people": ["customer", "buyer"], "sessions": []}])
    );

    let rules = "SELECT name, enabled, priority, config->'actions'->'DEBUG'->>'type' AS debug \
                 FROM logs_sampling_rules ORDER BY priority";
    assert_eq!(
        rows(fixture, rules).await,
        json!([{"name": "Less", "enabled": true, "priority": 2, "debug": "drop"},
               {"name": "Large", "enabled": true, "priority": 3, "debug": null}])
    );
    has(found, "warning rules [logs]", "too much memory");
}

/// A source with the newer products, and a folder with its files.
async fn prepared(name: &str, files: &std::path::Path) -> Fixture {
    let mut fixture = Fixture::new(name).await;
    let old = files.join("old/posthog/symbolsets");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("one"), b"a source map").unwrap();
    let endpoint = format!("file://{}", files.join("old").display());
    fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "symbols");
    fixture.set("MIGRATE_SOURCE_STORE_3_ENDPOINT", &endpoint);
    fixture.set("MIGRATE_SOURCE_STORE_3_BUCKETS", "posthog");
    let data = files.join("new");
    fixture.set("DATA_DIR", data.to_str().unwrap());
    let secret = json!({"secret_headers": {"value": {"Authorization": "Bearer made-up"}}});
    fixture
        .sql(&TABLES.replace("SEALED", &sealed(&secret.to_string())))
        .await;
    let config = json!({"bucket_name": sealed("exports"), "region": sealed("eu-central-1"),
        "prefix": sealed("events/{year}"), "file_format": sealed("Parquet"),
        "aws_access_key_id": sealed("made-up-id"), "aws_secret_access_key": sealed("made-up-key"),
        "exclude_events": [sealed("$pageview")]});
    fixture
        .sql(&format!(
            "INSERT INTO posthog_batchexportdestination VALUES \
             ('00000000-0000-4000-8000-000000000951', 'S3', '{config}', '2025-01-01Z'), \
             ('00000000-0000-4000-8000-000000000952', 'Snowflake', '{{}}', '2025-01-01Z'); \
             ALTER TABLE posthog_batchexport ADD timezone varchar(240) NOT NULL DEFAULT 'UTC', \
                 ADD interval_offset int, ADD start_at timestamptz, ADD end_at timestamptz; \
             UPDATE posthog_batchexport SET end_at = '2030-01-31Z' WHERE name = 'To S3'"
        ))
        .await;
    fixture
}

#[tokio::test(flavor = "multi_thread")]
async fn newer_products_arrive_and_wait_for_the_cutover() {
    let files = tempfile::tempdir().unwrap();
    let data = files.path().join("new");
    let fixture = prepared("copy_products", files.path()).await;
    let found = step(&fixture, "check").await;
    has(&found, "warning destinations [template-hubspot]", "(1)");
    has(
        &found,
        "warning destinations [internal]",
        "other than alerts and issues",
    );
    has(&found, "info destinations []", "(5)");
    has(&found, "info destinations []", "cutover --finish");
    has(&found, "info alerts []", "(2)");
    has(&found, "warning batch_exports []", "(2)");
    has(&found, "warning batch_exports [times]", "(1)");
    accept(&fixture).await;
    let found = step(&fixture, "copy").await;

    Box::pin(alerts_and_destinations(&fixture, &found)).await;
    Box::pin(reports_exports_and_prompts(&fixture, &found)).await;
    let key = Box::pin(issues_and_symbols(&fixture, &found, &data)).await;
    Box::pin(experiments_and_surveys(&fixture, &found)).await;
    Box::pin(views_and_rules_of_logs(&fixture, &found)).await;
    Box::pin(a_second_copy(&fixture, &key)).await;
    Box::pin(the_cutover(&fixture, &data, &key)).await;
    Box::pin(the_way_back(&fixture)).await;
}

/// What the cutover has started stops with the way back, and starts with the next cutover.
async fn the_way_back(fixture: &Fixture) {
    let on = async || {
        let all = format!(
            "SELECT what || ' ' || right(id, 3) AS id FROM ({SENDS}) s WHERE enabled \
             UNION ALL SELECT 'batch_exports ' || right(id::text, 3) FROM batch_exports \
             WHERE enabled ORDER BY 1"
        );
        let all = rows(fixture, &all).await;
        let all = all.as_array().unwrap().iter();
        all.map(|row| row["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    // One was switched off by somebody, one on, the one to Slack got its address, and one was
    // made here.
    change(
        fixture,
        "UPDATE destinations SET enabled = false WHERE id::text LIKE '%937'; \
         UPDATE destinations SET enabled = true, moved_note = NULL WHERE id::text LIKE '%932'; \
         UPDATE batch_exports SET enabled = true, moved_note = NULL, \
             exported_until = '2026-01-01Z'; \
         INSERT INTO destinations (id, team_id, template_id, name) SELECT \
             '00000000-0000-4000-8000-000000000999', team_id, template_id, 'Made here' \
             FROM destinations LIMIT 1",
    )
    .await;
    let start = fixture.run(&["rollback", "--start"]).await;
    for text in [
        "Switched off here: 1 alerts, 1 subscriptions, 2 destinations, 1 batch exports",
        "1 destinations go on sending from here: Made here",
    ] {
        assert!(start.out.contains(text), "{text}: {}", start.out);
    }
    assert_eq!(on().await, ["destinations 999"]);
    step(fixture, "copy").await;
    assert_eq!(on().await, ["destinations 999"]);
    step(fixture, "verify").await;
    let args = ["cutover", "--finish", "--without-history"];
    accept(fixture).await;
    let mut done = Box::pin(fixture.run(&args)).await;
    if done.code != 0 {
        accept(fixture).await;
        done = Box::pin(fixture.run(&args)).await;
    }
    assert_eq!(done.code, 0, "{} {}", done.said, done.out);
    assert_eq!(
        on().await,
        [
            "alerts 912",
            "batch_exports 941",
            "destinations 931",
            "destinations 932",
            "destinations 999",
            "subscriptions 1"
        ]
    );
    // The old instance has exported in between.
    let late = "SELECT exported_until > now() - interval '1 hour' AS late FROM batch_exports";
    assert_eq!(rows(fixture, late).await, json!([{"late": true}]));
}

/// Who has deleted their account here does not come back with a later copy, whatever still
/// holds the address at the source.
#[tokio::test]
async fn deleted_accounts_stay_away() {
    let mut fixture = Fixture::new("copy_erased").await;
    let files = tempfile::tempdir().unwrap();
    fixture.set("DATA_DIR", files.path().to_str().unwrap());
    fixture.sql(&TABLES.replace("SEALED", &sealed("{}"))).await;
    step(&fixture, "check").await;
    accept(&fixture).await;
    step(&fixture, "copy").await;

    // The second one is remembered by the server, and has been deleted at the source too.
    change(&fixture, "DELETE FROM users WHERE id = 2").await;
    let key = fixture.get("SECRET_KEY");
    let secrets = app_core::secrets::Secrets::new(key).unwrap();
    let mut db = fixture.target.acquire().await.unwrap();
    let left = ["Left@example.test".to_owned()];
    app_core::migration::remember_accounts(&mut db, &secrets, &left)
        .await
        .unwrap();
    fixture
        .sql(
            r#"INSERT INTO posthog_organizationinvite VALUES
                 ('00000000-0000-4000-8000-000000000312', '00000000-0000-4000-8000-00000000000a', 'MEMBER@example.test', 1, '[]', now()),
                 ('00000000-0000-4000-8000-000000000313', '00000000-0000-4000-8000-00000000000a', 'left@example.test', 1, '[]', now()),
                 ('00000000-0000-4000-8000-000000000314', '00000000-0000-4000-8000-00000000000a', 'other@example.test', 1, '[]', now());
               UPDATE posthog_subscription SET target_value = 'a@example.test, member@example.test' WHERE id = 1;
               UPDATE posthog_subscription SET target_value = 'left@example.test' WHERE id = 3;
               INSERT INTO posthog_hogfunction VALUES
                 ('00000000-0000-4000-8000-000000000948', 1, 'Mail', '', 'destination', 'template-email', true, false, '',
                  '{"email": {"value": {"to": {"email": "member@example.test"}, "subject": "x", "text": "y"}}}',
                  NULL, '{}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1)"#,
        )
        .await;
    for _ in 0..2 {
        let found = step(&fixture, "copy").await;
        for entity in ["users", "organization_invites", "subscriptions"] {
            let start = format!("warning {entity} []");
            has(&found, &start, "has deleted their account here");
        }
        has(&found, "warning destinations [", "went only to somebody");
        let sql = "SELECT (SELECT array_agg(id ORDER BY id) FROM users) AS users, \
                   (SELECT array_agg(email) FROM organization_invites) AS invites, \
                   (SELECT array_agg(id || ' ' || target_value ORDER BY id) FROM subscriptions \
                    WHERE target_type = 'email') AS subscriptions, \
                   (SELECT inputs->>'to' FROM destinations WHERE name = 'Mail') AS mail, \
                   (SELECT count(*) FROM migration_paused WHERE id LIKE '%948') AS waits";
        let expected = json!([{"users": [1, 3, 4], "invites": ["other@example.test"],
            "subscriptions": ["1 a@example.test"], "mail": "", "waits": 0}]);
        assert_eq!(rows(&fixture, sql).await, expected);
        // Gone at the source too: only the hash is left to know it by.
        fixture
            .sql(
                "DELETE FROM posthog_organizationmembership WHERE user_id = 2; \
                 DELETE FROM posthog_user WHERE id = 2",
            )
            .await;
    }
    // Somebody who comes back is no longer deleted.
    let again = "INSERT INTO users (email, name) VALUES ('left@example.test', '')";
    change(&fixture, again).await;
    step(&fixture, "copy").await;
    let invites = "SELECT count(*) FROM organization_invites";
    assert_eq!(rows(&fixture, invites).await, json!([{"count": 2}]));
}

/// Two tables and channels for alerts on logs.
const LOGS_ALERTS: &str = r#"
CREATE TABLE logs_logsalertconfiguration (id uuid PRIMARY KEY, team_id int, name varchar(255), enabled bool, filters jsonb, threshold_count int, threshold_operator varchar(10), window_minutes int, check_interval_minutes int,
  state varchar(20), evaluation_periods int, datapoints_to_alarm int, cooldown_minutes int, snooze_until timestamptz, last_notified_at timestamptz, created_by_id int, created_at timestamptz, updated_at timestamptz, schedule_restriction jsonb, owner varchar(16));
INSERT INTO logs_logsalertconfiguration VALUES
  ('00000000-0000-4000-8000-000000000d01', 1, 'Plain', true, '{"severityLevels": ["error"], "serviceNames": ["it''s"]}', 5, 'above', 10, 1, 'firing', 1, 1, 30, NULL, '2025-01-03Z', 1, '2025-01-01Z', '2025-01-02Z', '{"blocked_windows": [{"start": "22:00", "end": "07:00"}]}', 'source'),
  ('00000000-0000-4000-8000-000000000d02', 1, 'Three of five', true, '{"severityLevels": ["error"]}', 5, 'below', 60, 60, 'not_firing', 5, 3, 0, NULL, NULL, 1, '2025-01-01Z', NULL, NULL, 'source'),
  ('00000000-0000-4000-8000-000000000d03', 1, 'Off', false, '{}', 100, 'above', 5, 5, 'not_firing', 1, 1, 0, NULL, NULL, NULL, '2025-01-01Z', NULL, NULL, 'source'),
  ('00000000-0000-4000-8000-000000000d04', 1, 'Given up', true, '{"severityLevels": ["error"]}', 1, 'above', 5, 5, 'broken', 1, 1, 0, NULL, NULL, 1, '2025-01-01Z', NULL, NULL, 'source'),
  ('00000000-0000-4000-8000-000000000d05', 1, 'Odd filter', true, '{"filterGroup": {"type": "AND", "values": [{"key": "x", "type": "of_the_future", "operator": "exact", "value": "1"}]}}', 1, 'above', 5, 5, 'not_firing', 1, 1, 0, NULL, NULL, 1, '2025-01-01Z', NULL, NULL, 'source');
INSERT INTO posthog_hogfunction VALUES
  ('00000000-0000-4000-8000-000000000d11', 1, 'Fires', '', 'internal_destination', 'template-discord', true, false, '', '{"webhookUrl": {"value": "https://discord.com/api/webhooks/2/made-up"}}', NULL, '{"events": [{"id": "$logs_alert_firing", "type": "events"}], "properties": [{"key": "alert_id", "value": "00000000-0000-4000-8000-000000000d01"}]}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1),
  ('00000000-0000-4000-8000-000000000d12', 1, 'Ends', '', 'internal_destination', 'template-discord', true, false, '', '{"webhookUrl": {"value": "https://discord.com/api/webhooks/2/made-up"}}', NULL, '{"events": [{"id": "$logs_alert_resolved", "type": "events"}], "properties": [{"key": "alert_id", "value": "00000000-0000-4000-8000-000000000d01"}]}', NULL, NULL, '2025-01-01Z', '2025-01-01Z', 1);
"#;

#[tokio::test(flavor = "multi_thread")]
async fn alerts_on_logs_become_ours_and_wait() {
    let files = tempfile::tempdir().unwrap();
    let fixture = prepared("copy_logs_alerts", files.path()).await;
    fixture.sql(LOGS_ALERTS).await;
    step(&fixture, "check").await;
    accept(&fixture).await;
    let found = step(&fixture, "copy").await;
    let alerts = "SELECT right(a.id::text, 3) AS id, a.name, a.enabled, a.state, calculation_interval AS every, \
                  threshold #> '{configuration,bounds}' AS bounds, config, i.id < 0 AS own, \
                  schedule_restriction IS NOT NULL AS quiet, moved_note FROM alerts a \
                  JOIN insights i ON i.id = a.insight_id AND i.team_id = a.team_id \
                  WHERE a.id::text LIKE '%0d0_' ORDER BY id";
    let copied = rows(&fixture, alerts).await;
    let one = |id: &str, name: &str, state: &str, every: &str, bounds: Value, pause: i64| {
        json!({"id": id, "name": name, "enabled": false, "state": state, "every": every,
            "bounds": bounds, "own": true, "quiet": id == "d01",
            "config": {"type": "HogQLAlertConfig", "once": true, "cooldown_minutes": pause}})
    };
    let mut without_notes = copied.clone();
    for row in without_notes.as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("moved_note");
    }
    let upper = |limit: i64| json!({"lower": null, "upper": limit});
    assert_eq!(
        without_notes,
        json!([
            one("d01", "Plain", "Firing", "real_time", upper(5), 30),
            one("d02", "Three of five", "Not firing", "hourly", upper(2), 0),
            one("d03", "Off", "Not firing", "real_time", upper(100), 0),
            one("d04", "Given up", "Not firing", "real_time", upper(1), 0),
        ])
    );
    let note = |n: usize| copied[n]["moved_note"].as_str().unwrap_or_default();
    assert!(note(0).contains("cutover --finish"), "{}", note(0));
    assert_eq!(note(2), "");
    assert!(note(3).contains("given it up"), "{}", note(3));
    has(&found, "warning logs_alerts", "given up by PostHog");
    has(&found, "warning logs_alert_insights", "a filter");
    has(
        &found,
        "warning alert_destinations",
        "only tell when an alert ends",
    );

    let queries =
        "SELECT query #>> '{source,query}' AS sql FROM insights WHERE id < 0 ORDER BY name";
    let queries = rows(&fixture, queries).await.to_string();
    for part in [
        "service_name IN ('it\\\\'s')",
        "INTERVAL 300 MINUTE",
        "if(c0 < 5, if(c0 < 5, 1, 0) + ",
    ] {
        assert!(queries.contains(part), "{part}: {queries}");
    }
    let channel = "SELECT right(id::text, 3) AS id, right(alert_id::text, 3) AS alert, type \
                   FROM alert_destinations WHERE id::text LIKE '%0d1_'";
    let expected = json!([{"id": "d11", "alert": "d01", "type": "discord"}]);
    assert_eq!(rows(&fixture, channel).await, expected);
    let waits = "SELECT right(id, 3) AS id FROM migration_paused WHERE id LIKE '%0d0_' ORDER BY id";
    let waits = async || rows(&fixture, waits).await;
    assert_eq!(waits().await, json!([{"id": "d01"}, {"id": "d02"}]));

    // The same insight again, and an alert that is gone at the source goes here too.
    let gone = "DELETE FROM logs_logsalertconfiguration WHERE id::text LIKE '%d02'";
    fixture.sql(gone).await;
    step(&fixture, "copy").await;
    assert_eq!(waits().await, json!([{"id": "d01"}]));
    let count = "SELECT count(*) AS n FROM insights WHERE id < 0 AND deleted_at IS NULL";
    assert_eq!(rows(&fixture, count).await, json!([{"n": 3}]));

    step(&fixture, "verify").await;
    let args = ["cutover", "--finish", "--without-history"];
    let mut done = Box::pin(fixture.run(&args)).await;
    for _ in 0..2 {
        if done.code != 0 {
            accept(&fixture).await;
            done = Box::pin(fixture.run(&args)).await;
        }
    }
    assert_eq!(done.code, 0, "{} {}", done.said, done.out);
    let (_, list) = done.out.split_once("Do these things by hand").unwrap();
    assert!(list.contains("- Odd filter (project "), "{list}");
    assert!(list.contains("- Given up (project "), "{list}");
    let on = "SELECT right(id::text, 3) AS id FROM alerts WHERE enabled AND id::text LIKE '%0d0_'";
    assert_eq!(rows(&fixture, on).await, json!([{"id": "d01"}]));
    let back = fixture.run(&["rollback", "--start"]).await;
    assert!(
        back.out.contains("Switched off here: 2 alerts"),
        "{}",
        back.out
    );
    assert_eq!(rows(&fixture, on).await, json!([]));
}
