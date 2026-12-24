//! The tables that queries see, and how each of their columns is read.

use std::collections::{BTreeSet, HashMap};

use app_core::ids::TeamId;
use app_core::teams::PERSON_NAMES;
use chrono_tz::Tz;

use super::bots::virtual_property;
use super::channel::{ChannelRule, Entry, channel_type, domain_type};
use super::error::{Error, Result, Span};
use super::sql::*;
use super::types::{Base, Type};

/// What a query is compiled for.
#[derive(Debug, Clone)]
pub struct Environment {
    pub team: TeamId,
    pub timezone: Tz,
    pub week_starts_monday: bool,
    /// Person properties are the current ones, not those as of the event.
    pub person_properties_current: bool,
    /// See `Team::person_names`.
    pub person_names: Vec<String>,
    /// Properties that are not text.
    pub property_types: HashMap<(PropertyOwner, String), PropertyType>,
    /// Names of group types and their index, such as `company`.
    pub group_types: Vec<(String, u8)>,
    /// Cohorts of the project that have been calculated for this team.
    pub cohorts: Vec<Cohort>,
    /// What path cleaning replaces: patterns and what comes instead.
    pub path_cleaning: Vec<(String, String)>,
    /// Actions of the project.
    pub actions: Vec<Action>,
    /// Rules of the team for `$channel_type`.
    pub channel_rules: Vec<ChannelRule>,
    /// The table `sessions` has all sessions. Else they are made from the events.
    pub has_sessions: bool,
    /// Its sessions have their counts of events too. Without `has_sessions` this says nothing.
    pub has_session_counts: bool,
    /// Issues of error tracking that were merged, and into which. Events keep the old one.
    pub merged_issues: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PropertyOwner {
    Event,
    Person,
    Group(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertyType {
    Numeric,
    Boolean,
    DateTime,
}

#[derive(Debug, Clone)]
pub struct Action {
    pub id: i64,
    pub name: String,
    /// JSON text. Every query has all actions of the project and needs few of them, and as
    /// values they can take many times as much memory.
    pub steps: String,
    pub pinned_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone)]
pub struct Cohort {
    pub id: i64,
    pub name: String,
    /// Members are read at this version. Never calculated: 0, and no members.
    pub version: i64,
}

impl Environment {
    pub fn new(team: TeamId) -> Self {
        Self {
            team,
            timezone: Tz::UTC,
            week_starts_monday: false,
            person_properties_current: true,
            property_types: HashMap::new(),
            group_types: vec![],
            cohorts: vec![],
            path_cleaning: vec![],
            person_names: PERSON_NAMES.map(str::to_owned).to_vec(),
            actions: vec![],
            channel_rules: vec![],
            has_sessions: false,
            has_session_counts: false,
            merged_issues: vec![],
        }
    }
}

/// A table by the name that queries use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Events,
    Persons,
    /// All group types, or one of them when joined to events.
    Groups(Option<u8>),
    Sessions,
    CohortPeople,
    Replays,
    Logs,
    Spans,
}

pub(crate) struct ColumnInfo {
    pub name: &'static str,
    pub base: Base,
    /// Part of `SELECT *`.
    pub star: bool,
    pub about: &'static str,
}

const fn column(name: &'static str, base: Base, about: &'static str) -> ColumnInfo {
    let star = true;
    ColumnInfo {
        name,
        base,
        star,
        about,
    }
}

const fn hidden(name: &'static str, base: Base, about: &'static str) -> ColumnInfo {
    let star = false;
    ColumnInfo {
        name,
        base,
        star,
        about,
    }
}

const EVENTS: &[ColumnInfo] = &[
    column("uuid", Base::Uuid, "Id of the event"),
    column(
        "event",
        Base::String,
        "Name of the event, such as $pageview",
    ),
    column("properties", Base::Json, "Properties of the event"),
    column("timestamp", Base::UtcTime, "When it happened"),
    column("distinct_id", Base::String, "Id the SDK gave to the user"),
    column(
        "elements_chain",
        Base::String,
        "Clicked element and its parents",
    ),
    column("created_at", Base::UtcTime, "When it was received"),
    column("person_id", Base::Uuid, "The person, after merges"),
    column("$session_id", Base::String, "Session of the event"),
    column("$window_id", Base::String, "Browser tab of the event"),
    column("$group_0", Base::String, "Key of the group of type 0"),
    column("$group_1", Base::String, "Key of the group of type 1"),
    column("$group_2", Base::String, "Key of the group of type 2"),
    column("$group_3", Base::String, "Key of the group of type 3"),
    column("$group_4", Base::String, "Key of the group of type 4"),
    hidden(
        "person_mode",
        Base::String,
        "full, propertyless or force_upgrade",
    ),
    hidden(
        "event_person_id",
        Base::Uuid,
        "The person at the time of the event",
    ),
    hidden(
        "elements_chain_href",
        Base::String,
        "Link of the clicked element",
    ),
    hidden("elements_chain_texts", Base::Array, "Texts of the elements"),
    hidden("elements_chain_ids", Base::Array, "Ids of the elements"),
    hidden(
        "elements_chain_elements",
        Base::Array,
        "Kinds of the elements",
    ),
    hidden(
        "issue_id",
        Base::Uuid,
        "Issue of error tracking, after merges",
    ),
    hidden("$virt_is_bot", Base::Bool, "Whether a program sent it"),
    hidden("$virt_bot_name", Base::String, "Such as Googlebot"),
    hidden("$virt_bot_operator", Base::String, "Such as Google"),
    hidden(
        "$virt_traffic_type",
        Base::String,
        "Regular, Bot, AI Agent or Automation",
    ),
    hidden(
        "$virt_traffic_category",
        Base::String,
        "Such as regular or search_crawler",
    ),
];

const PERSONS: &[ColumnInfo] = &[
    column("id", Base::Uuid, "Id of the person"),
    column(
        "created_at",
        Base::UtcTime,
        "When the person was first seen",
    ),
    column("properties", Base::Json, "Current properties"),
    column(
        "is_identified",
        Base::Bool,
        "Whether the person was identified",
    ),
    hidden("last_seen_at", Base::UtcTime, "Time of the last event"),
];

const GROUPS: &[ColumnInfo] = &[
    column("index", Base::Int, "Index of the group type"),
    column("key", Base::String, "Key of the group"),
    column("created_at", Base::UtcTime, "When the group was first seen"),
    column("properties", Base::Json, "Current properties"),
];

const COHORT_PEOPLE: &[ColumnInfo] = &[
    column("person_id", Base::Uuid, "Member of the cohort"),
    column("cohort_id", Base::Int, "Id of the cohort"),
    hidden("sign", Base::Int, "Always 1"),
    hidden("version", Base::Int, "Which calculation of the cohort"),
];

const SESSIONS: &[ColumnInfo] = &[
    column("session_id", Base::String, "Same as events.$session_id"),
    hidden("id", Base::String, "Same as session_id"),
    column("distinct_id", Base::String, "Last distinct id"),
    column("$start_timestamp", Base::UtcTime, "First event"),
    column("$end_timestamp", Base::UtcTime, "Last event"),
    column(
        "$session_duration",
        Base::Int,
        "Seconds from first to last event",
    ),
    hidden("duration", Base::Int, "Same as $session_duration"),
    column("$urls", Base::Array, "All URLs"),
    column("$num_uniq_urls", Base::Int, "Number of URLs"),
    column("$pageview_count", Base::Int, "Number of $pageview events"),
    column(
        "$autocapture_count",
        Base::Int,
        "Number of $autocapture events",
    ),
    column("$screen_count", Base::Int, "Number of $screen events"),
    column(
        "$is_bounce",
        Base::Bool,
        "One page, no clicks, under 10 seconds",
    ),
    column("$entry_current_url", Base::String, "First URL"),
    column("$entry_pathname", Base::String, "Path of the first URL"),
    column("$entry_hostname", Base::String, "Host of the first URL"),
    column("$end_current_url", Base::String, "Last URL"),
    column("$end_pathname", Base::String, "Path of the last URL"),
    column("$end_hostname", Base::String, "Host of the last URL"),
    hidden(
        "$exit_current_url",
        Base::String,
        "Same as $end_current_url",
    ),
    hidden("$exit_pathname", Base::String, "Same as $end_pathname"),
    column(
        "$entry_referring_domain",
        Base::String,
        "First referring domain",
    ),
    column("$entry_utm_source", Base::String, "First utm_source"),
    column("$entry_utm_campaign", Base::String, "First utm_campaign"),
    column("$entry_utm_medium", Base::String, "First utm_medium"),
    column("$entry_utm_term", Base::String, "First utm_term"),
    column("$entry_utm_content", Base::String, "First utm_content"),
    column("$entry_gclid", Base::String, "First gclid"),
    column("$entry_gad_source", Base::String, "First gad_source"),
    column("$entry_fbclid", Base::String, "First fbclid"),
    column(
        "$channel_type",
        Base::String,
        "Where the visitor came from, such as Organic Search",
    ),
    hidden(
        "$last_external_click_url",
        Base::String,
        "Last link to another site that was clicked",
    ),
    hidden("$ad_ids", Base::String, "Names of all ad ids"),
    hidden("$person_id", Base::Uuid, "Person of the first event"),
    hidden(
        "$pages",
        Base::Array,
        "The times of page views and screens, as numbers",
    ),
    hidden("$entry_gclsrc", Base::String, "First gclsrc"),
    hidden("$entry_dclid", Base::String, "First dclid"),
    hidden("$entry_gbraid", Base::String, "First gbraid"),
    hidden("$entry_wbraid", Base::String, "First wbraid"),
    hidden("$entry_msclkid", Base::String, "First msclkid"),
    hidden("$entry_twclid", Base::String, "First twclid"),
    hidden("$entry_li_fat_id", Base::String, "First li_fat_id"),
    hidden("$entry_mc_cid", Base::String, "First mc_cid"),
    hidden("$entry_igshid", Base::String, "First igshid"),
    hidden("$entry_ttclid", Base::String, "First ttclid"),
    hidden("$entry__kx", Base::String, "First _kx"),
    hidden("$entry_irclid", Base::String, "First irclid"),
];

const REPLAYS: &[ColumnInfo] = &[
    column("session_id", Base::String, "Same as events.$session_id"),
    column("distinct_id", Base::String, "Id the SDK gave to the user"),
    column("start_time", Base::UtcTime, "Start of the recording"),
    column("end_time", Base::UtcTime, "End of the recording"),
    hidden("min_first_timestamp", Base::UtcTime, "Same as start_time"),
    hidden("max_last_timestamp", Base::UtcTime, "Same as end_time"),
    hidden("_timestamp", Base::UtcTime, "Same as end_time"),
    hidden("is_deleted", Base::Int, "Always 0"),
    hidden(
        "person_id",
        Base::Uuid,
        "Who used the distinct id, by the events",
    ),
    column("first_url", Base::String, "First URL"),
    column("click_count", Base::Int, "Number of clicks"),
    column("keypress_count", Base::Int, "Number of key presses"),
    column("mouse_activity_count", Base::Int, "Number of mouse events"),
    column("active_milliseconds", Base::Int, "Time with activity"),
    column("console_log_count", Base::Int, "Number of console messages"),
    column(
        "console_warn_count",
        Base::Int,
        "Number of console warnings",
    ),
    column("console_error_count", Base::Int, "Number of console errors"),
    column("size", Base::Int, "Bytes stored"),
    column("event_count", Base::Int, "Number of recorded events"),
    column("message_count", Base::Int, "Number of uploads"),
    column("snapshot_source", Base::String, "web or mobile"),
];

/// Attributes are read as `attributes.name`. NULL if one is missing.
const LOGS: &[ColumnInfo] = &[
    column("uuid", Base::Uuid, "Id of the log line"),
    column("timestamp", Base::UtcTime, "When it was written"),
    column("observed_timestamp", Base::UtcTime, "When it was received"),
    column("body", Base::String, "The text"),
    hidden("message", Base::String, "Same as body"),
    column("severity_text", Base::String, "Such as info or error"),
    column(
        "severity_number",
        Base::Int,
        "1 to 24, 17 and up are errors",
    ),
    hidden("level", Base::String, "Same as severity_text"),
    column("service_name", Base::String, "The service that wrote it"),
    column("trace_id", Base::String, "Same as trace_spans.trace_id"),
    column("span_id", Base::String, "Same as trace_spans.span_id"),
    column("attributes", Base::Map, "Attributes of the line"),
    column(
        "resource_attributes",
        Base::Map,
        "Attributes of the service",
    ),
    column(
        "resource_fingerprint",
        Base::Int,
        "Same for the same service",
    ),
    column("instrumentation_scope", Base::String, "The library"),
    column(
        "event_name",
        Base::String,
        "Name of the event, if it is one",
    ),
    hidden("time_bucket", Base::UtcTime, "The day in UTC"),
];

const SPANS: &[ColumnInfo] = &[
    column("uuid", Base::Uuid, "Id of the row"),
    column("trace_id", Base::String, "Id of the trace"),
    column("span_id", Base::String, "Id of the span"),
    column("parent_span_id", Base::String, "The span around it"),
    column("is_root_span", Base::Bool, "Whether no span is around it"),
    column("name", Base::String, "Name of what was done"),
    column("kind", Base::Int, "2 is a server, 3 a client"),
    column("timestamp", Base::UtcTime, "Start"),
    column("end_time", Base::UtcTime, "End"),
    column("observed_timestamp", Base::UtcTime, "When it was received"),
    column("duration_nano", Base::Int, "Billionths of a second"),
    column("status_code", Base::Int, "0 unknown, 1 good, 2 error"),
    hidden("status_message", Base::String, "Why it failed"),
    hidden("trace_state", Base::String, "What tracing systems pass on"),
    column("service_name", Base::String, "The service"),
    column("attributes", Base::Map, "Attributes of the span"),
    column(
        "resource_attributes",
        Base::Map,
        "Attributes of the service",
    ),
    column(
        "resource_fingerprint",
        Base::Int,
        "Same for the same service",
    ),
    column("instrumentation_scope", Base::String, "The library"),
    column("events", Base::Array, "Events in the span, each as JSON"),
    column("links", Base::Array, "Links to other spans, each as JSON"),
    hidden("time_bucket", Base::UtcTime, "The day in UTC"),
];

/// Columns of persons in PostHog that say where they came from first.
const FIRST_VISIT: [&str; 2] = [
    "$virt_initial_channel_type",
    "$virt_initial_referring_domain_type",
];

/// Names for `FROM`.
pub(crate) const TABLES: [(&str, View, &str); 8] = [
    ("events", View::Events, "All events"),
    ("persons", View::Persons, "All persons"),
    ("groups", View::Groups(None), "All groups"),
    ("sessions", View::Sessions, "Events by session"),
    ("cohort_people", View::CohortPeople, "Members of cohorts"),
    (
        "session_replay_events",
        View::Replays,
        "One row for each recording",
    ),
    ("logs", View::Logs, "All log lines"),
    ("trace_spans", View::Spans, "All spans of traces"),
];

/// A table by its name. PostHog's names can start with `posthog`.
pub(crate) fn table(name: &str) -> Option<View> {
    let name = name.strip_prefix("posthog.").unwrap_or(name);
    let found = TABLES.iter().find(|(known, ..)| *known == name);
    found.map(|(_, view, _)| *view)
}

impl View {
    pub(crate) fn columns(self) -> &'static [ColumnInfo] {
        match self {
            Self::Events => EVENTS,
            Self::Persons => PERSONS,
            Self::Groups(_) => GROUPS,
            Self::Sessions => SESSIONS,
            Self::CohortPeople => COHORT_PEOPLE,
            Self::Replays => REPLAYS,
            Self::Logs => LOGS,
            Self::Spans => SPANS,
        }
    }
}

