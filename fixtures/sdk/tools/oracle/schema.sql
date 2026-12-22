-- The columns that PostHog's `feature-flags` server reads or writes, written from the queries in rust/feature-flags/src.
-- For the oracle's own throw-away database only. Not PostHog's full schema: no foreign keys. Every fixture is its own
-- project and numbers its flags from 1, so `public.posthog_featureflag` has no primary key. The query that builds the
-- flags cache needs one: `sdk-oracle load` builds each cache from the tables in schema `build`, then moves the rows here.
DROP SCHEMA public CASCADE;
CREATE SCHEMA public;
CREATE SCHEMA build;

CREATE TABLE posthog_team (
    id integer PRIMARY KEY, uuid uuid NOT NULL DEFAULT gen_random_uuid(), name varchar NOT NULL DEFAULT 'Fixture', api_token varchar UNIQUE NOT NULL,
    organization_id uuid NOT NULL DEFAULT '0197c5a0-0000-7000-8000-000000000100', project_id bigint NOT NULL, timezone varchar NOT NULL DEFAULT 'UTC',
    cookieless_server_hash_mode smallint DEFAULT 0,
    autocapture_opt_out boolean, autocapture_exceptions_opt_in boolean, autocapture_web_vitals_opt_in boolean, capture_performance_opt_in boolean,
    capture_console_log_opt_in boolean, logs_settings jsonb, session_recording_opt_in boolean NOT NULL DEFAULT false, inject_web_apps boolean,
    surveys_opt_in boolean, product_tours_opt_in boolean, heatmaps_opt_in boolean, conversations_enabled boolean, conversations_settings jsonb,
    capture_dead_clicks boolean, flags_persistence_default boolean, session_recording_sample_rate numeric(3, 2),
    session_recording_minimum_duration_milliseconds integer, autocapture_web_vitals_allowed_metrics jsonb,
    autocapture_exceptions_errors_to_ignore jsonb, session_recording_linked_flag jsonb, session_recording_network_payload_capture_config jsonb,
    session_recording_masking_config jsonb, session_replay_config jsonb, survey_config jsonb, extra_settings jsonb,
    session_recording_url_trigger_config jsonb[], session_recording_url_blocklist_config jsonb[], session_recording_event_trigger_config text[],
    session_recording_trigger_match_type_config varchar, recording_domains varchar[]
);
CREATE TABLE feature_flags_teamfeatureflagsconfig (team_id integer PRIMARY KEY, minimal_flag_called_events boolean NOT NULL DEFAULT false, property_matching_version smallint NOT NULL DEFAULT 1, null_counts_as_not_set boolean NOT NULL DEFAULT false);
CREATE TABLE feature_flags_teamfeatureflagpolicyconfig (team_id integer PRIMARY KEY, blocked_hosts text[], blocked_ips text[], allowed_hosts text[], allowed_ips text[]);
CREATE TABLE cohort_realtime_team_access (team_id integer PRIMARY KEY, level text NOT NULL);

CREATE TABLE posthog_featureflag (
    id integer NOT NULL, team_id integer NOT NULL, name text, key varchar NOT NULL, filters jsonb NOT NULL, deleted boolean NOT NULL DEFAULT false,
    active boolean NOT NULL DEFAULT true, ensure_experience_continuity boolean, version integer, evaluation_runtime varchar, bucketing_identifier varchar,
    is_remote_configuration boolean, has_encrypted_payloads boolean, created_by_id integer
);
CREATE TABLE posthog_evaluationcontext (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), name varchar NOT NULL, team_id integer NOT NULL);
CREATE TABLE posthog_featureflagevaluationcontext (feature_flag_id integer NOT NULL, evaluation_context_id uuid NOT NULL);
CREATE TABLE posthog_experiment (feature_flag_id integer NOT NULL, deleted boolean NOT NULL DEFAULT false);
CREATE TABLE posthog_cohort (
    id integer NOT NULL, team_id integer NOT NULL, name varchar, description varchar, deleted boolean NOT NULL DEFAULT false, filters jsonb, query jsonb,
    version integer, pending_version integer, count integer, is_calculating boolean NOT NULL DEFAULT false, is_static boolean NOT NULL DEFAULT false,
    errors_calculating integer NOT NULL DEFAULT 0, groups jsonb NOT NULL DEFAULT '[]', created_by_id integer, cohort_type varchar,
    last_backfill_person_properties_at timestamptz, last_backfill_events_at timestamptz, condition_type jsonb, last_realtime_cohort_calculation_at timestamptz
);

