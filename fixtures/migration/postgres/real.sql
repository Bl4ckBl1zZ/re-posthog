-- Made by generate.py from the tables of a real PostHog. Do not edit.

CREATE TABLE access_control_propertyaccesscontrol (
  id uuid NOT NULL,
  access_level character varying(32) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  organization_member_id uuid,
  property_definition_id uuid,
  role_id uuid,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE access_control_teamaccesscontrolconfig (
  team_id integer NOT NULL,
  is_managed_by_terraform boolean DEFAULT false NOT NULL,
  terraform_last_applied_at timestamp with time zone,
  terraform_managed_by_id uuid,
  PRIMARY KEY (team_id)
);

CREATE TABLE auth_permission (
  id integer NOT NULL,
  name character varying(255) NOT NULL,
  content_type_id integer NOT NULL,
  codename character varying(100) NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE django_content_type (
  id integer NOT NULL,
  app_label character varying(100) NOT NULL,
  model character varying(100) NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE django_migrations (
  id integer NOT NULL,
  app character varying(255) NOT NULL,
  name character varying(255) NOT NULL,
  applied timestamp with time zone NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE event_definitions_eventdefinitionmetadata (
  description text,
  updated_at timestamp with time zone,
  verified boolean NOT NULL,
  verified_at timestamp with time zone,
  hidden boolean,
  event_definition_id uuid NOT NULL,
  default_columns text[],
  owner_id integer,
  team_id integer NOT NULL,
  updated_by_id integer,
  verified_by_id integer,
  PRIMARY KEY (event_definition_id)
);

CREATE TABLE event_definitions_propertydefinitionmetadata (
  description text,
  updated_at timestamp with time zone,
  verified boolean NOT NULL,
  verified_at timestamp with time zone,
  hidden boolean,
  property_definition_id uuid NOT NULL,
  team_id integer NOT NULL,
  updated_by_id integer,
  verified_by_id integer,
  PRIMARY KEY (property_definition_id)
);

CREATE TABLE lifecycle_op (
  op_id uuid NOT NULL,
  op_type text NOT NULL,
  team_id integer NOT NULL,
  step text NOT NULL,
  attempt integer DEFAULT 0 NOT NULL,
  lease_expires_at timestamp with time zone,
  request jsonb NOT NULL,
  outcome jsonb,
  created_at timestamp with time zone DEFAULT now() NOT NULL,
  completed_at timestamp with time zone,
  parked_at timestamp with time zone,
  parked_reason text,
  PRIMARY KEY (op_id)
);

CREATE TABLE lifecycle_op_person (
  op_id uuid NOT NULL,
  team_id integer NOT NULL,
  person_id bigint NOT NULL,
  person_uuid uuid NOT NULL,
  role text NOT NULL,
  ordinal integer,
  status text NOT NULL,
  sealed jsonb,
  moved jsonb,
  mark_active boolean DEFAULT false NOT NULL,
  PRIMARY KEY (op_id, person_id)
);

CREATE TABLE llm_analytics_llmproviderkey (
  id uuid NOT NULL,
  provider character varying(50) NOT NULL,
  name character varying(255) NOT NULL,
  state character varying(20) NOT NULL,
  error_message text,
  encrypted_config jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  last_used_at timestamp with time zone,
  created_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE logs_logssigningsecret (
  id uuid NOT NULL,
  secret text NOT NULL,
  previous_secret text,
  previous_secret_rotated_at timestamp with time zone,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE otp_static_staticdevice (
  id integer NOT NULL,
  name character varying(64) NOT NULL,
  confirmed boolean NOT NULL,
  user_id integer NOT NULL,
  throttling_failure_count integer NOT NULL,
  throttling_failure_timestamp timestamp with time zone,
  created_at timestamp with time zone,
  last_used_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE otp_static_statictoken (
  id integer NOT NULL,
  token character varying(16) NOT NULL,
  device_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE otp_totp_totpdevice (
  id integer NOT NULL,
  name character varying(64) NOT NULL,
  confirmed boolean NOT NULL,
  key character varying(80) NOT NULL,
  step smallint NOT NULL,
  t0 bigint NOT NULL,
  digits smallint NOT NULL,
  tolerance smallint NOT NULL,
  drift smallint NOT NULL,
  last_t bigint NOT NULL,
  user_id integer NOT NULL,
  throttling_failure_count integer NOT NULL,
  throttling_failure_timestamp timestamp with time zone,
  created_at timestamp with time zone,
  last_used_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE person_pg_cleanup_queue (
  team_id integer NOT NULL,
  person_uuid uuid NOT NULL,
  deleted_at timestamp with time zone NOT NULL,
  blocked_at timestamp with time zone,
  max_version bigint,
  PRIMARY KEY (team_id, person_uuid)
);

CREATE TABLE person_publish_outbox (
  id bigint NOT NULL,
  team_id integer NOT NULL,
  kind text NOT NULL,
  person_uuid uuid,
  distinct_id character varying(400),
  version bigint,
  op_id uuid,
  cursor_person_id bigint DEFAULT 0 NOT NULL,
  cursor_mapping_ordinal bigint DEFAULT 0 NOT NULL,
  created_at timestamp with time zone DEFAULT now() NOT NULL,
  attempts integer DEFAULT 0 NOT NULL,
  last_error text,
  given_up_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE person_tombstone_publish_queue (
  team_id integer NOT NULL,
  person_uuid uuid NOT NULL,
  person_version bigint NOT NULL,
  tombstoned_at timestamp with time zone DEFAULT now() NOT NULL,
  attempts integer DEFAULT 0 NOT NULL,
  last_attempt_at timestamp with time zone,
  last_error text,
  given_up_at timestamp with time zone,
  PRIMARY KEY (team_id, person_uuid)
);

CREATE TABLE posthog_action (
  id bigint NOT NULL,
  name character varying(400),
  description text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  deleted boolean NOT NULL,
  post_to_slack boolean NOT NULL,
  slack_message_format character varying(1200) NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  bytecode jsonb,
  bytecode_error text,
  steps_json jsonb,
  pinned_at timestamp with time zone,
  summary text,
  last_summarized_at timestamp with time zone,
  embedding_last_synced_at timestamp with time zone,
  embedding_version smallint,
  is_calculating boolean NOT NULL,
  last_calculated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  project_id bigint,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_actionstep (
  id bigint NOT NULL,
  text character varying(400),
  text_matching character varying(400),
  href character varying(65535),
  href_matching character varying(400),
  selector character varying(65535),
  url character varying(65535),
  url_matching character varying(400),
  event character varying(400),
  properties jsonb,
  name character varying(400),
  tag_name character varying(400),
  action_id bigint NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_activitylog (
  id uuid NOT NULL,
  team_id integer,
  organization_id uuid,
  is_system boolean,
  activity character varying(79) NOT NULL,
  item_id character varying(72),
  scope character varying(79) NOT NULL,
  detail jsonb,
  created_at timestamp with time zone NOT NULL,
  user_id integer,
  was_impersonated boolean,
  client character varying(256),
  ip_address inet,
  credential_id character varying(256),
  credential_type character varying(32),
  impersonated_by_id bigint,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_alertconfiguration (
  created_at timestamp with time zone NOT NULL,
  id uuid NOT NULL,
  name character varying(255) NOT NULL,
  config jsonb,
  calculation_interval character varying(20),
  condition jsonb NOT NULL,
  detector_config jsonb,
  state character varying(10) NOT NULL,
  enabled boolean NOT NULL,
  last_notified_at timestamp with time zone,
  last_checked_at timestamp with time zone,
  next_check_at timestamp with time zone,
  snoozed_until timestamp with time zone,
  skip_weekend boolean,
  schedule_restriction jsonb,
  investigation_agent_enabled boolean NOT NULL,
  investigation_gates_notifications boolean NOT NULL,
  investigation_inconclusive_action character varying(10) NOT NULL,
  created_by_id integer,
  insight_id bigint NOT NULL,
  team_id integer NOT NULL,
  threshold_id uuid,
  schedule_start_time character varying(5),
  evaluation_delay_intervals smallint DEFAULT 0 NOT NULL,
  owner character varying(16) DEFAULT 'source'::character varying NOT NULL,
  owner_changed_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_alertsubscription (
  created_at timestamp with time zone NOT NULL,
  id uuid NOT NULL,
  subscribed boolean NOT NULL,
  alert_configuration_id uuid NOT NULL,
  created_by_id integer,
  user_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_annotation (
  id integer NOT NULL,
  content character varying(8192),
  created_at timestamp with time zone,
  updated_at timestamp with time zone NOT NULL,
  scope character varying(24) NOT NULL,
  creation_type character varying(3) NOT NULL,
  date_marker timestamp with time zone,
  deleted boolean NOT NULL,
  apply_all boolean,
  recording_id uuid,
  is_emoji boolean,
  created_by_id integer,
  dashboard_id bigint,
  dashboard_item_id bigint,
  organization_id uuid,
  team_id integer NOT NULL,
  emoji character varying(16),
  hidden_in_user_interface boolean,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_asyncdeletion (
  id bigint NOT NULL,
  deletion_type smallint NOT NULL,
  team_id integer NOT NULL,
  key character varying(400) NOT NULL,
  group_type_index integer,
  created_at timestamp with time zone NOT NULL,
  delete_verified_at timestamp with time zone,
  created_by_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_asyncmigration (
  id bigint NOT NULL,
  name character varying(50) NOT NULL,
  description character varying(400),
  progress smallint NOT NULL,
  status smallint NOT NULL,
  current_operation_index smallint NOT NULL,
  current_query_id character varying(100) NOT NULL,
  celery_task_id character varying(100) NOT NULL,
  started_at timestamp with time zone,
  finished_at timestamp with time zone,
  posthog_min_version character varying(20),
  posthog_max_version character varying(20),
  parameters jsonb NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_batchexport (
  id uuid NOT NULL,
  name text NOT NULL,
  "interval" character varying(64) NOT NULL,
  paused boolean NOT NULL,
  deleted boolean NOT NULL,
  created_at timestamp with time zone NOT NULL,
  last_updated_at timestamp with time zone NOT NULL,
  last_paused_at timestamp with time zone,
  start_at timestamp with time zone,
  end_at timestamp with time zone,
  schema jsonb,
  model character varying(64),
  filters jsonb,
  timezone character varying(240) NOT NULL,
  interval_offset integer,
  team_id integer NOT NULL,
  destination_id uuid NOT NULL,
  source_id uuid,
  last_modified_by_id integer,
  incremental_mode character varying(64) DEFAULT 'APPEND'::character varying NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_batchexportdestination (
  id uuid NOT NULL,
  type character varying(64) NOT NULL,
  config jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  last_updated_at timestamp with time zone NOT NULL,
  integration_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_buttontile (
  id uuid NOT NULL,
  url character varying(2000) NOT NULL,
  text character varying(200) NOT NULL,
  placement character varying(10) NOT NULL,
  style character varying(10) NOT NULL,
  last_modified_at timestamp with time zone NOT NULL,
  created_by_id integer,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_changerequest (
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone,
  id uuid NOT NULL,
  action_key character varying(128) NOT NULL,
  action_version integer NOT NULL,
  resource_type character varying(64) NOT NULL,
  resource_id character varying(128),
  intent jsonb NOT NULL,
  intent_display jsonb NOT NULL,
  policy_snapshot jsonb NOT NULL,
  validation_status character varying(16) NOT NULL,
  validation_errors jsonb,
  validated_at timestamp with time zone,
  state character varying(16) NOT NULL,
  expires_at timestamp with time zone NOT NULL,
  applied_at timestamp with time zone,
  apply_error text NOT NULL,
  result_data jsonb,
  applied_by_id integer,
  created_by_id integer,
  organization_id uuid NOT NULL,
  team_id integer NOT NULL,
  owner_kind character varying(64),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_cohort (
  id integer NOT NULL,
  name character varying(400),
  description character varying(1000) NOT NULL,
  deleted boolean NOT NULL,
  filters jsonb,
  query jsonb,
  version integer,
  pending_version integer,
  count integer,
  created_at timestamp with time zone,
  is_calculating boolean NOT NULL,
  last_calculation timestamp with time zone,
  last_calculation_duration_ms integer,
  errors_calculating integer NOT NULL,
  last_error_at timestamp with time zone,
  last_backfill_person_properties_at timestamp with time zone,
  last_realtime_cohort_calculation_at timestamp with time zone,
  is_static boolean NOT NULL,
  kind character varying(50),
  cohort_type character varying(50),
  groups jsonb NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  last_backfill_events_at timestamp with time zone,
  filters_shape_hash character varying(64),
  behavioral_filters_shape_hash character varying(64),
  condition_type jsonb,
  person_filters_shape_hash character varying(64),
  last_import_total_count integer,
  last_import_unmatched_count integer,
  realtime_enabled_at timestamp with time zone,
  realtime_ready_notify_user_id bigint,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_cohortpeople (
  id bigint NOT NULL,
  version integer,
  cohort_id integer NOT NULL,
  person_id bigint NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_comment (
  id uuid NOT NULL,
  content text,
  version integer NOT NULL,
  created_at timestamp with time zone NOT NULL,
  deleted boolean,
  item_id character varying(72),
  item_context jsonb,
  scope character varying(79) NOT NULL,
  created_by_id integer,
  source_comment_id uuid,
  team_id integer NOT NULL,
  rich_content jsonb,
  completed_at timestamp with time zone,
  completed_by_id integer,
  is_task boolean,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_dashboard (
  id bigint NOT NULL,
  name character varying(400),
  description text NOT NULL,
  pinned boolean NOT NULL,
  created_at timestamp with time zone NOT NULL,
  deleted boolean NOT NULL,
  last_accessed_at timestamp with time zone,
  last_refresh timestamp with time zone,
  filters jsonb NOT NULL,
  variables jsonb,
  breakdown_colors jsonb,
  creation_mode character varying(16) NOT NULL,
  quick_filter_ids jsonb,
  deprecated_tags character varying(32)[],
  tags character varying(32)[],
  share_token character varying(400),
  is_shared boolean NOT NULL,
  created_by_id integer,
  data_color_theme_id integer,
  team_id integer NOT NULL,
  customization jsonb DEFAULT '{}'::jsonb NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_dashboarditem (
  id bigint NOT NULL,
  name character varying(400),
  derived_name character varying(400),
  description character varying(400),
  filters jsonb NOT NULL,
  filters_hash character varying(400),
  query jsonb,
  query_metadata jsonb,
  "order" integer,
  deleted boolean NOT NULL,
  saved boolean NOT NULL,
  created_at timestamp with time zone,
  refreshing boolean NOT NULL,
  is_sample boolean NOT NULL,
  short_id character varying(12) NOT NULL,
  favorited boolean NOT NULL,
  refresh_attempt integer,
  last_modified_at timestamp with time zone NOT NULL,
  last_refresh timestamp with time zone,
  layouts jsonb NOT NULL,
  color character varying(400),
  updated_at timestamp with time zone NOT NULL,
  type character varying(400),
  funnel integer,
  deprecated_tags character varying(32)[],
  tags character varying(32)[],
  created_by_id integer,
  dashboard_id bigint,
  dive_dashboard_id bigint,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_dashboardtemplate (
  id uuid NOT NULL,
  template_name character varying(400),
  dashboard_description character varying(400),
  dashboard_filters jsonb,
  tiles jsonb,
  variables jsonb,
  tags character varying(255)[],
  created_at timestamp with time zone,
  deleted boolean,
  image_url character varying(8201),
  scope character varying(24),
  availability_contexts character varying(255)[],
  is_featured boolean NOT NULL,
  created_by_id integer,
  team_id integer,
  customization jsonb,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_dashboardtile (
  id bigint NOT NULL,
  layouts jsonb NOT NULL,
  color character varying(400),
  filters_hash character varying(400),
  last_refresh timestamp with time zone,
  refreshing boolean,
  refresh_attempt integer,
  filters_overrides jsonb,
  show_description boolean,
  transparent_background boolean,
  deleted boolean,
  button_tile_id uuid,
  dashboard_id bigint NOT NULL,
  text_id bigint,
  team_id integer NOT NULL,
  widget_id uuid,
  badge character varying(20),
  group_key character varying(100),
  insight_id bigint,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_dashboardwidget (
  id uuid NOT NULL,
  widget_type character varying(64) NOT NULL,
  name character varying(400),
  description text NOT NULL,
  config jsonb NOT NULL,
  last_modified_at timestamp with time zone NOT NULL,
  created_by_id integer,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_datacolortheme (
  id integer NOT NULL,
  name character varying(100) NOT NULL,
  colors jsonb NOT NULL,
  team_id integer,
  created_at timestamp with time zone,
  created_by_id integer,
  deleted boolean,
  project_id bigint,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_datadeletionrequest (
  id uuid NOT NULL,
  team_id integer NOT NULL,
  request_type character varying(40) NOT NULL,
  start_time timestamp with time zone,
  end_time timestamp with time zone,
  events character varying(1024)[] NOT NULL,
  properties character varying(1024)[] NOT NULL,
  status character varying(40) NOT NULL,
  count bigint,
  part_count integer,
  parts_size bigint,
  parts_row_count bigint,
  stats_calculated_at timestamp with time zone,
  notes text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  criteria_updated_at timestamp with time zone,
  requires_approval boolean NOT NULL,
  approved boolean NOT NULL,
  approved_at timestamp with time zone,
  approved_by_id integer,
  created_by_id integer,
  criteria_updated_by_id integer,
  max_timestamp timestamp with time zone,
  min_timestamp timestamp with time zone,
  created_by_staff boolean,
  execution_mode character varying(20) NOT NULL,
  person_drop_events boolean,
  person_drop_profiles boolean,
  person_drop_recordings boolean,
  delete_all_events boolean NOT NULL,
  hogql_predicate text NOT NULL,
  person_distinct_ids character varying(400)[] NOT NULL,
  person_uuids uuid[] NOT NULL,
  attempt_count integer NOT NULL,
  first_executed_at timestamp with time zone,
  last_executed_at timestamp with time zone,
  person_properties character varying(1024)[],
  property_removal_marker timestamp with time zone,
  last_dagster_run_id character varying(255),
  approved_automatically boolean NOT NULL,
  hogql_query text DEFAULT ''::text NOT NULL,
  hogql_variables jsonb DEFAULT '{}'::jsonb NOT NULL,
  submission_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_datawarehousesavedquery (
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone,
  deleted boolean,
  deleted_at timestamp with time zone,
  id uuid NOT NULL,
  name character varying(128) NOT NULL,
  latest_error text,
  columns jsonb,
  external_tables jsonb,
  query jsonb,
  status character varying(64),
  last_run_at timestamp with time zone,
  sync_frequency_interval interval,
  is_materialized boolean,
  deleted_name character varying(128),
  origin character varying,
  is_test boolean NOT NULL,
  expires_at timestamp with time zone,
  created_by_id integer,
  managed_viewset_id uuid,
  table_id uuid,
  team_id integer NOT NULL,
  semantic_enrichment_hash character varying(64),
  column_order jsonb,
  incremental_config jsonb,
  incremental_state jsonb,
  query_revision uuid,
  query_updated_at timestamp with time zone,
  folder_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_datawarehousetable (
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone,
  deleted boolean,
  deleted_at timestamp with time zone,
  id uuid NOT NULL,
  name character varying(128) NOT NULL,
  format character varying(128) NOT NULL,
  url_pattern character varying(500) NOT NULL,
  queryable_folder character varying(500),
  columns jsonb,
  options jsonb NOT NULL,
  row_count bigint,
  size_in_s3_mib double precision,
  created_by_id integer,
  credential_id uuid,
  team_id integer NOT NULL,
  external_data_source_id uuid,
  column_order jsonb,
  created_via character varying(20),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_earlyaccessfeature (
  id uuid NOT NULL,
  name character varying(200) NOT NULL,
  description text NOT NULL,
  stage character varying(40) NOT NULL,
  documentation_url character varying(800) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  feature_flag_id integer,
  team_id integer NOT NULL,
  payload jsonb NOT NULL,
  created_by_id integer,
  assigned_user_id integer,
  assigned_role_id uuid,
  image_url character varying(800) DEFAULT ''::character varying NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingalert (
  id uuid NOT NULL,
  name text NOT NULL,
  enabled boolean NOT NULL,
  triggers jsonb NOT NULL,
  filters jsonb NOT NULL,
  throttle_seconds integer NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingalertdestination (
  id uuid NOT NULL,
  channel_type text NOT NULL,
  config jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  alert_id uuid NOT NULL,
  integration_id integer,
  team_id integer NOT NULL,
  consecutive_failures integer DEFAULT 0 NOT NULL,
  last_delivered_at timestamp with time zone,
  last_error text DEFAULT ''::text NOT NULL,
  last_failure_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingalertthread (
  id uuid NOT NULL,
  external_ref jsonb NOT NULL,
  root_headline text NOT NULL,
  delivered_notification_ids jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  alert_id uuid NOT NULL,
  destination_id uuid NOT NULL,
  issue_id uuid NOT NULL,
  team_id integer NOT NULL,
  pending_claimed_at timestamp with time zone,
  pending_notification_id character varying(64),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingassignmentrule (
  id uuid NOT NULL,
  order_key integer NOT NULL,
  bytecode jsonb NOT NULL,
  filters jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  disabled_data jsonb,
  role_id uuid,
  team_id integer NOT NULL,
  user_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingautocapturecontrols (
  id uuid NOT NULL,
  library character varying(24) NOT NULL,
  match_type character varying(24) NOT NULL,
  sample_rate numeric(3,2) NOT NULL,
  linked_feature_flag jsonb,
  event_triggers text[],
  url_triggers jsonb[],
  url_blocklist jsonb[],
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingbypassrule (
  id uuid NOT NULL,
  filters jsonb NOT NULL,
  bytecode jsonb,
  disabled_data jsonb,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  order_key integer NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingexternalreference (
  id uuid NOT NULL,
  provider text,
  external_id text,
  external_context jsonb,
  created_at timestamp with time zone NOT NULL,
  integration_id integer NOT NULL,
  issue_id uuid NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackinggroup (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  fingerprint text[] NOT NULL,
  merged_fingerprints text[] NOT NULL,
  status character varying(40) NOT NULL,
  assignee_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackinggroupingrule (
  id uuid NOT NULL,
  bytecode jsonb NOT NULL,
  filters jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  disabled_data jsonb,
  order_key integer NOT NULL,
  description text,
  role_id uuid,
  team_id integer NOT NULL,
  user_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissue (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  status text NOT NULL,
  name text,
  description text,
  team_id integer NOT NULL,
  severity text,
  state_updated_at timestamp with time zone,
  last_received_at timestamp with time zone,
  resolved_at timestamp with time zone,
  resolved_until text,
  latest_release_id uuid,
  latest_release_created_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissueassignment (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  issue_id uuid NOT NULL,
  role_id uuid,
  user_id integer,
  team_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissuechange (
  id uuid NOT NULL,
  issue_id uuid NOT NULL,
  kind text NOT NULL,
  data jsonb DEFAULT '{}'::jsonb NOT NULL,
  snapshot jsonb DEFAULT '{}'::jsonb NOT NULL,
  operation_id uuid NOT NULL,
  bulk boolean DEFAULT false NOT NULL,
  actor_type text NOT NULL,
  actor_user_id integer,
  actor_automation_id uuid,
  causation_id uuid,
  depth smallint DEFAULT 0 NOT NULL,
  event_uuid uuid,
  event_timestamp timestamp with time zone,
  created_at timestamp with time zone DEFAULT statement_timestamp() NOT NULL,
  dispatched_at timestamp with time zone,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissuecohort (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  cohort_id integer NOT NULL,
  issue_id uuid NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissuefingerprint (
  id bigint NOT NULL,
  fingerprint text NOT NULL,
  version bigint NOT NULL,
  issue_id uuid NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissuefingerprintv2 (
  id uuid NOT NULL,
  fingerprint text NOT NULL,
  version bigint NOT NULL,
  first_seen timestamp with time zone,
  created_at timestamp with time zone NOT NULL,
  issue_id uuid NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissuesummary (
  id uuid NOT NULL,
  content jsonb NOT NULL,
  input_hash character varying(64) NOT NULL,
  model character varying(128) NOT NULL,
  generated_at timestamp with time zone NOT NULL,
  checked_at timestamp with time zone NOT NULL,
  issue_id uuid NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissuetag (
  id uuid NOT NULL,
  key character varying(64) NOT NULL,
  value boolean,
  probability double precision,
  source character varying(32) NOT NULL,
  model character varying(128),
  question_version smallint NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  issue_id uuid NOT NULL,
  set_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingissuetagrule (
  id uuid NOT NULL,
  key character varying(64) NOT NULL,
  label character varying(128) NOT NULL,
  description text NOT NULL,
  filters jsonb NOT NULL,
  bytecode jsonb NOT NULL,
  version smallint NOT NULL,
  order_key integer NOT NULL,
  disabled_data jsonb,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  color character varying(16),
  kind character varying(32) DEFAULT 'property'::character varying NOT NULL,
  question text DEFAULT ''::text NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingrecommendation (
  id uuid NOT NULL,
  type character varying(64) NOT NULL,
  meta jsonb NOT NULL,
  computed_at timestamp with time zone,
  dismissed_at timestamp with time zone,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  status character varying(16) NOT NULL,
  status_changed_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingrelease (
  id uuid NOT NULL,
  hash_id text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  version text NOT NULL,
  project text NOT NULL,
  metadata jsonb,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingsettings (
  team_id integer NOT NULL,
  project_rate_limit_value integer,
  project_rate_limit_bucket_size_minutes integer,
  per_issue_rate_limit_value integer,
  per_issue_rate_limit_bucket_size_minutes integer,
  linear_status_sync_enabled boolean DEFAULT false NOT NULL,
  adaptive_ingestion_enabled boolean DEFAULT false NOT NULL,
  ai_issue_summaries_enabled boolean DEFAULT false NOT NULL,
  auto_resolve_after_days smallint,
  PRIMARY KEY (team_id)
);

CREATE TABLE posthog_errortrackingseverityrule (
  id uuid NOT NULL,
  filters jsonb NOT NULL,
  bytecode jsonb NOT NULL,
  severity text NOT NULL,
  order_key integer NOT NULL,
  disabled_data jsonb,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingspikedetectionconfig (
  team_id integer NOT NULL,
  snooze_duration_minutes integer NOT NULL,
  multiplier integer NOT NULL,
  threshold integer NOT NULL,
  PRIMARY KEY (team_id)
);

CREATE TABLE posthog_errortrackingspikeevent (
  id uuid NOT NULL,
  detected_at timestamp with time zone NOT NULL,
  computed_baseline double precision NOT NULL,
  current_bucket_value integer NOT NULL,
  issue_id uuid NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingstackframe (
  id uuid NOT NULL,
  raw_id text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  contents jsonb NOT NULL,
  resolved boolean NOT NULL,
  context jsonb,
  symbol_set_id uuid,
  team_id integer NOT NULL,
  part integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingsuppressionrule (
  id uuid NOT NULL,
  filters jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  order_key integer NOT NULL,
  team_id integer NOT NULL,
  bytecode jsonb,
  disabled_data jsonb,
  sampling_rate double precision NOT NULL,
  built_in_key character varying(64),
  built_in_hash character varying(64),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_errortrackingsymbolset (
  id uuid NOT NULL,
  ref text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  storage_ptr text,
  failure_reason text,
  content_hash text,
  last_used timestamp with time zone,
  release_id uuid,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_evaluationcontext (
  id uuid NOT NULL,
  name character varying(255) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  hidden_from_suggestions boolean DEFAULT false NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_eventdefinition (
  id uuid NOT NULL,
  name character varying(400) NOT NULL,
  created_at timestamp with time zone,
  last_seen_at timestamp with time zone,
  query_usage_30_day integer,
  volume_30_day integer,
  enforcement_mode character varying(10) NOT NULL,
  project_id bigint,
  team_id integer NOT NULL,
  promoted_property character varying(400),
  scheduled_deletion_at timestamp with time zone,
  ingestion_stopped_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_eventproperty (
  id bigint NOT NULL,
  event character varying(400) NOT NULL,
  property character varying(400) NOT NULL,
  project_id bigint,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_experiment (
  id bigint NOT NULL,
  name character varying(400) NOT NULL,
  description character varying(3000),
  filters jsonb NOT NULL,
  parameters jsonb,
  secondary_metrics jsonb,
  start_date timestamp with time zone,
  end_date timestamp with time zone,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  archived boolean NOT NULL,
  deleted boolean DEFAULT false NOT NULL,
  type character varying(40),
  variants jsonb,
  exposure_criteria jsonb,
  metrics jsonb,
  metrics_secondary jsonb,
  primary_metrics_ordered_uuids jsonb,
  secondary_metrics_ordered_uuids jsonb,
  stats_config jsonb,
  scheduling_config jsonb,
  status character varying(20),
  conclusion character varying(30),
  conclusion_comment text,
  created_by_id integer,
  exposure_cohort_id integer,
  feature_flag_id integer NOT NULL,
  holdout_id bigint,
  team_id integer NOT NULL,
  only_count_matured_users boolean NOT NULL,
  running_time_calculation jsonb,
  feature_flag_auto_archived boolean DEFAULT false NOT NULL,
  excluded_variants text[],
  flag_cleanup_task_id uuid,
  repository character varying(255),
  version integer,
  feature_flag_rule_snapshot jsonb,
  feature_flag_rule_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_experimentholdout (
  id bigint NOT NULL,
  name character varying(400) NOT NULL,
  description character varying(400),
  filters jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_exportedasset (
  id integer NOT NULL,
  export_format character varying(100) NOT NULL,
  content bytea,
  created_at timestamp with time zone NOT NULL,
  expires_after timestamp with time zone,
  export_context jsonb,
  content_location text,
  exception text,
  exception_type character varying(255),
  failure_type character varying(255),
  is_system boolean,
  access_token character varying(400),
  created_by_id integer,
  dashboard_id bigint,
  insight_id bigint,
  team_id integer NOT NULL,
  source_authentication character varying(32),
  source_credential_id character varying(50),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_externaldatasource (
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone,
  deleted boolean,
  deleted_at timestamp with time zone,
  id uuid NOT NULL,
  source_id character varying(400) NOT NULL,
  connection_id character varying(400) NOT NULL,
  destination_id character varying(400),
  sync_frequency character varying(128) NOT NULL,
  status character varying(400) NOT NULL,
  source_type character varying(128) NOT NULL,
  job_inputs jsonb,
  connection_metadata jsonb,
  are_tables_created boolean NOT NULL,
  prefix character varying(100),
  description character varying(400),
  created_via character varying(20),
  access_method character varying(32) NOT NULL,
  revenue_analytics_enabled boolean,
  created_by_id integer,
  team_id integer NOT NULL,
  direct_query_enabled boolean NOT NULL,
  api_version character varying(128),
  auto_sync_new_schemas boolean NOT NULL,
  auto_sync_schema_patterns jsonb,
  credentials_integration_id character varying(64),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_featureflag (
  id integer NOT NULL,
  key character varying(400) NOT NULL,
  name text NOT NULL,
  filters jsonb NOT NULL,
  rollout_percentage integer,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone,
  deleted boolean NOT NULL,
  active boolean NOT NULL,
  version integer,
  ensure_experience_continuity boolean,
  has_enriched_analytics boolean,
  is_remote_configuration boolean,
  has_encrypted_payloads boolean,
  evaluation_runtime character varying(10),
  bucketing_identifier character varying(50),
  last_called_at timestamp with time zone,
  created_by_id integer,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  usage_dashboard_id bigint,
  archived boolean DEFAULT false NOT NULL,
  condition_ids character varying(36)[],
  replica_of_id integer,
  rollback_suggestions_disabled boolean DEFAULT false NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_featureflagdashboards (
  id integer NOT NULL,
  created_at timestamp with time zone,
  updated_at timestamp with time zone,
  dashboard_id bigint NOT NULL,
  feature_flag_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_featureflagevaluationcontext (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  evaluation_context_id uuid NOT NULL,
  feature_flag_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_featureflaghashkeyoverride (
  id integer NOT NULL,
  feature_flag_key character varying(400) NOT NULL,
  hash_key character varying(400) NOT NULL,
  person_id bigint NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_featureflagoverride (
  id integer NOT NULL,
  override_value jsonb NOT NULL,
  feature_flag_id integer NOT NULL,
  team_id integer NOT NULL,
  user_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_filesystem (
  id uuid NOT NULL,
  path text NOT NULL,
  type character varying(100) NOT NULL,
  ref character varying(100),
  href text,
  meta jsonb,
  created_at timestamp with time zone NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  depth integer,
  project_id bigint,
  shortcut boolean,
  surface character varying(100),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_flatpersonoverride (
  id bigint NOT NULL,
  team_id bigint NOT NULL,
  old_person_id uuid NOT NULL,
  override_person_id uuid NOT NULL,
  oldest_event timestamp with time zone NOT NULL,
  version bigint,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_group (
  id integer NOT NULL,
  group_key character varying(400) NOT NULL,
  group_type_index integer NOT NULL,
  group_properties jsonb DEFAULT '{}'::jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  properties_last_updated_at jsonb DEFAULT '{}'::jsonb NOT NULL,
  properties_last_operation jsonb DEFAULT '{}'::jsonb NOT NULL,
  version bigint NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_grouptypemapping (
  id integer NOT NULL,
  group_type character varying(400) NOT NULL,
  group_type_index integer NOT NULL,
  name_singular character varying(400),
  name_plural character varying(400),
  team_id integer NOT NULL,
  project_id bigint,
  detail_dashboard_id integer,
  default_columns text[],
  created_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_heatmapsaved (
  id uuid NOT NULL,
  short_id character varying(12) NOT NULL,
  name character varying(400),
  url character varying(2000) NOT NULL,
  data_url character varying(2000),
  target_widths jsonb NOT NULL,
  type character varying(20) NOT NULL,
  status character varying(20) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  exception text,
  deleted boolean NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  block_consent_modals boolean NOT NULL,
  is_prewarm boolean DEFAULT false NOT NULL,
  source character varying(20) DEFAULT 'server'::character varying NOT NULL,
  last_viewed_at timestamp with time zone,
  next_history_capture_at timestamp with time zone,
  history_configuration_revision uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_hogflow (
  id uuid NOT NULL,
  name character varying(400),
  description text NOT NULL,
  version integer NOT NULL,
  status character varying(20) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  trigger jsonb NOT NULL,
  trigger_masking jsonb,
  conversion jsonb,
  exit_condition character varying(100) NOT NULL,
  edges jsonb NOT NULL,
  actions jsonb NOT NULL,
  abort_action character varying(400),
  variables jsonb,
  billable_action_types jsonb,
  draft jsonb,
  draft_updated_at timestamp with time zone,
  created_by_id integer,
  team_id integer NOT NULL,
  action_redirects jsonb,
  draft_encrypted_inputs text,
  encrypted_inputs text,
  email_sending_rate_limit jsonb,
  origin_product character varying(40),
  email_sending_paused_at timestamp with time zone,
  email_sending_paused_reason text DEFAULT ''::text NOT NULL,
  email_sending_resumed_at timestamp with time zone,
  email_sending_warned_at timestamp with time zone,
  email_sending_paused_by character varying(16) DEFAULT ''::character varying NOT NULL,
  source_record character varying(255),
  disabled_from_active boolean DEFAULT false NOT NULL,
  entry_attempt_id uuid,
  first_real_send_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_hogfunction (
  id uuid NOT NULL,
  name character varying(400),
  description text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  deleted boolean NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  enabled boolean NOT NULL,
  type character varying(24),
  kind character varying(24),
  icon_url text,
  hog text NOT NULL,
  bytecode jsonb,
  transpiled text,
  inputs_schema jsonb,
  inputs jsonb,
  encrypted_inputs text,
  filters jsonb,
  mappings jsonb,
  masking jsonb,
  template_id character varying(400),
  execution_order smallint,
  batch_export_id uuid,
  created_by_id integer,
  team_id integer NOT NULL,
  hog_function_template_id uuid,
  draft jsonb,
  draft_updated_at timestamp with time zone,
  draft_encrypted_inputs text,
  version integer DEFAULT 1 NOT NULL,
  last_terraform_read_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_hogfunctiontemplate (
  id uuid NOT NULL,
  template_id character varying(255) NOT NULL,
  sha character varying(100) NOT NULL,
  name character varying(400) NOT NULL,
  description text,
  code text NOT NULL,
  code_language character varying(20) NOT NULL,
  inputs_schema jsonb NOT NULL,
  bytecode jsonb,
  type character varying(50) NOT NULL,
  status character varying(20) NOT NULL,
  category jsonb NOT NULL,
  kind character varying(50),
  free boolean NOT NULL,
  icon_url character varying,
  filters jsonb,
  masking jsonb,
  mapping_templates jsonb,
  mappings jsonb,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_identityproviderconfig (
  id uuid NOT NULL,
  name character varying(255) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  saml_entity_id character varying(512),
  saml_acs_url character varying(512),
  saml_x509_cert text,
  scim_enabled boolean NOT NULL,
  scim_bearer_token character varying(255),
  id_jag_issuer_url character varying(512),
  id_jag_jwks_url character varying(512),
  id_jag_allowed_clients character varying(256)[],
  organization_id uuid NOT NULL,
  config_scope character varying(4),
  domain_scope character varying(8),
  saml_relay_state character varying(36),
  scim_slug character varying(36),
  oidc_client_id character varying(512) DEFAULT ''::character varying NOT NULL,
  oidc_credentials jsonb,
  oidc_issuer_url character varying(512) DEFAULT ''::character varying NOT NULL,
  id_jag_registered_by_application_id uuid,
  scim_token_digest character varying(128),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_insightvariable (
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone,
  id uuid NOT NULL,
  name character varying(400) NOT NULL,
  code_name character varying(400),
  type character varying(128) NOT NULL,
  default_value jsonb,
  "values" jsonb,
  created_by_id integer,
  team_id integer NOT NULL,
  is_multi boolean DEFAULT false NOT NULL,
  values_query text,
  values_query_connection_id text,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_instancesetting (
  id integer NOT NULL,
  key character varying(128) NOT NULL,
  raw_value character varying(1024) NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_integration (
  id integer NOT NULL,
  kind character varying(32) NOT NULL,
  config jsonb NOT NULL,
  sensitive_config jsonb NOT NULL,
  errors text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  integration_id text,
  repository_cache jsonb NOT NULL,
  repository_cache_updated_at timestamp with time zone,
  row_version bigint DEFAULT 0 NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_llmprompt (
  id uuid NOT NULL,
  name character varying(255) NOT NULL,
  prompt jsonb NOT NULL,
  version integer NOT NULL,
  is_latest boolean NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  deleted boolean NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  version_description character varying(400),
  config jsonb,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_llmpromptdependency (
  id uuid NOT NULL,
  parent_name character varying(255) NOT NULL,
  child_name character varying(255) NOT NULL,
  child_version integer,
  child_label character varying(128),
  created_at timestamp with time zone NOT NULL,
  prompt_id uuid NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_llmpromptlabel (
  id uuid NOT NULL,
  name character varying(128) NOT NULL,
  prompt_name character varying(255) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  prompt_id uuid NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_materializedcolumnslot (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  created_by_id integer,
  updated_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  slot_index smallint,
  state character varying(20) NOT NULL,
  error_message text,
  backfill_temporal_run_id character varying(400),
  property_definition_id uuid NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_notebook (
  id uuid NOT NULL,
  short_id character varying(12) NOT NULL,
  title character varying(256),
  content jsonb,
  text_content text,
  deleted boolean NOT NULL,
  visibility character varying(20) NOT NULL,
  version integer NOT NULL,
  created_at timestamp with time zone NOT NULL,
  last_modified_at timestamp with time zone NOT NULL,
  created_by_id integer,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  kernel_cpu_cores double precision,
  kernel_memory_gb double precision,
  kernel_idle_timeout_seconds integer,
  variables jsonb,
  app_draft jsonb,
  app_published jsonb,
  app_revision integer DEFAULT 0 NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_oauthaccesstoken (
  token text NOT NULL,
  token_checksum character varying(64) NOT NULL,
  expires timestamp with time zone NOT NULL,
  scope text NOT NULL,
  created timestamp with time zone NOT NULL,
  updated timestamp with time zone NOT NULL,
  id uuid NOT NULL,
  scoped_teams integer[],
  scoped_organizations character varying(100)[],
  application_id uuid,
  id_token_id uuid,
  user_id integer,
  impersonated_by_id integer,
  label character varying(40) DEFAULT ''::character varying NOT NULL,
  sandbox_task_id uuid,
  supports_step_up boolean DEFAULT false NOT NULL,
  source_refresh_token_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_organization (
  id uuid NOT NULL,
  name character varying(64) NOT NULL,
  slug character varying(48) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  plugins_access_level smallint NOT NULL,
  for_internal_metrics boolean NOT NULL,
  is_member_join_email_enabled boolean NOT NULL,
  customer_id character varying(200),
  usage jsonb,
  setup_section_2_completed boolean NOT NULL,
  personalization jsonb NOT NULL,
  domain_whitelist character varying(256)[] NOT NULL,
  enforce_2fa boolean,
  available_product_features jsonb[],
  never_drop_data boolean,
  customer_trust_scores jsonb,
  is_ai_data_processing_approved boolean,
  members_can_invite boolean,
  is_platform boolean,
  session_cookie_age integer,
  members_can_use_personal_api_keys boolean NOT NULL,
  allow_publicly_shared_resources boolean NOT NULL,
  default_anonymize_ips boolean NOT NULL,
  is_active boolean,
  is_not_active_reason text,
  is_pending_deletion boolean,
  is_ai_training_opted_in boolean,
  is_ai_training_locked boolean,
  is_ai_training_cta_shown boolean,
  members_can_create_projects boolean,
  members_can_see_org_members boolean DEFAULT true NOT NULL,
  enforce_verified_domains boolean,
  has_active_subscription boolean,
  read_only_mcp_access boolean,
  uses_most_specific_access_resolution boolean,
  member_notice jsonb,
  default_role_id uuid,
  logo_media_id uuid,
  is_ai_data_processing_locked boolean,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_organizationdomain (
  id uuid NOT NULL,
  domain character varying(128) NOT NULL,
  verification_challenge character varying(128) NOT NULL,
  verified_at timestamp with time zone,
  last_verification_retry timestamp with time zone,
  jit_provisioning_enabled boolean NOT NULL,
  sso_enforcement character varying(28) NOT NULL,
  organization_id uuid NOT NULL,
  id_jag_allowed_clients character varying(256)[],
  id_jag_issuer_url character varying(512),
  id_jag_jwks_url character varying(512),
  saml_acs_url character varying(512),
  saml_entity_id character varying(512),
  saml_x509_cert text,
  scim_bearer_token character varying(255),
  scim_enabled boolean NOT NULL,
  identity_provider_config_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_organizationinvite (
  id uuid NOT NULL,
  target_email character varying(254),
  first_name character varying(30) NOT NULL,
  emailing_attempt_made boolean NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  message text,
  organization_id uuid NOT NULL,
  level smallint NOT NULL,
  private_project_access jsonb,
  is_setup_delegation boolean NOT NULL,
  email_suppressed boolean DEFAULT false NOT NULL,
  created_by_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_organizationmembership (
  id uuid NOT NULL,
  level smallint NOT NULL,
  joined_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  organization_id uuid NOT NULL,
  user_id integer NOT NULL,
  invited_by_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_pendingpersonoverride (
  id bigint NOT NULL,
  team_id bigint NOT NULL,
  old_person_id uuid NOT NULL,
  override_person_id uuid NOT NULL,
  oldest_event timestamp with time zone NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_person (
  id bigint NOT NULL,
  created_at timestamp with time zone NOT NULL,
  properties_last_updated_at jsonb,
  properties_last_operation jsonb,
  properties jsonb DEFAULT '{}'::jsonb NOT NULL,
  is_identified boolean DEFAULT false NOT NULL,
  uuid uuid NOT NULL,
  version bigint,
  is_user_id integer,
  team_id integer NOT NULL,
  last_seen_at timestamp with time zone,
  is_deleted boolean DEFAULT false NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_personalapikey (
  id character varying(50) NOT NULL,
  label character varying(40) NOT NULL,
  value character varying(50),
  secure_value character varying(300),
  created_at timestamp with time zone NOT NULL,
  last_used_at timestamp with time zone,
  team_id integer,
  user_id integer NOT NULL,
  scoped_organizations character varying(100)[],
  scoped_teams integer[],
  scopes character varying(100)[] NOT NULL,
  mask_value character varying(11),
  last_rolled_at timestamp with time zone,
  description text,
  expires_at timestamp with time zone,
  provisioned_by_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_persondistinctid (
  id bigint NOT NULL,
  distinct_id character varying(400) NOT NULL,
  version bigint,
  person_id bigint NOT NULL,
  team_id integer NOT NULL,
  is_deleted boolean DEFAULT false NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_personlessdistinctid (
  id bigint NOT NULL,
  distinct_id character varying(400) NOT NULL,
  is_merged boolean DEFAULT false NOT NULL,
  created_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_personoverride (
  id bigint NOT NULL,
  oldest_event timestamp with time zone NOT NULL,
  version bigint,
  team_id bigint NOT NULL,
  old_person_id integer NOT NULL,
  override_person_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_personoverridemapping (
  id integer NOT NULL,
  uuid uuid NOT NULL,
  team_id bigint NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_pluginconfig (
  id integer NOT NULL,
  enabled boolean NOT NULL,
  "order" integer NOT NULL,
  config jsonb NOT NULL,
  error jsonb,
  web_token character varying(64),
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  name character varying(400),
  description character varying(1000),
  deleted boolean,
  filters jsonb,
  match_action_id bigint,
  plugin_id integer NOT NULL,
  team_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_project (
  id bigint NOT NULL,
  name character varying(200) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  organization_id uuid NOT NULL,
  product_description text,
  updated_at timestamp with time zone,
  is_pending_deletion boolean,
  deletion_scheduled_at timestamp with time zone,
  logo_media_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_projectsecretapikey (
  id character varying(50) NOT NULL,
  label character varying(40) NOT NULL,
  mask_value character varying(11),
  secure_value character varying(300),
  created_at timestamp with time zone NOT NULL,
  last_used_at timestamp with time zone,
  last_rolled_at timestamp with time zone,
  scopes character varying(100)[],
  created_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_propertydefinition (
  id uuid NOT NULL,
  name character varying(400) NOT NULL,
  is_numerical boolean NOT NULL,
  property_type character varying(50),
  type smallint NOT NULL,
  group_type_index smallint,
  property_type_format character varying(50),
  volume_30_day integer,
  query_usage_30_day integer,
  project_id bigint,
  team_id integer NOT NULL,
  warehouse_origin jsonb,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_proxyrecord (
  id uuid NOT NULL,
  domain character varying(64) NOT NULL,
  target_cname character varying(256) NOT NULL,
  status character varying NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  organization_id uuid NOT NULL,
  message character varying(1024),
  root_redirect_url character varying(1024),
  cloudflare_activation_state smallint DEFAULT 0 NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_revokedteamsecrettoken (
  id integer NOT NULL,
  secure_value character varying(300) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_scheduledchange (
  id integer NOT NULL,
  record_id character varying(200) NOT NULL,
  model_name character varying(100) NOT NULL,
  payload jsonb NOT NULL,
  scheduled_at timestamp with time zone NOT NULL,
  executed_at timestamp with time zone,
  failure_reason text,
  failure_count integer NOT NULL,
  is_recurring boolean NOT NULL,
  recurrence_interval character varying(20),
  last_executed_at timestamp with time zone,
  cron_expression character varying(100),
  end_date timestamp with time zone,
  timezone character varying(240),
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  team_id integer NOT NULL,
  change_request_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_schemapropertygroup (
  id uuid NOT NULL,
  name character varying(400) NOT NULL,
  description text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  created_by_id integer,
  project_id bigint,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_schemapropertygroupproperty (
  id uuid NOT NULL,
  name character varying(400) NOT NULL,
  property_type character varying(50) NOT NULL,
  is_required boolean NOT NULL,
  description text NOT NULL,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  property_group_id uuid NOT NULL,
  is_optional_in_types boolean NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_sessionrecording (
  id uuid NOT NULL,
  session_id character varying(200) NOT NULL,
  created_at timestamp with time zone,
  team_id integer NOT NULL,
  click_count integer,
  deleted boolean,
  distinct_id character varying(400),
  duration integer,
  end_time timestamp with time zone,
  keypress_count integer,
  start_time timestamp with time zone,
  start_url character varying(512),
  active_seconds integer,
  console_error_count integer,
  console_log_count integer,
  console_warn_count integer,
  inactive_seconds integer,
  mouse_activity_count integer,
  retention_period_days integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_sessionrecordingevent (
  id integer NOT NULL,
  created_at timestamp with time zone,
  "timestamp" timestamp with time zone NOT NULL,
  distinct_id character varying(200) NOT NULL,
  session_id character varying(200) NOT NULL,
  window_id character varying(200),
  snapshot_data jsonb NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_sessionrecordingplaylist (
  id integer NOT NULL,
  short_id character varying(12) NOT NULL,
  name character varying(400),
  derived_name character varying(400),
  description text NOT NULL,
  pinned boolean NOT NULL,
  deleted boolean NOT NULL,
  filters jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  last_modified_at timestamp with time zone NOT NULL,
  is_static boolean NOT NULL,
  created_by_id integer,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  last_counted_at timestamp with time zone,
  type character varying(50),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_sessionrecordingplaylistitem (
  id integer NOT NULL,
  session_id character varying(200),
  created_at timestamp with time zone NOT NULL,
  deleted boolean,
  playlist_id integer NOT NULL,
  recording_id character varying(200),
  PRIMARY KEY (id)
);

CREATE TABLE posthog_sessionrecordingviewed (
  id integer NOT NULL,
  created_at timestamp with time zone,
  session_id character varying(200) NOT NULL,
  team_id integer NOT NULL,
  user_id integer NOT NULL,
  bulk_viewed boolean NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_sharepassword (
  id integer NOT NULL,
  password_hash character varying(128) NOT NULL,
  created_at timestamp with time zone NOT NULL,
  note character varying(100),
  is_active boolean NOT NULL,
  created_by_id integer,
  sharing_configuration_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_sharingconfiguration (
  id integer NOT NULL,
  created_at timestamp with time zone NOT NULL,
  enabled boolean NOT NULL,
  access_token character varying(400),
  team_id integer NOT NULL,
  recording_id character varying(200),
  expires_at timestamp with time zone,
  settings jsonb,
  password_required boolean NOT NULL,
  shared_by_id integer,
  dashboard_id bigint,
  insight_id bigint,
  interviewee_context_id uuid,
  notebook_id uuid,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_subscription (
  id integer NOT NULL,
  title character varying(100),
  target_type character varying(10) NOT NULL,
  target_value text NOT NULL,
  frequency character varying(10) NOT NULL,
  "interval" integer NOT NULL,
  count integer,
  byweekday character varying(10)[],
  bysetpos integer,
  start_date timestamp with time zone NOT NULL,
  until_date timestamp with time zone,
  next_delivery_date timestamp with time zone,
  created_at timestamp with time zone NOT NULL,
  deleted boolean NOT NULL,
  enabled boolean NOT NULL,
  summary_enabled boolean NOT NULL,
  summary_prompt_guide character varying(500) NOT NULL,
  created_by_id integer,
  dashboard_id bigint,
  insight_id bigint,
  integration_id integer,
  team_id integer NOT NULL,
  prompt text,
  ai_prompt_config jsonb NOT NULL,
  ai_query_plan jsonb,
  delivery_config jsonb NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_subscription_dashboard_export_insights (
  id integer NOT NULL,
  subscription_id integer NOT NULL,
  insight_id bigint NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_survey (
  id uuid NOT NULL,
  name character varying(400) NOT NULL,
  description text NOT NULL,
  type character varying(40) NOT NULL,
  conditions jsonb,
  questions jsonb,
  appearance jsonb,
  created_at timestamp with time zone NOT NULL,
  start_date timestamp with time zone,
  end_date timestamp with time zone,
  updated_at timestamp with time zone NOT NULL,
  archived boolean NOT NULL,
  responses_limit integer,
  response_sampling_start_date timestamp with time zone,
  response_sampling_interval_type character varying(6),
  response_sampling_interval integer,
  response_sampling_limit integer,
  response_sampling_daily_limits jsonb,
  iteration_count integer,
  iteration_frequency_days integer,
  iteration_start_dates timestamp with time zone[],
  current_iteration integer,
  current_iteration_start_date timestamp with time zone,
  schedule character varying(40),
  enable_partial_responses boolean,
  enable_iframe_embedding boolean NOT NULL,
  headline_summary text,
  headline_response_count integer,
  question_summaries jsonb,
  form_content jsonb,
  translations jsonb,
  is_publicly_shareable boolean,
  created_by_id integer,
  internal_response_sampling_flag_id integer,
  internal_targeting_flag_id integer,
  linked_flag_id integer,
  linked_insight_id bigint,
  targeting_flag_id integer,
  team_id integer NOT NULL,
  base_language character varying(20) NOT NULL,
  repeat_until_stopped boolean,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_tag (
  id uuid NOT NULL,
  name character varying(255) NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_taggeditem (
  id uuid NOT NULL,
  tag_id uuid NOT NULL,
  content_type_id integer,
  object_id integer,
  object_uuid uuid,
  team_id integer,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_team (
  id integer NOT NULL,
  uuid uuid NOT NULL,
  api_token character varying(200) NOT NULL,
  app_urls character varying(200)[] NOT NULL,
  name character varying(200) NOT NULL,
  slack_incoming_webhook character varying(500),
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  anonymize_ips boolean NOT NULL,
  completed_snippet_onboarding boolean NOT NULL,
  ingested_event boolean NOT NULL,
  session_recording_opt_in boolean NOT NULL,
  capture_console_log_opt_in boolean,
  signup_token character varying(200),
  is_demo boolean NOT NULL,
  access_control boolean NOT NULL,
  inject_web_apps boolean,
  test_account_filters jsonb NOT NULL,
  test_account_filters_default_checked boolean,
  path_cleaning_filters jsonb,
  timezone character varying(240) NOT NULL,
  data_attributes jsonb NOT NULL,
  person_display_name_properties character varying(400)[],
  live_events_columns text[],
  recording_domains character varying(200)[],
  correlation_config jsonb,
  session_recording_retention_period_days integer,
  plugins_opt_in boolean NOT NULL,
  opt_out_capture boolean NOT NULL,
  event_names jsonb NOT NULL,
  event_names_with_usage jsonb NOT NULL,
  event_properties jsonb NOT NULL,
  event_properties_with_usage jsonb NOT NULL,
  event_properties_numerical jsonb NOT NULL,
  organization_id uuid NOT NULL,
  capture_performance_opt_in boolean,
  session_recording_version character varying(24),
  autocapture_opt_out boolean,
  autocapture_exceptions_opt_in boolean,
  extra_settings jsonb,
  autocapture_exceptions_errors_to_ignore jsonb,
  has_completed_onboarding_for jsonb,
  week_start_day smallint,
  surveys_opt_in boolean,
  session_recording_linked_flag jsonb,
  session_recording_minimum_duration_milliseconds integer,
  session_recording_sample_rate numeric(3,2),
  external_data_workspace_id character varying(400),
  session_recording_network_payload_capture_config jsonb,
  external_data_workspace_last_synced_at timestamp with time zone,
  session_replay_config jsonb,
  project_id bigint NOT NULL,
  heatmaps_opt_in boolean,
  modifiers jsonb,
  autocapture_web_vitals_opt_in boolean,
  autocapture_web_vitals_allowed_metrics jsonb,
  survey_config jsonb,
  session_recording_url_trigger_config jsonb[],
  person_processing_opt_out boolean,
  session_recording_url_blocklist_config jsonb[],
  capture_dead_clicks boolean,
  session_recording_event_trigger_config text[],
  cookieless_server_hash_mode smallint,
  default_data_theme integer,
  human_friendly_comparison_periods boolean,
  flags_persistence_default boolean,
  revenue_tracking_config jsonb,
  api_query_rate_limit character varying(32),
  onboarding_tasks jsonb,
  session_recording_masking_config jsonb,
  parent_team_id integer,
  session_recording_trigger_match_type_config character varying(24),
  secret_api_token character varying(200),
  secret_api_token_backup character varying(200),
  base_currency character varying(3),
  drop_events_older_than interval,
  feature_flag_confirmation_enabled boolean,
  feature_flag_confirmation_message text,
  session_recording_retention_period character varying(3) NOT NULL,
  web_analytics_pre_aggregated_tables_enabled boolean,
  web_analytics_pre_aggregated_tables_version character varying(10),
  default_evaluation_environments_enabled boolean,
  receive_org_level_activity_logs boolean,
  business_model character varying(10),
  require_evaluation_environment_tags boolean,
  product_tours_opt_in boolean,
  conversations_enabled boolean,
  conversations_settings jsonb,
  logs_settings jsonb,
  default_evaluation_contexts_enabled boolean,
  require_evaluation_contexts boolean,
  proactive_tasks_enabled boolean,
  session_recording_trigger_groups jsonb,
  llm_gateway_revoked_at timestamp with time zone,
  llm_gateway_enabled_at timestamp with time zone,
  ingested_production_event boolean DEFAULT false NOT NULL,
  ingested_production_event_last_checked_at timestamp with time zone,
  llm_gateway_overspend_allowance_usd numeric(20,6),
  event_retention_months smallint DEFAULT 84 NOT NULL,
  primary_dashboard_id bigint,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_teamdefaultevaluationcontext (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  evaluation_context_id uuid NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_text (
  id bigint NOT NULL,
  body character varying(4000),
  last_modified_at timestamp with time zone NOT NULL,
  created_by_id integer,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  agent_context text,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_threshold (
  created_at timestamp with time zone NOT NULL,
  id uuid NOT NULL,
  name character varying(255) NOT NULL,
  configuration jsonb NOT NULL,
  created_by_id integer,
  insight_id bigint NOT NULL,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_uploadedmedia (
  id uuid NOT NULL,
  created_at timestamp with time zone NOT NULL,
  media_location text,
  content_type text,
  file_name text,
  created_by_id integer,
  team_id integer NOT NULL,
  project_id bigint,
  pending boolean NOT NULL,
  purpose character varying(100),
  size_bytes integer,
  archived_at timestamp with time zone,
  height integer,
  width integer,
  serving_disabled_at timestamp with time zone,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_user (
  id integer NOT NULL,
  password character varying(128) NOT NULL,
  last_login timestamp with time zone,
  first_name character varying(150) NOT NULL,
  last_name character varying(150) NOT NULL,
  is_staff boolean NOT NULL,
  is_active boolean NOT NULL,
  date_joined timestamp with time zone NOT NULL,
  uuid uuid NOT NULL,
  email character varying(254) NOT NULL,
  temporary_token character varying(200),
  distinct_id character varying(200),
  email_opt_in boolean,
  partial_notification_settings jsonb,
  anonymize_data boolean,
  toolbar_mode character varying(200),
  events_column_config jsonb NOT NULL,
  current_organization_id uuid,
  current_team_id integer,
  is_email_verified boolean,
  pending_email character varying(254),
  requested_password_reset_at timestamp with time zone,
  has_seen_product_intro_for jsonb,
  theme_mode character varying(20),
  strapi_id smallint,
  hedgehog_config jsonb,
  role_at_organization character varying(64),
  allow_sidebar_suggestions boolean,
  shortcut_position character varying(20),
  allow_impersonation boolean,
  passkeys_enabled_for_2fa boolean,
  requested_2fa_reset_at timestamp with time zone,
  onboarding_skipped_at timestamp with time zone,
  onboarding_skipped_reason character varying(32),
  onboarding_skipped_organization_id uuid,
  onboarding_delegated_to_organization_id uuid,
  onboarding_delegation_accepted_at timestamp with time zone,
  onboarding_delegated_to_invite_id uuid,
  hide_mcp_hints boolean DEFAULT false NOT NULL,
  credentials_reviewed_at timestamp with time zone,
  ui_configuration jsonb,
  type character varying(32) DEFAULT 'human'::character varying NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_user_integration (
  id uuid NOT NULL,
  kind character varying(32) NOT NULL,
  integration_id text NOT NULL,
  config jsonb NOT NULL,
  sensitive_config jsonb NOT NULL,
  repository_cache jsonb NOT NULL,
  repository_cache_updated_at timestamp with time zone,
  created_at timestamp with time zone NOT NULL,
  updated_at timestamp with time zone NOT NULL,
  user_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_webanalyticsfilterpreset (
  id uuid NOT NULL,
  short_id character varying(12) NOT NULL,
  name character varying(400) NOT NULL,
  description text NOT NULL,
  pinned boolean NOT NULL,
  deleted boolean NOT NULL,
  filters jsonb NOT NULL,
  created_at timestamp with time zone NOT NULL,
  last_modified_at timestamp with time zone NOT NULL,
  created_by_id integer,
  last_modified_by_id integer,
  team_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE posthog_webauthncredential (
  id uuid NOT NULL,
  credential_id bytea NOT NULL,
  label character varying(200) NOT NULL,
  public_key bytea NOT NULL,
  algorithm integer NOT NULL,
  counter integer NOT NULL,
  transports jsonb NOT NULL,
  verified boolean NOT NULL,
  created_at timestamp with time zone NOT NULL,
  user_id integer NOT NULL,
  PRIMARY KEY (id)
);

CREATE TABLE social_auth_usersocialauth (
  id bigint NOT NULL,
  provider character varying(32) NOT NULL,
  uid character varying(255) NOT NULL,
  user_id integer NOT NULL,
  created timestamp with time zone NOT NULL,
  modified timestamp with time zone NOT NULL,
  extra_data jsonb NOT NULL,
  PRIMARY KEY (id)
);