/// One step into JSON: a name, or the number of an element from 1.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Key {
    Name(String),
    Index(i64),
    /// A value that is only known in ClickHouse.
    Value(Sql),
}

/// What compiling adds to while it goes on.
pub(crate) struct Shared<'a> {
    pub env: &'a Environment,
    pub params: Values,
    pub made: u32,
    /// What generated columns are called in the query, for error messages.
    pub labels: Vec<(Name, String)>,
    /// See [`super::Compiled::reads_whole_json`].
    pub whole_json: bool,
    /// See [`super::Compiled::finds_null`].
    pub finds_null: bool,
    /// See [`super::Options::own_columns`].
    pub own_columns: bool,
}

impl Shared<'_> {
    pub(crate) fn name(&mut self, kind: char) -> Name {
        self.made += 1;
        Name::Made(kind, self.made - 1)
    }

    pub(crate) fn text(&mut self, text: &str) -> Sql {
        self.params.add("String", ParamValue::Text(text.to_owned()))
    }

    pub(crate) fn timezone(&mut self) -> Sql {
        let name = self.env.timezone.name();
        self.text(name)
    }
}

/// Reads a value out of JSON as text: strings without quotes, other values as JSON.
/// NULL if it is missing or null.
pub(crate) fn json_value(shared: &mut Shared, json: Sql, path: &[Key]) -> Sql {
    let keys = path.iter().map(|key| match key {
        Key::Name(name) => shared.text(name),
        Key::Index(index) => Sql::Int(*index),
        Key::Value(value) => value.clone(),
    });
    let mut args = vec![json];
    args.extend(keys);
    args.push(Sql::Text("Nullable(String)"));
    func("JSONExtract", args)
}

/// Event properties that have a column of their own, which holds what [`json_value`]
/// gives: see 0003, 0004, 0006 and 0008 in `migrations/clickhouse`.
pub(crate) const PROPERTY_COLUMNS: [(&str, &str); 42] = [
    ("$current_url", "p_current_url"),
    ("$pathname", "p_pathname"),
    ("$host", "p_host"),
    ("$referring_domain", "p_referring_domain"),
    ("$browser", "p_browser"),
    ("$os", "p_os"),
    ("$device_type", "p_device_type"),
    ("$lib", "p_lib"),
    ("$screen_name", "p_screen_name"),
    ("$geoip_country_code", "p_geoip_country_code"),
    ("$geoip_subdivision_1_code", "p_geoip_subdivision_1_code"),
    ("$geoip_city_name", "p_geoip_city_name"),
    ("$browser_language", "p_browser_language"),
    ("$timezone", "p_timezone"),
    ("utm_source", "p_utm_source"),
    ("utm_medium", "p_utm_medium"),
    ("utm_campaign", "p_utm_campaign"),
    ("utm_content", "p_utm_content"),
    ("utm_term", "p_utm_term"),
    ("$window_id", "p_window_id"),
    ("$event_type", "p_event_type"),
    ("$feature_flag", "p_feature_flag"),
    ("$feature_flag_response", "p_feature_flag_response"),
    ("gclid", "p_gclid"),
    ("$exception_fingerprint", "p_exception_fingerprint"),
    ("$exception_issue_id", "p_exception_issue_id"),
    ("$ai_trace_id", "p_ai_trace_id"),
    ("$ai_session_id", "p_ai_session_id"),
    ("$ai_parent_id", "p_ai_parent_id"),
    ("$ai_model", "p_ai_model"),
    ("$ai_provider", "p_ai_provider"),
    ("$ai_total_cost_usd", "p_ai_total_cost_usd"),
    ("$ai_input_tokens", "p_ai_input_tokens"),
    ("$ai_output_tokens", "p_ai_output_tokens"),
    ("$ai_latency", "p_ai_latency"),
    ("$ai_is_error", "p_ai_is_error"),
    ("$prev_pageview_pathname", "p_prev_pageview_pathname"),
    ("$prev_pageview_duration", "p_prev_pageview_duration"),
    ("$external_click_url", "p_external_click_url"),
    ("fbclid", "p_fbclid"),
    ("gad_source", "p_gad_source"),
    ("$raw_user_agent", "p_raw_user_agent"),
];

/// The same for persons: see `migrations/clickhouse/0014_person_columns.sql`.
const PERSON_COLUMNS: [(&str, &str); 2] = [("email", "p_email"), ("name", "p_name")];