CREATE TABLE posthog_person (
    id bigint PRIMARY KEY, created_at timestamptz NOT NULL DEFAULT '2025-01-01Z', team_id integer NOT NULL, uuid uuid NOT NULL DEFAULT gen_random_uuid(),
    properties jsonb NOT NULL DEFAULT '{}', is_identified boolean NOT NULL DEFAULT true, is_user_id integer, version bigint DEFAULT 0, is_deleted boolean NOT NULL DEFAULT false
);
CREATE TABLE posthog_persondistinctid (team_id integer NOT NULL, distinct_id varchar NOT NULL, person_id bigint NOT NULL, version bigint DEFAULT 0, is_deleted boolean NOT NULL DEFAULT false, UNIQUE (team_id, distinct_id));
CREATE TABLE posthog_cohortpeople (cohort_id integer NOT NULL, person_id bigint NOT NULL);
CREATE TABLE posthog_grouptypemapping (team_id integer NOT NULL, project_id bigint, group_type varchar NOT NULL, group_type_index integer NOT NULL);
CREATE TABLE posthog_group (team_id integer NOT NULL, group_type_index integer NOT NULL, group_key varchar NOT NULL, group_properties jsonb NOT NULL DEFAULT '{}');
CREATE TABLE posthog_featureflaghashkeyoverride (team_id integer NOT NULL, person_id bigint NOT NULL, feature_flag_key varchar NOT NULL, hash_key varchar NOT NULL, UNIQUE (team_id, person_id, feature_flag_key));

CREATE TABLE posthog_user (id integer PRIMARY KEY, is_active boolean NOT NULL DEFAULT true, current_team_id integer);
CREATE TABLE posthog_organizationmembership (user_id integer NOT NULL, organization_id uuid NOT NULL);
CREATE TABLE posthog_personalapikey (id varchar PRIMARY KEY, user_id integer NOT NULL, secure_value varchar NOT NULL, scopes varchar[], scoped_teams integer[], scoped_organizations varchar[], expires_at timestamptz, last_used_at timestamptz);
CREATE TABLE posthog_projectsecretapikey (id varchar PRIMARY KEY, team_id integer NOT NULL, secure_value varchar NOT NULL, scopes varchar[], last_used_at timestamptz);
CREATE TABLE posthog_instancesetting (key varchar PRIMARY KEY, raw_value varchar NOT NULL);
CREATE TABLE posthog_errortrackingsuppressionrule (team_id integer NOT NULL, filters jsonb NOT NULL);
CREATE TABLE posthog_plugin (id integer, updated_at timestamptz);
CREATE TABLE posthog_pluginconfig (id integer, team_id integer, plugin_id integer, enabled boolean, web_token varchar, updated_at timestamptz);
CREATE TABLE posthog_pluginsourcefile (plugin_id integer, filename varchar, status varchar, updated_at timestamptz);

CREATE TABLE build.posthog_featureflag (LIKE posthog_featureflag INCLUDING DEFAULTS, PRIMARY KEY (id));
CREATE TABLE build.posthog_evaluationcontext (LIKE posthog_evaluationcontext INCLUDING ALL);
CREATE TABLE build.posthog_featureflagevaluationcontext (LIKE posthog_featureflagevaluationcontext);
CREATE TABLE build.posthog_experiment (LIKE posthog_experiment INCLUDING DEFAULTS);