/// The JSON of all properties whose names do not start with `$`: see
/// `migrations/clickhouse/0007_custom_properties.sql`.
const CUSTOM: &str = "p_custom";

/// The JSON of the properties with a `$` in front, without those in [`LEFT_OUT`]: see
/// `migrations/clickhouse/0010_dollar_properties.sql`.
const DOLLAR: &str = "p_dollar";

/// They have a column, are large, or are something that nobody filters by. A property that
/// gets a column later stays out of this list, since stored events have it in `p_dollar`.
const LEFT_OUT: [&str; 84] = [
    "$current_url",
    "$pathname",
    "$host",
    "$referring_domain",
    "$browser",
    "$os",
    "$device_type",
    "$lib",
    "$screen_name",
    "$geoip_country_code",
    "$geoip_subdivision_1_code",
    "$geoip_city_name",
    "$browser_language",
    "$timezone",
    "$window_id",
    "$event_type",
    "$feature_flag",
    "$feature_flag_response",
    "$exception_fingerprint",
    "$exception_issue_id",
    "$ai_trace_id",
    "$ai_session_id",
    "$ai_parent_id",
    "$ai_model",
    "$ai_provider",
    "$ai_total_cost_usd",
    "$ai_input_tokens",
    "$ai_output_tokens",
    "$ai_latency",
    "$ai_is_error",
    "$prev_pageview_pathname",
    "$prev_pageview_duration",
    "$external_click_url",
    "$raw_user_agent",
    "$set",
    "$set_once",
    "$unset",
    "$elements",
    "$elements_chain",
    "$feature_flag_payloads",
    "$heatmap_data",
    "$snapshot_data",
    "$snapshot_items",
    "$web_vitals_LCP_event",
    "$web_vitals_INP_event",
    "$web_vitals_CLS_event",
    "$web_vitals_FCP_event",
    "$performance_raw",
    "$exception_list",
    "$exception_stack_trace_raw",
    "$exception_steps",
    "$ai_input",
    "$ai_output",
    "$ai_output_choices",
    "$ai_input_state",
    "$ai_output_state",
    "$ai_tools",
    "$ai_instructions",
    "$ai_model_parameters",
    "$insert_id",
    "$session_id",
    "$pageview_id",
    "$prev_pageview_id",
    "$device_id",
    "$time",
    "$sent_at",
    "$feature_flag_request_id",
    "$initialization_time",
    "$sdk_debug_extensions_init_time_ms",
    "$sdk_debug_extensions_init_method",
    "$lib_rate_limit_remaining_tokens",
    "$lib_custom_api_host",
    "$config_defaults",
    "$sdk_dist_channel",
    "$configured_session_timeout_ms",
    "$exception_capture_enabled_server_side",
    "$autocapture_disabled_server_side",
    "$web_vitals_enabled_server_side",
    "$dead_clicks_enabled_server_side",
    "$session_recording_network_payload_capture",
    "$session_recording_canvas_recording",
    "$recording_status",
    "$process_person_profile",
    "$groups",
];

/// One place in a query where a table is used. Collects the columns that the query
/// needs, and then becomes a subquery with only those.
pub(crate) struct TableUse {
    pub view: View,
    pub name: Name,
    columns: Vec<(Sql, Name)>,
    /// For sessions: the same columns made from the table `sessions`, if it has them.
    stored: Vec<Option<[Sql; 2]>>,
    /// The columns, by what is read.
    known: HashMap<String, Name>,
    /// Those of [`PROPERTY_COLUMNS`], [`CUSTOM`], [`DOLLAR`] and [`PERSON_COLUMNS`] that are
    /// read.
    more: BTreeSet<&'static str>,
    overrides: bool,
    /// Recordings: who used the distinct id, which only events know.
    owner: bool,
    /// Persons: when their last event was.
    last_seen: bool,
    person: Option<Box<TableUse>>,
    groups: [Option<Box<TableUse>>; 5],
    session: Option<Box<TableUse>>,
    /// For [`Self::period_start`].
    crossing: Option<Crossing>,
    /// Limits on the time of events, as operator and constant.
    bounds: Vec<(&'static str, Sql)>,
    /// The only person or group whose events are wanted.
    only: Option<Only>,
}

/// The sessions whose events are not all in the same periods as their start.
struct Crossing {
    table: Box<TableUse>,
    start: Sql,
    end: Sql,
    /// The first and the last moment of each period.
    periods: Vec<(Sql, Sql)>,
}

/// Names inside the subquery of a table.
const ROW: Name = Name::Fixed("r");
const OVERRIDE: Name = Name::Fixed("o");
const PERSON: Name = Name::Fixed("p");
const OWNER: Name = Name::Fixed("own");
const SESSION: Name = Name::Fixed("s");
const CROSSING: Name = Name::Fixed("x");
const GROUP: [Name; 5] = [
    Name::Fixed("g0"),
    Name::Fixed("g1"),
    Name::Fixed("g2"),
    Name::Fixed("g3"),
    Name::Fixed("g4"),
];

/// The columns of events with the keys of their groups.
const GROUP_KEYS: [&str; 5] = ["group_0", "group_1", "group_2", "group_3", "group_4"];

/// Longer sessions than this are not found by a filter on time.
const SESSION_DAYS: i64 = 3;

fn row(column: &'static str) -> Sql {
    Sql::Column(ROW, Name::Fixed(column))
}

fn equals(left: Sql, right: Sql) -> Sql {
    infix("=", left, right)
}

impl TableUse {
    pub(crate) fn new(view: View, name: Name) -> Self {
        Self {
            view,
            name,
            columns: vec![],
            stored: vec![],
            known: HashMap::new(),
            more: BTreeSet::new(),
            overrides: false,
            owner: false,
            last_seen: false,
            person: None,
            groups: Default::default(),
            session: None,
            crossing: None,
            bounds: vec![],
            only: None,
        }
    }

    /// The columns of `SELECT *`.
    pub(crate) fn star(&self) -> impl Iterator<Item = &'static str> + use<> {
        let columns = self.view.columns().iter();
        columns
            .filter(|column| column.star)
            .map(|column| column.name)
    }

    /// Whether `name` can be the first part of a field.
    pub(crate) fn has(&self, name: &str, env: &Environment) -> bool {
        let own = self.view.columns().iter().any(|column| column.name == name);
        let joined =
            ["person", "session", "poe", "pdi"].contains(&name) || group_index(name, env).is_some();
        let replay = self.view == View::Replays && name == "person";
        let first = self.view == View::Persons && FIRST_VISIT.contains(&name);
        let joined = self.view == View::Events && joined;
        own || replay || first || joined || name == "team_id"
    }

    /// A column by its path, such as `["person", "properties", "email"]`.
    pub(crate) fn column(
        &mut self,
        shared: &mut Shared,
        path: &[Key],
        span: Span,
    ) -> Result<(Sql, Type)> {
        let (sql, kind) = self.read(shared, path, span)?;
        Ok((self.made_column(shared, path, sql), kind))
    }

    /// An attribute without the question whether it is there: a missing one is empty.
    pub(crate) fn stored_attribute(
        &mut self,
        shared: &mut Shared,
        path: &[Key],
        span: Span,
    ) -> Result<Sql> {
        let (sql, _) = self.read(shared, path, span)?;
        // `if(mapContains(...), arrayElement(...), NULL)`
        let sql = match sql {
            Sql::Call(mut call) if call.args.len() == 3 => call.args.swap_remove(1),
            sql => sql,
        };
        Ok(self.made_column(shared, path, sql))
    }

    fn made_column(&mut self, shared: &mut Shared, path: &[Key], sql: Sql) -> Sql {
        let text = format!("{sql:?}");
        let name = match self.known.get(&text) {
            Some(name) => *name,
            None => {
                let name = shared.name('c');
                let label = path.iter().map(|key| match key {
                    Key::Name(name) => name.clone(),
                    Key::Index(index) => index.to_string(),
                    Key::Value(_) => "?".to_owned(),
                });
                let label = label.collect::<Vec<_>>().join(".");
                shared.labels.push((name, label));
                if self.view == View::Sessions {
                    let stored = match path {
                        [Key::Name(name)] if name == "team_id" => Some([sql.clone(), sql.clone()]),
                        [Key::Name(name)] => self.stored_session_column(shared, name),
                        _ => None,
                    };
                    self.stored.push(stored);
                }
                self.columns.push((sql, name));
                self.known.insert(text, name);
                name
            }
        };
        Sql::Column(self.name, name)
    }

    /// The generated name of a time column, if the query uses it.
    pub(crate) fn time_columns(&self) -> Vec<Sql> {
        let columns = self.columns.iter().filter(|(sql, _)| match self.view {
            View::Events => *sql == row("timestamp"),
            View::Sessions => *sql == session_start() || *sql == session_end(),
            View::Replays => *sql == replay_start() || *sql == replay_end(),
            _ => false,
        });
        columns
            .map(|(_, name)| Sql::Column(self.name, *name))
            .collect()
    }

    /// The generated name of the person's id, if the query uses it.
    pub(crate) fn person_column_name(&self) -> Option<Sql> {
        let person = merged_person();
        let is_person = |(sql, _): &&(Sql, Name)| self.view == View::Events && *sql == person;
        let (_, name) = self.columns.iter().find(is_person)?;
        Some(Sql::Column(self.name, *name))
    }

    /// The generated name of the id of the event, if the query uses it.
    pub(crate) fn event_column_name(&self) -> Option<Sql> {
        let is_id = |(sql, _): &&(Sql, Name)| self.view == View::Events && *sql == row("uuid");
        let (_, name) = self.columns.iter().find(is_id)?;
        Some(Sql::Column(self.name, *name))
    }

    /// The generated names of the keys of groups that the query uses.
    pub(crate) fn group_column_names(&self) -> Vec<(&'static str, Sql)> {
        let groups = GROUP_KEYS.into_iter().filter_map(|key| {
            let is_key = |(sql, _): &&(Sql, Name)| self.view == View::Events && *sql == row(key);
            let (_, name) = self.columns.iter().find(is_key)?;
            Some((key, Sql::Column(self.name, *name)))
        });
        groups.collect()
    }

    /// Limits what is read, when the query wants only this person or group, and only
    /// events of this time.
    pub(crate) fn limit_to(&mut self, only: Only, bounds: &[(&'static str, Sql)]) {
        self.only = Some(only);
        self.bounds = bounds.to_vec();
    }

    /// Limits what is read, when the query filters on a time column.
    pub(crate) fn limit_time(&mut self, bounds: &[(&'static str, Sql)]) {
        match self.view {
            View::Events => {
                if let Some(session) = &mut self.session {
                    session.limit_time(bounds);
                }
                if let Some(crossing) = &mut self.crossing {
                    crossing.table.limit_time(bounds);
                }
            }
            View::Sessions | View::Replays => {
                let days = || func("toIntervalDay", [Sql::Int(SESSION_DAYS)]);
                self.bounds.extend(bounds.iter().map(|(operator, limit)| {
                    let limit = limit.clone();
                    match *operator {
                        ">" | ">=" => (">=", infix("-", limit, days())),
                        _ => ("<=", infix("+", limit, days())),
                    }
                }));
            }
            _ => {}
        }
    }

    fn unknown(&self, name: &str, span: Span, env: &Environment) -> Error {
        let table = match self.view {
            View::Events => "events",
            View::Persons => "persons",
            View::Groups(_) => "groups",
            View::Sessions => "sessions",
            View::CohortPeople => "cohort_people",
            View::Replays => "session_replay_events",
            View::Logs => "logs",
            View::Spans => "trace_spans",
        };
        let error = Error::new(format!("Table `{table}` has no column `{name}`."), span);
        if name.starts_with('$') && self.view == View::Events {
            return error.suggest(format!("Did you mean `properties.{name}`?"));
        }
        if let Some(instead) = in_its_place(self.view, name) {
            return error.suggest(instead);
        }
        error.did_you_mean(name, self.names(env))
    }

    /// All names that can be the first part of a field.
    pub(crate) fn names<'e>(
        &self,
        env: &'e Environment,
    ) -> impl Iterator<Item = &'e str> + use<'e> {
        let events = self.view == View::Events;
        let own = self.view.columns().iter().map(|column| column.name);
        let groups = ["group_0", "group_1", "group_2", "group_3", "group_4"];
        let named = env.group_types.iter().map(|(name, _)| name.as_str());
        let joined = ["person", "session"].into_iter().chain(groups).chain(named);
        own.chain(joined.filter(move |_| events))
    }

    /// A property of the events that this table reads.
    fn event_property(&mut self, shared: &mut Shared, path: &[Key]) -> Sql {
        if let [Key::Name(name)] = path
            && let Some((_, column)) = PROPERTY_COLUMNS.iter().find(|(known, _)| known == name)
        {
            self.more.insert(column);
            return row(column);
        }
        if let Some(Key::Name(name)) = path.first()
            && !name.starts_with('$')
        {
            self.more.insert(CUSTOM);
            return json_value(shared, row(CUSTOM), path);
        }
        if let Some(Key::Name(name)) = path.first()
            && !LEFT_OUT.contains(&name.as_str())
        {
            self.more.insert(DOLLAR);
            return json_value(shared, row(DOLLAR), path);
        }
        shared.whole_json = true;
        json_value(shared, row("properties"), path)
    }

    /// A property of the persons that this table reads.
    fn person_property(&mut self, shared: &mut Shared, path: &[Key]) -> Sql {
        if let [Key::Name(name)] = path
            && let Some((_, column)) = PERSON_COLUMNS.iter().find(|(known, _)| known == name)
        {
            self.more.insert(column);
            return row(column);
        }
        json_value(shared, row("properties"), path)
    }

    /// `$virt_initial_channel_type` and the like: PostHog's columns that say where a person
    /// came from first. `properties` are those of the person.
    fn first_visit(
        &mut self,
        shared: &mut Shared,
        properties: &Sql,
        name: &str,
    ) -> Option<(Sql, Type)> {
        let mut read = |name: &str| {
            let path = [Key::Name(format!("$initial_{name}"))];
            match self.view {
                View::Persons => self.person_property(shared, &path),
                _ => json_value(shared, properties.clone(), &path),
            }
        };
        match name {
            "$virt_initial_channel_type" => {
                let entry = Entry {
                    source: read("utm_source"),
                    medium: read("utm_medium"),
                    campaign: read("utm_campaign"),
                    domain: read("referring_domain"),
                    url: read("current_url"),
                    gclid: read("gclid"),
                    fbclid: read("fbclid"),
                    gad_source: read("gad_source"),
                };
                Some((channel_type(shared, entry), Type::new(Base::String)))
            }
            "$virt_initial_referring_domain_type" => {
                let kind = domain_type(read("referring_domain"));
                Some((kind, Type::nullable(Base::String)))
            }
            _ => None,
        }
    }

    fn property(
        &mut self,
        shared: &mut Shared,
        owner: Option<PropertyOwner>,
        json: Sql,
        path: &[Key],
    ) -> (Sql, Type) {
        if path.is_empty() {
            return (json, Type::new(Base::Json));
        }
        if let (Some(PropertyOwner::Event), [Key::Name(name)]) = (owner, path)
            && name.starts_with("$virt_")
        {
            let mut read = |name: &str| self.event_property(shared, &[Key::Name(name.to_owned())]);
            let (agent, lib) = (read("$raw_user_agent"), read("$lib"));
            if let Some(found) = virtual_property(name, &agent, &lib) {
                return found;
            }
        }
        if let (Some(PropertyOwner::Person), [Key::Name(name)]) = (owner, path)
            && let Some(found) = self.first_visit(shared, &json, name)
        {
            return found;
        }
        let value = match owner {
            Some(PropertyOwner::Event) => self.event_property(shared, path),
            // Not those that an event has of its person at that time.
            Some(PropertyOwner::Person) if self.view == View::Persons => {
                self.person_property(shared, path)
            }
            _ => json_value(shared, json, path),
        };
        let known = match path {
            [Key::Name(name)] => {
                let types = &shared.env.property_types;
                owner.and_then(|owner| types.get(&(owner, name.clone())).copied())
            }
            _ => None,
        };
        match known {
            None => (value, Type::nullable(Base::String)),
            Some(PropertyType::Numeric) => (
                func("accurateCastOrNull", [value, Sql::Text("Float64")]),
                Type::nullable(Base::Float),
            ),
            Some(PropertyType::Boolean) => {
                let texts = Sql::Array(vec![Sql::Text("true"), Sql::Text("false")]);
                let values = Sql::Array(vec![Sql::Bool(true), Sql::Bool(false)]);
                (
                    func("transform", [value, texts, values, Sql::Null]),
                    Type::nullable(Base::Bool),
                )
            }
            Some(PropertyType::DateTime) => (
                func(
                    "parseDateTime64BestEffortOrNull",
                    [value, Sql::Int(6), shared.timezone()],
                ),
                Type::nullable(Base::Time),
            ),
        }
    }

    /// The expression for a column, in terms of the tables inside the subquery.
    fn read(&mut self, shared: &mut Shared, path: &[Key], span: Span) -> Result<(Sql, Type)> {
        let env = shared.env;
        let Some((Key::Name(first), rest)) = path.split_first() else {
            return Err(Error::new("A column has no name.", span));
        };
        let first = first.as_str();
        if self.view == View::Events {
            if let Some(index) = group_index(first, env) {
                return self.group_column(shared, index, rest, span);
            }
            match first {
                "person" | "poe" => return self.person_column(shared, rest, span),
                "session" if !rest.is_empty() => {
                    let session = || Box::new(TableUse::new(View::Sessions, SESSION));
                    let session = self.session.get_or_insert_with(session);
                    return session.column(shared, rest, span);
                }
                // PostHog's join to the ids of persons.
                "pdi" => match rest {
                    [Key::Name(name), more @ ..] if name == "person" => {
                        return self.person_column(shared, more, span);
                    }
                    [Key::Name(name)] if name == "person_id" || name == "distinct_id" => {
                        return self.read(shared, rest, span);
                    }
                    _ => {
                        let message = "`pdi` has only `person_id`, `distinct_id` and `person`.";
                        return Err(Error::new(message, span));
                    }
                },
                _ => {}
            }
        }
        if self.view == View::Events && first.starts_with("$virt_") {
            let known = self.view.columns().iter().any(|info| info.name == first);
            if known && rest.is_empty() {
                let owner = Some(PropertyOwner::Event);
                return Ok(self.property(shared, owner, row("properties"), path));
            }
        }
        if self.view == View::Replays && ["person", "person_id"].contains(&first) {
            return self.person_of_recording(
                shared,
                if first == "person" { rest } else { path },
                span,
            );
        }
        if first == "team_id" && rest.is_empty() {
            // Only ever the own one, so a condition with another finds nothing.
            return Ok((Sql::Int(env.team.0), Type::new(Base::Int)));
        }
        if self.view == View::Persons
            && rest.is_empty()
            && let Some(found) = self.first_visit(shared, &row("properties"), first)
        {
            return Ok(found);
        }
        if shared.own_columns
            && self.view == View::Events
            && rest.is_empty()
            && let Some(column) = [CUSTOM, DOLLAR].into_iter().find(|column| *column == first)
        {
            self.more.insert(column);
            return Ok((row(column), Type::new(Base::String)));
        }
        let info = self
            .view
            .columns()
            .iter()
            .find(|column| column.name == first);
        let Some(info) = info else {
            return Err(match (first, self.view) {
                ("person" | "session", View::Events) => {
                    let message = format!("`{first}` is not a column.");
                    Error::new(message, span)
                        .suggest(format!("Name a column of it, such as `{first}.id`."))
                }
                _ => self.unknown(first, span, env),
            });
        };
        if self.view == View::Persons && first == "last_seen_at" && rest.is_empty() {
            self.last_seen = true;
            let seen = Sql::Column(OWNER, Name::Fixed("seen"));
            return Ok((seen, Type::nullable(Base::UtcTime)));
        }
        if info.base == Base::Json {
            let owner = match self.view {
                View::Persons => Some(PropertyOwner::Person),
                View::Groups(Some(index)) => Some(PropertyOwner::Group(index)),
                // Every group type has its own properties.
                View::Groups(None) => None,
                _ => Some(PropertyOwner::Event),
            };
            return Ok(self.property(shared, owner, row("properties"), rest));
        }
        let kind = Type {
            base: info.base,
            nullable: first == "issue_id"
                || info.base == Base::String
                    && self.view == View::Sessions
                    && first.starts_with('$'),
        };
        let sql = match self.view {
            View::Events => self.event_column(shared, first),
            View::Persons | View::CohortPeople => match first {
                "is_identified" => row("is_identified"),
                "id" => row("id"),
                "person_id" => row("person_id"),
                "cohort_id" => row("cohort_id"),
                "sign" => Sql::Int(1),
                "version" => row("version"),
                _ => row("created_at"),
            },
            View::Groups(_) => match first {
                "index" => row("type_index"),
                "key" => row("group_key"),
                _ => row("created_at"),
            },
            View::Sessions => self.session_column(shared, first),
            View::Replays => replay_column(first),
            View::Logs | View::Spans => match (first, rest) {
                ("attributes" | "resource_attributes", [Key::Name(name)]) => {
                    // One that is missing is NULL, and not an empty text.
                    let known = func("mapContains", [row(info.name), shared.text(name)]);
                    let value = func("arrayElement", [row(info.name), shared.text(name)]);
                    let value = func("if", [known, value, Sql::Null]);
                    return Ok((value, Type::nullable(Base::String)));
                }
                ("message", _) => row("body"),
                ("level", _) => row("severity_text"),
                ("time_bucket", _) => func("toStartOfDay", [row("timestamp")]),
                ("events" | "links", _) => func("JSONExtractArrayRaw", [row(info.name)]),
                _ => row(info.name),
            },
        };
        let kind = match first {
            "$is_bounce" => Type::nullable(Base::Bool),
            _ => kind,
        };
        match rest {
            [] => Ok((sql, kind)),
            _ => Err(Error::new(format!("`{first}` has no parts."), span)),
        }
    }

    fn event_column(&mut self, shared: &mut Shared, name: &str) -> Sql {
        // From PostHog's columns of the same names.
        let elements = |pattern| func("extractAll", [row("elements_chain"), Sql::Text(pattern)]);
        match name {
            "uuid" => row("uuid"),
            "event" => row("event"),
            "distinct_id" => row("distinct_id"),
            "elements_chain" => row("elements_chain"),
            "created_at" => row("created_at"),
            "person_id" => self.person_id(),
            "issue_id" => {
                let issue = self.event_property(shared, &[Key::Name("$exception_issue_id".into())]);
                let merged = &shared.env.merged_issues;
                let (old, new): (Vec<_>, Vec<_>) = merged.iter().cloned().unzip();
                let issue = match old.is_empty() {
                    true => issue,
                    false => {
                        let list = |texts: Vec<String>, shared: &mut Shared| {
                            Sql::Array(texts.iter().map(|text| shared.text(text)).collect())
                        };
                        let (old, new) = (list(old, shared), list(new, shared));
                        func("transform", [issue.clone(), old, new, issue])
                    }
                };
                func("toUUIDOrNull", [issue])
            }
            "event_person_id" => row("person_id"),
            "person_mode" => func("toString", [row("person_mode")]),
            "$session_id" => row("session_id"),
            "$window_id" => {
                let window = self.event_property(shared, &[Key::Name(name.to_owned())]);
                func("ifNull", [window, Sql::Text("")])
            }
            "$group_0" => row("group_0"),
            "$group_1" => row("group_1"),
            "$group_2" => row("group_2"),
            "$group_3" => row("group_3"),
            "$group_4" => row("group_4"),
            "elements_chain_href" => {
                let pattern = Sql::Text("(?::|\")href=\"(.*?)\"");
                func("extract", [row("elements_chain"), pattern])
            }
            "elements_chain_texts" => func("arrayDistinct", [elements("(?::|\")text=\"(.*?)\"")]),
            "elements_chain_ids" => func("arrayDistinct", [elements("(?::|\")attr_id=\"(.*?)\"")]),
            "elements_chain_elements" => {
                let pattern = "(?:^|;)(a|button|form|input|select|textarea|label)(?:\\.|$|:)";
                func("arrayDistinct", [elements(pattern)])
            }
            _ => row("timestamp"),
        }
    }

    /// Sessions are not stored: every column is an aggregate of the events.
    fn session_column(&mut self, shared: &mut Shared, name: &str) -> Sql {
        let count = |event| func("countIf", [equals(row("event"), Sql::Text(event))]);
        let duration = || {
            func(
                "dateDiff",
                [Sql::Text("second"), session_start(), session_end()],
            )
        };
        if name == "$ad_ids" {
            self.more.insert("p_ad_ids");
            return known_text(func("argMin", [row("p_ad_ids"), place()]));
        }
        let mut property = |name: &str| self.event_property(shared, &[Key::Name(name.to_owned())]);
        // Events without the property are left out by these functions, as in PostHog for
        // URLs only. All else is what the first or last event has, or nothing.
        let first = |value| func("argMin", [value, place()]);
        let last = |value| func("argMax", [value, place()]);
        let own = |value| func("ifNull", [value, Sql::Text("")]);
        if name == "$channel_type" {
            let entry = Entry {
                source: first(own(property("utm_source"))),
                medium: first(own(property("utm_medium"))),
                campaign: first(own(property("utm_campaign"))),
                domain: first(own(property("$referring_domain"))),
                url: first(property("$current_url")),
                gclid: first(own(property("gclid"))),
                fbclid: first(own(property("fbclid"))),
                gad_source: first(own(property("gad_source"))),
            };
            return channel_type(shared, entry);
        }
        if let Some(name) = name.strip_prefix("$entry_") {
            return match name {
                "current_url" => first(property("$current_url")),
                "pathname" => func("path", [first(property("$current_url"))]),
                "hostname" => func("domain", [first(property("$current_url"))]),
                "referring_domain" => known_text(first(own(property("$referring_domain")))),
                other => known_text(first(own(property(other)))),
            };
        }
        match name {
            "session_id" | "id" => row("session_id"),
            "distinct_id" => last(row("distinct_id")),
            "$start_timestamp" => session_start(),
            "$end_timestamp" => session_end(),
            "$session_duration" | "duration" => duration(),
            "$urls" => func("groupUniqArray", [property("$current_url")]),
            "$num_uniq_urls" => func("uniqExact", [property("$current_url")]),
            "$pageview_count" => count("$pageview"),
            "$autocapture_count" => count("$autocapture"),
            "$screen_count" => count("$screen"),
            "$is_bounce" => {
                let pages = count("$pageview");
                let stayed = Sql::Infix(
                    "OR",
                    vec![
                        infix(">=", pages.clone(), Sql::Int(2)),
                        infix(">", count("$autocapture"), Sql::Int(0)),
                        infix(">=", duration(), Sql::Int(10)),
                    ],
                );
                // Without a page, a session counts neither way.
                let bounced = func("toBool", [func("not", [stayed])]);
                func("if", [equals(pages, Sql::Int(0)), Sql::Null, bounced])
            }
            "$person_id" => first_person(self.person_id(), "timestamp"),
            "$pages" => {
                let events = Sql::Tuple(vec![Sql::Text("$pageview"), Sql::Text("$screen")]);
                let is_page = infix("IN", row("event"), events);
                func("groupUniqArrayIf", [place(), is_page])
            }
            "$last_external_click_url" => known_text(last(own(property("$external_click_url")))),
            "$end_pathname" | "$exit_pathname" => func("path", [last(property("$current_url"))]),
            "$end_hostname" => func("domain", [last(property("$current_url"))]),
            _ => last(property("$current_url")),
        }
    }

    /// The same as [`Self::session_column`] from the table `sessions`: see
    /// `migrations/clickhouse/0013_sessions.sql` and `0015_session_counts.sql`. For a session
    /// with one row, and for one with several, which must be grouped.
    fn stored_session_column(&mut self, shared: &mut Shared, name: &str) -> Option<[Sql; 2]> {
        let single = self.session_from_rows(shared, name, false)?;
        Some([single, self.session_from_rows(shared, name, true)?])
    }

    fn session_from_rows(
        &mut self,
        shared: &mut Shared,
        name: &str,
        is_grouped: bool,
    ) -> Option<Sql> {
        let of = |function, column| match is_grouped {
            true => func(function, [row(column)]),
            false => row(column),
        };
        let part =
            |function, column, part| func("tupleElement", [of(function, column), Sql::Text(part)]);
        let of_first = |name| part("min", "first_event", name);
        let entry_url = || {
            let is_missing = part("min", "entry_url", "is_missing");
            func(
                "if",
                [is_missing, Sql::Null, part("min", "entry_url", "url")],
            )
        };
        let end_url = || {
            let is_known = part("max", "end_url", "is_known");
            func("if", [is_known, part("max", "end_url", "url"), Sql::Null])
        };
        // The sets of events are empty until they are filled.
        let has_counts = shared.env.has_session_counts;
        let size = |column| {
            let set = of("groupUniqArrayArray", column);
            has_counts.then(|| func("length", [set]))
        };
        let start = || of("min", "started_at");
        let end = || of("max", "ended_at");
        let duration = || func("dateDiff", [Sql::Text("second"), start(), end()]);
        Some(match name {
            "session_id" | "id" => of("any", "session_id"),
            "$start_timestamp" => start(),
            "$end_timestamp" => end(),
            "$session_duration" | "duration" => duration(),
            "$person_id" => match is_grouped {
                true => first_person(self.person_id(), "started_at"),
                false => self.person_id(),
            },
            "$pages" => of("groupUniqArrayArray", "pages"),
            // The one of the last event: each distinct id has a row of its own.
            "distinct_id" => match is_grouped {
                true => func("argMax", [row("distinct_id"), row("ended_at")]),
                false => row("distinct_id"),
            },
            "$pageview_count" => size("views")?,
            "$autocapture_count" => size("clicks")?,
            "$screen_count" => size("screens")?,
            "$num_uniq_urls" => size("urls")?,
            "$is_bounce" => {
                let least = of("min", "least_page");
                let greatest = of("max", "greatest_page");
                let stayed = Sql::Infix(
                    "OR",
                    vec![
                        infix("!=", least.clone(), greatest),
                        of("max", "is_clicked"),
                        infix(">=", duration(), Sql::Int(10)),
                    ],
                );
                let bounced = func("toBool", [func("not", [stayed])]);
                func("if", [func("isNull", [least]), Sql::Null, bounced])
            }
            "$channel_type" => {
                let entry = Entry {
                    source: of_first("utm_source"),
                    medium: of_first("utm_medium"),
                    campaign: of_first("utm_campaign"),
                    domain: of_first("domain"),
                    url: entry_url(),
                    gclid: of_first("gclid"),
                    fbclid: of_first("fbclid"),
                    gad_source: of_first("gad_source"),
                };
                channel_type(shared, entry)
            }
            "$ad_ids" => known_text(of_first("ad_ids")),
            "$entry_current_url" => entry_url(),
            "$entry_pathname" => func("path", [entry_url()]),
            "$entry_hostname" => func("domain", [entry_url()]),
            "$entry_referring_domain" => known_text(of_first("domain")),
            "$entry_utm_source" => known_text(of_first("utm_source")),
            "$entry_utm_medium" => known_text(of_first("utm_medium")),
            "$entry_utm_campaign" => known_text(of_first("utm_campaign")),
            "$entry_utm_term" => known_text(of_first("utm_term")),
            "$entry_utm_content" => known_text(of_first("utm_content")),
            "$entry_gclid" => known_text(of_first("gclid")),
            "$entry_fbclid" => known_text(of_first("fbclid")),
            "$entry_gad_source" => known_text(of_first("gad_source")),
            "$last_external_click_url" => known_text(part("max", "click_url", "url")),
            "$end_current_url" | "$exit_current_url" => end_url(),
            "$end_pathname" | "$exit_pathname" => func("path", [end_url()]),
            "$end_hostname" => func("domain", [end_url()]),
            _ => return None,
        })
    }

    /// For events: a time that is in the same `periods` as the start of the session. That is
    /// the time of the event itself, except for the few sessions that go over a limit of a
    /// period, so only these are joined. Without a session, or if a join to it would not find
    /// it, the time is 0.
    pub(crate) fn period_start(
        &mut self,
        shared: &mut Shared,
        periods: Vec<(Sql, Sql)>,
        span: Span,
    ) -> Result<(Sql, Type)> {
        let column = |name: &str| [Key::Name(name.to_owned())];
        if !shared.env.has_sessions || self.view != View::Events {
            let path = [
                Key::Name("session".into()),
                Key::Name("$start_timestamp".into()),
            ];
            return self.column(shared, &path, span);
        }
        let mut table = Box::new(TableUse::new(View::Sessions, CROSSING));
        let (start, kind) = table.column(shared, &column("$start_timestamp"), span)?;
        let (end, _) = table.column(shared, &column("$end_timestamp"), span)?;
        let sql = func(
            "multiIf",
            [
                infix("!=", Sql::Column(CROSSING, Name::Fixed("key")), Sql::Int(0)),
                Sql::Column(CROSSING, Name::Fixed("start")),
                func("notEmpty", [row("session_id")]),
                row("timestamp"),
                long_ago(),
            ],
        );
        let text = format!("{sql:?}");
        let name = match self.known.get(&text) {
            Some(name) => *name,
            None => {
                let name = shared.name('c');
                shared
                    .labels
                    .push((name, "session.$start_timestamp".into()));
                self.columns.push((sql, name));
                self.known.insert(text, name);
                self.crossing = Some(Crossing {
                    table,
                    start,
                    end,
                    periods,
                });
                name
            }
        };
        Ok((Sql::Column(self.name, name), kind))
    }

    /// The person of an event after merges.
    fn person_id(&mut self) -> Sql {
        self.overrides = true;
        merged_person()
    }

    /// The person of a recording, as in PostHog: whose distinct id it has. If it has several,
    /// the last one. Without events nobody is known.
    fn person_of_recording(
        &mut self,
        shared: &mut Shared,
        path: &[Key],
        span: Span,
    ) -> Result<(Sql, Type)> {
        let last = |value| func("argMax", [value, row("first_timestamp")]);
        self.owner = true;
        match path {
            [] => Err(Error::new("`person` is not a column.", span)
                .suggest("Use `person_id` or `person.properties`.")),
            [Key::Name(name)] if name == "id" || name == "person_id" => {
                let owner = Sql::Column(OWNER, Name::Fixed("person_id"));
                Ok((last(owner), Type::nullable(Base::Uuid)))
            }
            _ => {
                let person = || Box::new(TableUse::new(View::Persons, PERSON));
                let person = self.person.get_or_insert_with(person);
                let (sql, kind) = person.column(shared, path, span)?;
                let nobody = func("isNull", [Sql::Column(OWNER, Name::Fixed("person_id"))]);
                let sql = func("if", [nobody, Sql::Null, sql]);
                Ok((last(sql), Type::nullable(kind.base)))
            }
        }
    }

    fn person_column(
        &mut self,
        shared: &mut Shared,
        path: &[Key],
        span: Span,
    ) -> Result<(Sql, Type)> {
        let current = shared.env.person_properties_current;
        match path {
            [Key::Name(name)] if name == "id" => {
                return Ok((self.person_id(), Type::new(Base::Uuid)));
            }
            [Key::Name(name), rest @ ..] if name == "properties" && !current => {
                let json = row("person_properties");
                return Ok(self.property(shared, Some(PropertyOwner::Person), json, rest));
            }
            [Key::Name(name)] if name.starts_with("$virt_") && !current => {
                let found = self.first_visit(shared, &row("person_properties"), name);
                if let Some(found) = found {
                    return Ok(found);
                }
            }
            [Key::Name(name)] if name == "created_at" && !current => {
                return Ok((row("person_created_at"), Type::new(Base::UtcTime)));
            }
            [] => {
                return Err(Error::new("`person` is not a column.", span)
                    .suggest("Use `person_id` or `person.properties`."));
            }
            _ => {}
        }
        self.overrides = true;
        let person = || Box::new(TableUse::new(View::Persons, PERSON));
        let person = self.person.get_or_insert_with(person);
        person.column(shared, path, span)
    }

    fn group_column(
        &mut self,
        shared: &mut Shared,
        index: u8,
        path: &[Key],
        span: Span,
    ) -> Result<(Sql, Type)> {
        let at = usize::from(index);
        if path.is_empty() {
            let message = "A group is not a column.";
            return Err(
                Error::new(message, span).suggest(format!("Use `$group_{index}` for its key."))
            );
        }
        let group = || Box::new(TableUse::new(View::Groups(Some(index)), GROUP[at]));
        let group = self.groups[at].get_or_insert_with(group);
        group.column(shared, path, span)
    }

    /// The subquery for this table.
    pub(crate) fn finish(mut self, env: &Environment) -> Source {
        let team = env.team;
        let more: Vec<&str> = std::mem::take(&mut self.more).into_iter().collect();
        let only = self.only.take();
        let found_in = match only {
            Some(_) => std::mem::take(&mut self.bounds),
            None => vec![],
        };
        let scan = |table| {
            Source::Table(Scan {
                only: match table {
                    Table::Events => only.clone(),
                    _ => None,
                },
                bounds: match table {
                    Table::Events => found_in.clone(),
                    _ => vec![],
                },
                more: match table {
                    Table::Events | Table::Persons => more.clone(),
                    _ => vec![],
                },
                table,
                team,
                name: ROW,
            })
        };
        let live = || equals(row("is_deleted"), Sql::Int(0));
        // Joins need a key even if the query does not.
        let key = |column| (row(column), Name::Fixed("key"));
        let mut select = Select::default();
        let mut filters = Vec::new();
        match self.view {
            View::Events => {
                select.from = Some(scan(Table::Events));
                let person_id = self.overrides.then(|| self.person_id());
                if self.overrides {
                    select.joins.push(overrides(scan(Table::PersonOverrides)));
                }
                let mut join = |joined: Option<Box<TableUse>>, on: Option<Sql>| {
                    if let (Some(joined), Some(on)) = (joined, on) {
                        let key = Sql::Column(joined.name, Name::Fixed("key"));
                        select.joins.push(Join {
                            kind: "LEFT",
                            source: joined.finish(env),
                            on: Some(equals(key, on)),
                        });
                    }
                };
                join(self.person, person_id);
                for (group, key) in self.groups.into_iter().zip(GROUP_KEYS) {
                    join(group, Some(row(key)));
                }
                join(self.session, Some(session_key()));
                if let Some(crossing) = self.crossing {
                    let key = Sql::Column(CROSSING, Name::Fixed("key"));
                    select.joins.push(Join {
                        kind: "LEFT",
                        source: crossing.finish(env),
                        on: Some(equals(key, session_key())),
                    });
                }
            }
            View::Persons => {
                select.from = Some(scan(Table::Persons));
                if self.last_seen {
                    let seen = func("max", [func("toNullable", [row("timestamp")])]);
                    let events = Select {
                        columns: vec![
                            (merged_person(), Name::Fixed("key")),
                            (seen, Name::Fixed("seen")),
                        ],
                        from: Some(scan(Table::Events)),
                        joins: vec![overrides(scan(Table::PersonOverrides))],
                        group_by: vec![merged_person()],
                        ..Select::default()
                    };
                    select.joins.push(Join {
                        kind: "LEFT",
                        source: Source::Query(Box::new(query(events)), OWNER),
                        on: Some(equals(Sql::Column(OWNER, Name::Fixed("key")), row("id"))),
                    });
                }
                filters.push(live());
                self.columns.push(key("id"));
            }
            View::Groups(index) => {
                select.from = Some(scan(Table::Groups));
                filters.push(live());
                if let Some(index) = index {
                    filters.push(equals(row("type_index"), Sql::Int(index.into())));
                }
                self.columns.push(key("group_key"));
            }
            View::CohortPeople => {
                select.from = Some(scan(Table::CohortMembers));
                let versions = env.cohorts.iter();
                let versions = versions
                    .map(|cohort| Sql::Tuple(vec![Sql::Int(cohort.id), Sql::Int(cohort.version)]));
                let versions: Vec<Sql> = versions.collect();
                filters.push(match versions.is_empty() {
                    true => Sql::Bool(false),
                    false => {
                        let member = Sql::Tuple(vec![row("cohort_id"), row("version")]);
                        infix("IN", member, Sql::Array(versions))
                    }
                });
            }
            View::Sessions => {
                let stored: Option<Vec<[Sql; 2]>> = match env.has_sessions {
                    true => std::mem::take(&mut self.stored).into_iter().collect(),
                    false => None,
                };
                // Whole days, which is what the table has.
                let (table, on_day) = match stored {
                    Some(_) => (Table::Sessions, row("day")),
                    None => (Table::Events, func("toDate", [row("timestamp")])),
                };
                let own_key = match table {
                    Table::Sessions => row("session_key"),
                    _ => session_key(),
                };
                select.from = Some(scan(table));
                let bounds = self.bounds.into_iter();
                let bounds: Vec<_> = bounds.collect();
                let within = |value: Sql, of: fn(Sql) -> Sql| {
                    let bounds = bounds.iter();
                    all(bounds
                        .map(|(op, limit)| infix(op, value.clone(), of(limit.clone())))
                        .collect())
                };
                // As in PostHog: a session is found by the time in its id, and then has all its
                // events. A device with a wrong clock sends some of them with a time that is
                // weeks away, and that can be the first one. Ids without a time are found by
                // their events.
                let id_time = |id: Sql| {
                    let id = func("toUUIDOrZero", [id]);
                    func("UUIDv7ToDateTime", [id, Sql::Text("UTC")])
                };
                let time = |id: Sql| within(id_time(id), |limit| limit);
                // For stored sessions: a filter that leaves out no row of a session that is
                // found, and the one on their days.
                let mut rows_near = None;
                let no_time = |id: Sql| {
                    let version = func("substring", [id.clone(), Sql::Int(15), Sql::Int(1)]);
                    let is_other = infix("!=", version, Sql::Text("7"));
                    Sql::Infix("OR", vec![is_other, is_no_uuid(id)])
                };
                let keys = |filter| {
                    let keys = Select {
                        columns: vec![(own_key.clone(), Name::Fixed("key"))],
                        from: Some(scan(table)),
                        filter: Some(filter),
                        ..Select::default()
                    };
                    infix("IN", own_key.clone(), Sql::Query(Box::new(query(keys))))
                };
                let near = within(on_day, day);
                match (near, table) {
                    (Some(near), Table::Sessions) => {
                        // Each part names `apart`, and the first one days, so that the order
                        // of the table finds them: see `0013_sessions.sql`.
                        let apart = |value| equals(row("apart"), Sql::Int(value));
                        let id = row("session_id");
                        let around = bounds.iter().map(|(op, limit)| {
                            let further = if *op == ">=" { "-" } else { "+" };
                            let limit = infix(further, day(limit.clone()), Sql::Int(1));
                            infix(op, row("day"), limit)
                        });
                        let mut usual = vec![apart(0)];
                        usual.extend(around);
                        let around = Sql::Infix("AND", usual.clone());
                        // Reading the time out of the id costs more than all the rest, and says
                        // something new only for days next to a limit.
                        usual.extend(bounds.iter().map(|(op, limit)| {
                            let further = if *op == ">=" { "+" } else { "-" };
                            let inside = infix(further, day(limit.clone()), Sql::Int(2));
                            let inside = infix(op, row("day"), inside);
                            let time = infix(op, id_time(id.clone()), limit.clone());
                            Sql::Infix("OR", vec![inside, time])
                        }));
                        let mut far = vec![apart(1)];
                        far.extend(time(id.clone()));
                        // The table takes any text with a 7 at the right place for an id with a
                        // time, which is then far from all events.
                        let other = Sql::Infix("AND", vec![apart(1), is_no_uuid(id)]);
                        let timeless = Sql::Infix("OR", vec![apart(2), other]);
                        let found = keys(Sql::Infix("AND", vec![timeless.clone(), near.clone()]));
                        let timeless = Sql::Infix("AND", vec![timeless, found]);
                        let rows = vec![around, apart(1), timeless.clone()];
                        rows_near = Some((Sql::Infix("OR", rows), near.clone()));
                        let parts = [usual, far].map(|part| Sql::Infix("AND", part));
                        let mut parts = Vec::from(parts);
                        parts.push(timeless);
                        filters.push(Sql::Infix("OR", parts));
                        // One without any event near is not found.
                        select.having = Some(func("max", [near]));
                    }
                    (Some(near), _) => {
                        let id = func("any", [row("session_id")]);
                        if let Some(is_near) = time(id.clone()) {
                            select.having = Some(Sql::Infix("OR", vec![no_time(id), is_near]));
                        }
                        let outside = func("not", [near.clone()]);
                        let strays = Sql::Infix("AND", vec![outside, keys(near.clone())]);
                        filters.push(Sql::Infix("OR", vec![near, keys(strays)]));
                    }
                    (None, _) => {}
                }
                if self.overrides {
                    select.joins.push(overrides(scan(Table::PersonOverrides)));
                }
                if let Some(stored) = stored {
                    let names = self.columns.into_iter().map(|(_, name)| name);
                    let (mut single, mut grouped) = (vec![], vec![]);
                    for (name, [one, many]) in names.zip(stored) {
                        single.push((one, name));
                        grouped.push((many, name));
                    }
                    let key = || row("session_key");
                    single.push((key(), Name::Fixed("key")));
                    grouped.push((key(), Name::Fixed("key")));
                    // Nearly all sessions have one row, and grouping millions of them would take
                    // most of the time. The others are those of a second day or distinct id, and
                    // those whose parts are not merged yet.
                    let (rows_near, near) = rows_near.unzip();
                    let several = Select {
                        columns: vec![(key(), Name::Fixed("key"))],
                        from: Some(scan(table)),
                        filter: rows_near,
                        group_by: vec![key()],
                        having: Some(infix(">", func("count", []), Sql::Int(1))),
                        ..Select::default()
                    };
                    let several = Sql::Query(Box::new(query(several)));
                    let mut one = select.clone();
                    one.columns = single;
                    let mut of_one = filters.clone();
                    of_one.push(infix("NOT IN", key(), several.clone()));
                    one.having = None;
                    of_one.extend(near);
                    one.filter = all(of_one);
                    select.columns = grouped;
                    filters.push(infix("IN", key(), several));
                    select.filter = all(filters);
                    select.group_by = vec![key()];
                    let both = Query {
                        body: Body::Set("UNION ALL", vec![query(one), query(select)]),
                        ..Query::default()
                    };
                    return Source::Query(Box::new(both), self.name);
                } else {
                    filters.push(func("notEmpty", [row("session_id")]));
                    if self.name == SESSION {
                        // Joined to events: a number instead of the text saves a third of
                        // the memory, and time.
                        for (sql, _) in &mut self.columns {
                            if *sql == row("session_id") {
                                *sql = func("any", [row("session_id")]);
                            }
                        }
                        select.group_by = vec![session_key()];
                        self.columns.push((session_key(), Name::Fixed("key")));
                    } else {
                        select.group_by = vec![row("session_id")];
                        self.columns.push(key("session_id"));
                    }
                }
            }
            View::Replays => {
                select.from = Some(scan(Table::ReplayBlocks));
                filters.push(live());
                filters.push(infix(">", row("expires_at"), func("now", [])));
                if self.owner {
                    // The bounds are some days wider than what is asked for.
                    let mut near = vec![func("notEmpty", [row("distinct_id")])];
                    let bounds = self.bounds.iter().cloned();
                    near.extend(bounds.map(|(op, limit)| infix(op, row("timestamp"), limit)));
                    let person = func("toNullable", [merged_person()]);
                    let owner = Select {
                        columns: vec![
                            (row("distinct_id"), Name::Fixed("key")),
                            (
                                func("argMax", [person, row("timestamp")]),
                                Name::Fixed("person_id"),
                            ),
                        ],
                        from: Some(scan(Table::Events)),
                        joins: vec![overrides(scan(Table::PersonOverrides))],
                        filter: all(near),
                        group_by: vec![row("distinct_id")],
                        ..Select::default()
                    };
                    let key = |table| Sql::Column(table, Name::Fixed("key"));
                    select.joins.push(Join {
                        kind: "LEFT",
                        source: Source::Query(Box::new(query(owner)), OWNER),
                        on: Some(equals(key(OWNER), row("distinct_id"))),
                    });
                    if let Some(person) = self.person.take() {
                        let id = Sql::Column(OWNER, Name::Fixed("person_id"));
                        select.joins.push(Join {
                            kind: "LEFT",
                            source: person.finish(env),
                            on: Some(equals(key(PERSON), id)),
                        });
                    }
                }
                let bounds = self.bounds.into_iter();
                filters.extend(bounds.map(|(op, limit)| infix(op, row("first_timestamp"), limit)));
                select.group_by = vec![row("session_id")];
                self.columns.push(key("session_id"));
            }
            View::Logs | View::Spans => {
                select.from = Some(scan(match self.view {
                    View::Logs => Table::Logs,
                    _ => Table::Spans,
                }));
                // Old ones leave the disk some time later.
                filters.push(infix(">", row("expires_at"), func("now", [])));
            }
        }
        if self.columns.is_empty() {
            // `SELECT count() FROM events`
            self.columns.push((Sql::Int(1), Name::Fixed("one")));
        }
        select.columns = self.columns;
        select.filter = all(filters);
        Source::Query(Box::new(query(select)), self.name)
    }
}

/// Persons of distinct ids after merges.
fn overrides(scan: Source) -> Join {
    let overrides = Select {
        columns: vec![
            (row("distinct_id"), Name::Fixed("distinct_id")),
            (row("person_id"), Name::Fixed("person_id")),
        ],
        from: Some(scan),
        filter: Some(equals(row("is_deleted"), Sql::Int(0))),
        ..Select::default()
    };
    let id = Sql::Column(OVERRIDE, Name::Fixed("distinct_id"));
    Join {
        kind: "LEFT",
        source: Source::Query(Box::new(query(overrides)), OVERRIDE),
        on: Some(equals(id, row("distinct_id"))),
    }
}

/// What to write for a column that people expect.
pub(crate) fn in_its_place(view: View, name: &str) -> Option<String> {
    let time = match view {
        View::Events => "timestamp",
        View::Sessions => "$start_timestamp",
        View::Replays => "start_time",
        _ => "created_at",
    };
    let dollar = format!("${name}");
    Some(match (view, name) {
        (_, "project_id" | "organization_id") => "A query only sees its own project.".into(),
        (_, "day" | "date") => format!("Write `toDate({time})`."),
        (_, "month") => format!("Write `toStartOfMonth({time})`."),
        (_, "week") => format!("Write `toStartOfWeek({time})`."),
        (_, "hour") => format!("Write `toStartOfHour({time})`."),
        (View::Events, "id") => "The id of an event is `uuid`.".into(),
        (View::Events, "country") => "Write `properties.$geoip_country_code`.".into(),
        (View::Events, _) if PROPERTY_COLUMNS.iter().any(|(known, _)| *known == dollar) => {
            format!("Write `properties.{dollar}`.")
        }
        (View::Persons, "distinct_id") => "`person_distinct_ids` has them.".into(),
        (View::Groups(_), "group_type_index") => "It is called `index`.".into(),
        (View::Groups(_), "group_key") => "It is called `key`.".into(),
        (View::Groups(_), "group_properties") => "It is called `properties`.".into(),
        _ => return None,
    })
}

/// Members of a cohort, for `person_id IN COHORT 1`.
pub(crate) fn cohort_members(env: &Environment, cohort: &Cohort) -> Query {
    let id = equals(row("cohort_id"), Sql::Int(cohort.id));
    let version = equals(row("version"), Sql::Int(cohort.version));
    query(Select {
        columns: vec![(row("person_id"), Name::Fixed("person_id"))],
        from: Some(Source::Table(Scan {
            table: Table::CohortMembers,
            more: vec![],
            only: None,
            bounds: vec![],
            team: env.team,
            name: ROW,
        })),
        filter: all(vec![id, version]),
        ..Select::default()
    })
}

/// `group_0` or the name of a group type, such as `company`.
pub(crate) fn group_index(name: &str, env: &Environment) -> Option<u8> {
    let number = name.strip_prefix("group_").and_then(|n| n.parse().ok());
    let number = number.filter(|index| *index < 5);
    let named = || env.group_types.iter().find(|(other, _)| other == name);
    number.or_else(|| named().map(|(_, index)| *index).filter(|index| *index < 5))
}

/// Of the override, if there is one.
fn merged_person() -> Sql {
    let found = |column| Sql::Column(OVERRIDE, Name::Fixed(column));
    let merged = func("notEmpty", [found("distinct_id")]);
    func("if", [merged, found("person_id"), row("person_id")])
}

/// What sessions are joined by.
fn session_key() -> Sql {
    func("cityHash64", [row("session_id")])
}

/// The order of events: the microseconds, then twelve bits of the uuid, so that events of
/// the same time always have the same order. As in `0013_sessions.sql`.
fn place() -> Sql {
    let micros = func("toUnixTimestamp64Micro", [row("timestamp")]);
    let micros = func("toUInt64", [func("greatest", [micros, Sql::Int(0)])]);
    let rest = infix("%", func("cityHash64", [row("uuid")]), Sql::Int(4096));
    infix("+", func("bitShiftLeft", [micros, Sql::Int(12)]), rest)
}

/// NULL for an empty text.
fn known_text(value: Sql) -> Sql {
    func("nullIf", [value, Sql::Text("")])
}

/// The day of a limit on time, in UTC.
fn day(limit: Sql) -> Sql {
    let limit = func("toDateTime64", [limit, Sql::Int(6), Sql::Text("UTC")]);
    func("toDate", [limit])
}

/// The person of the first event. Any one of them would differ from one time to the next,
/// and with it the number of visitors.
fn first_person(person: Sql, time: &'static str) -> Sql {
    let id = func("cityHash64", [row("distinct_id")]);
    func("argMin", [person, Sql::Tuple(vec![row(time), id])])
}

fn long_ago() -> Sql {
    func("toDateTime64", [Sql::Int(0), Sql::Int(6), Sql::Text("UTC")])
}

impl Crossing {
    /// The columns `key` and `start`.
    fn finish(self, env: &Environment) -> Source {
        let bounds = self.table.bounds.clone();
        let same = self.periods.into_iter().map(|(first, last)| {
            let (start, end) = (|| self.start.clone(), || self.end.clone());
            let inside = vec![
                infix(">=", start(), first.clone()),
                infix("<=", end(), last.clone()),
            ];
            let outside = vec![infix("<", end(), first), infix(">", start(), last)];
            Sql::Infix(
                "OR",
                vec![Sql::Infix("AND", inside), Sql::Infix("OR", outside)],
            )
        });
        let same = all(same.collect()).unwrap_or(Sql::Bool(true));
        let named = |key, start| vec![(key, Name::Fixed("key")), (start, Name::Fixed("start"))];
        let found = Select {
            columns: named(Sql::Column(CROSSING, Name::Fixed("key")), self.start),
            from: Some(self.table.finish(env)),
            filter: Some(func("not", [same])),
            ..Select::default()
        };
        // Those with events near the periods, but a time in their id that is not.
        let within = |value: Sql, of: fn(Sql) -> Sql| {
            let bounds = bounds.iter();
            all(bounds
                .map(|(op, limit)| infix(op, value.clone(), of(limit.clone())))
                .collect())
        };
        let mut queries = vec![query(found)];
        let id = func("toUUIDOrZero", [row("session_id")]);
        let time = func("UUIDv7ToDateTime", [id, Sql::Text("UTC")]);
        if let (Some(near), Some(is_found)) = (within(row("day"), day), within(time, |limit| limit))
        {
            queries.push(query(Select {
                distinct: true,
                columns: named(row("session_key"), long_ago()),
                from: Some(Source::Table(Scan {
                    table: Table::Sessions,
                    more: vec![],
                    team: env.team,
                    name: ROW,
                    only: None,
                    bounds: vec![],
                })),
                filter: Some(Sql::Infix(
                    "AND",
                    vec![
                        equals(row("apart"), Sql::Int(1)),
                        near,
                        func("not", [is_found]),
                        func("not", [is_no_uuid(row("session_id"))]),
                    ],
                )),
                ..Select::default()
            }));
        }
        let both = Query {
            body: Body::Set("UNION ALL", queries),
            ..Query::default()
        };
        Source::Query(Box::new(both), CROSSING)
    }
}

/// Such an id of a session has no time in it, whatever it looks like.
fn is_no_uuid(id: Sql) -> Sql {
    func("isNull", [func("toUUIDOrNull", [id])])
}

fn session_start() -> Sql {
    func("min", [row("timestamp")])
}

fn session_end() -> Sql {
    func("max", [row("timestamp")])
}

fn replay_start() -> Sql {
    func("min", [row("first_timestamp")])
}

fn replay_end() -> Sql {
    func("max", [row("last_timestamp")])
}

fn replay_column(name: &str) -> Sql {
    let sum = |column| func("sum", [row(column)]);
    match name {
        "session_id" => row("session_id"),
        "distinct_id" => func("any", [row("distinct_id")]),
        "start_time" | "min_first_timestamp" => replay_start(),
        "end_time" | "max_last_timestamp" | "_timestamp" => replay_end(),
        "is_deleted" => Sql::Int(0),
        "first_url" => {
            let known = func("notEmpty", [row("first_url")]);
            func(
                "argMinIf",
                [row("first_url"), row("first_timestamp"), known],
            )
        }
        "click_count" => sum("click_count"),
        "keypress_count" => sum("keypress_count"),
        "mouse_activity_count" => sum("mouse_activity_count"),
        "active_milliseconds" => sum("active_milliseconds"),
        "console_log_count" => sum("console_log_count"),
        "console_warn_count" => sum("console_warn_count"),
        "console_error_count" => sum("console_error_count"),
        "size" => sum("length"),
        "event_count" => sum("event_count"),
        "message_count" => func("count", []),
        _ => func("any", [row("snapshot_source")]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The migration must make the columns as queries expect them.
    #[test]
    fn the_migration_leaves_out_what_queries_read_elsewhere() {
        let file = include_str!("../../../../migrations/clickhouse/0010_dollar_properties.sql");
        let (_, list) = file.split_once("NOT IN").unwrap();
        let (list, _) = list.split_once("),").unwrap();
        let list: Vec<&str> = list.split('\'').skip(1).step_by(2).collect();
        assert_eq!(list, LEFT_OUT);
    }

    #[test]
    fn property_columns_are_those_of_the_migrations() {
        let events = concat!(
            include_str!("../../../../migrations/clickhouse/0003_property_columns.sql"),
            include_str!("../../../../migrations/clickhouse/0004_errors.sql"),
            include_str!("../../../../migrations/clickhouse/0006_ai_properties.sql"),
            include_str!("../../../../migrations/clickhouse/0008_web_columns.sql"),
            include_str!("../../../../migrations/clickhouse/0010_dollar_properties.sql")
        );
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let made = |file: &str| -> Vec<String> {
            words(file)
                .split("ADD COLUMN IF NOT EXISTS ")
                .filter(|part| part.starts_with("p_"))
                .map(|part| part.split(" CODEC").next().unwrap_or_default().to_owned())
                .filter(|column| !column.starts_with("p_ad_ids") && !column.starts_with(DOLLAR))
                .collect()
        };
        let expected = |columns: &[(&str, &str)]| -> Vec<String> {
            let columns = columns.iter().map(|(name, column)| {
                format!(
                    "{column} Nullable(String) MATERIALIZED \
                     JSONExtract(properties, '{name}', 'Nullable(String)')"
                )
            });
            columns.collect()
        };
        assert_eq!(made(events), expected(&PROPERTY_COLUMNS));
        let persons = include_str!("../../../../migrations/clickhouse/0014_person_columns.sql");
        assert_eq!(made(persons), expected(&PERSON_COLUMNS));
    }
}
