use std::collections::{BTreeSet, HashMap};

use app_core::auth::TeamAccess;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{TeamId, UserId};
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::name_of;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::types::Json as Jsonb;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{
    READ, READ_COMMENT, READ_PLAYLIST, WRITE, check_id, check_not_deleted, query_failed, record,
    views,
};
use crate::jobs::{Delete, lock_playlists};
use crate::store::{self, IDS_PER_QUERY, Sessions};

const MAX_PAGE: u32 = 100;
const MAX_DELETE: usize = 1000;
const MAX_PROPERTIES: usize = 20;
const MAX_EVENTS: usize = 10;
/// With filters on properties, how many pages are looked through for one answer.
const ROUNDS: usize = 10;
/// A person with more ids than this cannot be filtered on.
const MAX_DISTINCT_IDS: usize = 1000;
/// Recordings whose last event is newer than this may get more.
const ONGOING: TimeDelta = TimeDelta::minutes(5);

/// Figures of one recording.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Recording {
    /// The session id.
    pub id: String,
    /// The last one, after the user was identified.
    pub distinct_id: String,
    /// Uuid of the person that the distinct id belongs to now.
    pub person_id: Option<Uuid>,
    /// What this person is called, such as their e-mail address, if that is known.
    pub person_name: Option<String>,
    pub start_time: DateTime<Utc>,
    pub end_time: DateTime<Utc>,
    /// Seconds.
    pub recording_duration: f64,
    pub active_seconds: f64,
    pub inactive_seconds: f64,
    pub start_url: Option<String>,
    pub click_count: u64,
    pub keypress_count: u64,
    pub mouse_activity_count: u64,
    pub console_log_count: u64,
    pub console_warn_count: u64,
    pub console_error_count: u64,
    /// 0 to 100: how much somebody did, for the time that it took.
    pub activity_score: f64,
    pub event_count: u64,
    /// Number of blocks.
    pub block_count: u64,
    /// Compressed size in bytes.
    pub size: u64,
    /// `web` or `mobile`.
    pub snapshot_source: String,
    /// More may come.
    pub ongoing: bool,
    /// When it is deleted, unless it is in a playlist.
    pub expires_at: DateTime<Utc>,
    /// Whether the caller has watched it.
    pub viewed: bool,
    /// Names of the others who have.
    pub viewers: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct RecordingList {
    pub results: Vec<Recording>,
    /// Pass it as `after` for the next page.
    pub next: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    StartTime,
    Duration,
    ActiveSeconds,
    ClickCount,
    KeypressCount,
    MouseActivityCount,
    ConsoleErrorCount,
    ActivityScore,
}

impl Order {
    /// A whole number, so that a cursor is exact.
    fn column(self) -> &'static str {
        match self {
            Self::StartTime => "start_ms",
            Self::Duration => "end_ms - start_ms",
            Self::ActiveSeconds => "active_ms",
            Self::ClickCount => "clicks",
            Self::KeypressCount => "keypresses",
            Self::MouseActivityCount => "mouse",
            Self::ConsoleErrorCount => "errors",
            Self::ActivityScore => "score",
        }
    }

    fn value(self, row: &Row) -> i64 {
        match self {
            Self::StartTime => row.start_ms,
            Self::Duration => row.end_ms - row.start_ms,
            Self::ActiveSeconds => row.active_ms as i64,
            Self::ClickCount => row.clicks as i64,
            Self::KeypressCount => row.keypresses as i64,
            Self::MouseActivityCount => row.mouse as i64,
            Self::ConsoleErrorCount => row.errors as i64,
            Self::ActivityScore => row.score,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Asc,
    #[default]
    Desc,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    #[default]
    All,
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HideViewed {
    /// Those that the caller has watched.
    Mine,
    /// Those that anybody has.
    Anybody,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(default, deny_unknown_fields)]
pub struct Filters {
    /// Recordings that start at this time or later: ISO 8601, a day, or relative such
    /// as `-7d`, `-24h`. 3 days ago if missing, `all` for no limit.
    date_from: Option<String>,
    /// Recordings that start before this time.
    date_to: Option<String>,
    /// Seconds.
    duration_min: Option<f64>,
    duration_max: Option<f64>,
    active_seconds_min: Option<f64>,
    active_seconds_max: Option<f64>,
    /// `any`: one of these is enough: `url`, `console_errors_min`, `console_levels`,
    /// `console_text`, `click_count_min`, `keypress_count_min`, `mouse_activity_count_min`,
    /// `snapshot_source`, `events`, `event_filters`, `commented`, `comment_text` and
    /// `properties`. All others always count.
    #[serde(rename = "match")]
    #[param(inline)]
    matches: Match,
    /// All recordings of a person, also from before it was identified.
    person_id: Option<Uuid>,
    distinct_id: Option<String>,
    /// Part of a page address, with upper and lower case.
    url: Option<String>,
    /// At least this many console errors.
    console_errors_min: Option<u64>,
    /// JSON list of `info`, `warn` and `error`: there is a message with one of them.
    console_levels: Option<String>,
    click_count_min: Option<u64>,
    keypress_count_min: Option<u64>,
    /// Moves of the mouse or a finger and clicks, as in `mouse_activity_count`.
    mouse_activity_count_min: Option<u64>,
    /// `web` or `mobile`.
    snapshot_source: Option<String>,
    /// Leaves out what was watched.
    #[param(inline)]
    hide_viewed: Option<HideViewed>,
    /// Text in a console message, in any case.
    console_text: Option<String>,
    /// `true`: somebody has commented on it. Looks at the 500 recordings with the newest
    /// comments.
    commented: Option<bool>,
    /// Text in a comment on it, in any case. The same limit counts.
    comment_text: Option<String>,
    /// JSON list of event names. The session has all of them.
    events: Option<String>,
    /// JSON list of objects with `event` or the id of an `action`, or neither for any event,
    /// and `properties`, a list of property filters. The session has an event for each of
    /// them with all that it asks for.
    event_filters: Option<String>,
    /// JSON list of recordings to choose from. Then there is no default for
    /// `date_from`.
    session_ids: Option<String>,
    /// Short id of a playlist to choose from, of which 500 recordings count.
    playlist: Option<String>,
    /// JSON list of property filters in PostHog's format. The session has an event for
    /// each of them. For those that exclude, such as `is_not`, it has none that fits.
    properties: Option<String>,
    /// The filters of the project against internal and test users as well.
    filter_test_accounts: bool,
    #[param(inline)]
    order: Order,
    #[param(inline)]
    direction: Direction,
    /// 1 to 100, 50 if missing.
    limit: Option<u32>,
    /// `next` of the page before.
    after: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Row {
    session_id: String,
    distinct_id: String,
    start_ms: i64,
    end_ms: i64,
    active_ms: u64,
    url: String,
    clicks: u64,
    keypresses: u64,
    mouse: u64,
    logs: u64,
    warnings: u64,
    errors: u64,
    event_total: u64,
    /// PostHog's activity score, times 100.
    score: i64,
    blocks: u64,
    size: u64,
    source: String,
    expires: i64,
    /// With `match=any`, whether one of the filters fits that ClickHouse can answer here.
    /// 1 without.
    fits: u8,
}

/// `FINAL` leaves one of several blocks with the same id.
const SELECT: &str = "SELECT session_id, \
    argMax(b.distinct_id, (b.last_timestamp, b.block_id)) AS distinct_id, \
    toUnixTimestamp64Milli(min(b.first_timestamp)) AS start_ms, \
    toUnixTimestamp64Milli(max(b.last_timestamp)) AS end_ms, \
    sum(b.active_milliseconds) AS active_ms, \
    argMinIf(b.first_url, (b.first_timestamp, b.block_id), b.first_url != '') AS url, \
    sum(b.click_count) AS clicks, sum(b.keypress_count) AS keypresses, \
    sum(b.mouse_activity_count) AS mouse, sum(b.console_log_count) AS logs, \
    sum(b.console_warn_count) AS warnings, sum(b.console_error_count) AS errors, \
    toInt64(round(100 * least(greatest(ifNotFinite(100 * \
        (active_ms / 1000 + clicks + keypresses + errors) \
        / (mouse + intDiv(end_ms - start_ms, 1000) + errors + logs + warnings), 0), 0), 100))) \
        AS score, \
    sum(b.event_count) AS event_total, count() AS blocks, sum(b.length) AS size, \
    any(b.snapshot_source) AS source, toInt64(toUnixTimestamp(max(b.expires_at))) AS expires";
const FROM: &str = "FROM replay_blocks AS b FINAL WHERE b.team_id = {team:Int64}";

fn milliseconds(value: i64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(value).unwrap_or_default()
}

/// Reads a time from a filter. `end` makes a day mean its end.
fn read_time(name: &str, text: &str, now: DateTime<Utc>, end: bool) -> Result<i64, ApiError> {
    let invalid = || ApiError::invalid(name, "Use a time such as 2026-01-31T12:00:00Z or -7d.");
    if let Some(relative) = text.strip_prefix('-') {
        let split = relative
            .len()
            .checked_sub(1)
            .filter(|at| relative.is_char_boundary(*at));
        let (number, unit) = relative.split_at(split.ok_or_else(invalid)?);
        let number: i64 = number
            .parse()
            .ok()
            .filter(|n| *n >= 0)
            .ok_or_else(invalid)?;
        let time = match unit {
            "h" => TimeDelta::try_hours(number),
            "d" => TimeDelta::try_days(number),
            "w" => TimeDelta::try_weeks(number),
            _ => None,
        };
        let time = time.and_then(|time| now.checked_sub_signed(time));
        return Ok(time.ok_or_else(invalid)?.timestamp_millis());
    }
    if let Ok(day) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        let day = day.checked_add_signed(TimeDelta::days(i64::from(end)));
        let time = day
            .and_then(|day| day.and_hms_opt(0, 0, 0))
            .ok_or_else(invalid)?;
        return Ok(time.and_utc().timestamp_millis());
    }
    let time = DateTime::parse_from_rfc3339(text).map_err(|_| invalid())?;
    Ok(time.timestamp_millis())
}

/// Seconds to milliseconds.
fn read_seconds(name: &str, seconds: f64) -> Result<i64, ApiError> {
    if (0.0..1e12).contains(&seconds) {
        return Ok((seconds * 1000.0).round() as i64);
    }
    Err(ApiError::invalid(name, "This is not a number of seconds."))
}

fn read_list(name: &str, json: &str, max: usize) -> Result<Vec<String>, ApiError> {
    let list: Vec<String> = serde_json::from_str(json)
        .map_err(|_| ApiError::invalid(name, "This is not a JSON list of texts."))?;
    if list.len() > max {
        return Err(ApiError::invalid(name, format!("At most {max} values.")));
    }
    Ok(list)
}

/// Conditions and their parameters. Text from users only gets into the parameters.
#[derive(Default, Clone)]
struct Sql {
    rows: String,
    recordings: Vec<String>,
    /// One of them is enough.
    choices: Vec<String>,
    values: Vec<(String, String)>,
    lists: Vec<(String, Vec<String>)>,
}

impl Sql {
    fn value(&mut self, name: &str, value: impl ToString) {
        self.values.push((name.into(), value.to_string()));
    }

    fn list(&mut self, name: &str, values: Vec<String>) {
        self.lists.push((name.into(), values));
    }

    /// One of the filters that `match` is about.
    fn filter(&mut self, matches: Match, condition: String) {
        if matches == Match::Any {
            self.choices.push(condition);
        } else if condition.starts_with("session_id IN ") {
            // Before the blocks are put together, which spares most of them.
            self.rows.push_str(&format!(" AND b.{condition}"));
        } else {
            self.recordings.push(condition);
        }
    }

    async fn run(self, context: &Context, team: TeamId, end: &str) -> Result<Vec<Row>, ApiError> {
        let fits = match self.choices.as_slice() {
            [] => "1".to_owned(),
            choices => format!("({})", choices.join(" OR ")),
        };
        let mut sql = format!(
            "{SELECT}, toUInt8({fits}) AS fits {FROM}{} GROUP BY session_id",
            self.rows
        );
        if !self.recordings.is_empty() {
            sql.push_str(" HAVING ");
            sql.push_str(&self.recordings.join(" AND "));
        }
        sql.push_str(end);
        let mut query = context.clickhouse_read.statement(sql).param("team", team);
        for (name, value) in self.values {
            query = query.param(&name, value);
        }
        for (name, values) in self.lists {
            query = query.param_array(&name, values);
        }
        let query = query
            .setting("max_memory_usage", 1_u64 << 30)
            .setting("max_bytes_before_external_group_by", 384_u64 << 20)
            .setting("output_format_json_quote_64bit_integers", 0)
            .timeout(std::time::Duration::from_secs(30));
        super::rows(query).await
    }
}

/// A distinct id, its person, and the properties that this person can be called by.
type Known = (String, Uuid, Jsonb<Map<String, Value>>);

async fn finish(
    context: &Context,
    team: TeamId,
    rows: Vec<Row>,
) -> Result<Vec<Recording>, ApiError> {
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let ids: BTreeSet<String> = rows.iter().map(|row| row.session_id.clone()).collect();
    let deleted = store::deleted(context, &Sessions::from([(team, ids)])).await?;
    let deleted = deleted.get(&team);
    let distinct_ids: Vec<&str> = rows.iter().map(|row| row.distinct_id.as_str()).collect();
    let settings = context.teams.by_id(team).await?;
    let names = settings.map_or(vec![], |team| team.person_names());
    // Only what a person can be called by, see `name_of`: other properties can be large, and
    // lists and objects many times as large as values.
    let persons: Vec<Known> = sqlx::query_as(
        "SELECT known.distinct_id, person.uuid, \
             (SELECT coalesce(jsonb_object_agg(name, CASE jsonb_typeof(person.properties -> name) \
                  WHEN 'string' THEN to_jsonb(left(person.properties ->> name, 1000)) \
                  ELSE person.properties -> name END), '{}') \
              FROM unnest($3::text[]) AS name \
              WHERE jsonb_typeof(person.properties -> name) IN ('string', 'number')) \
         FROM person_distinct_ids known \
         JOIN persons person ON person.team_id = known.team_id AND person.id = known.person_id \
         WHERE known.team_id = $1 AND known.distinct_id = ANY($2)",
    )
    .bind(team)
    // Text with NUL is not in Postgres, and would be an error.
    .bind(
        distinct_ids
            .into_iter()
            .filter(|id| !id.contains('\0'))
            .collect::<Vec<_>>(),
    )
    .bind(&names)
    .fetch_all(&context.postgres)
    .await?;
    let persons = persons.into_iter();
    let persons: HashMap<String, (Uuid, Option<String>)> = persons
        .map(|(id, uuid, known)| (id, (uuid, name_of(&names, &known))))
        .collect();
    let now = Utc::now();
    let rows = rows.into_iter();
    let rows = rows.filter(|row| deleted.is_none_or(|ids| !ids.contains(&row.session_id)));
    let recordings = rows.map(|row| {
        let duration = (row.end_ms - row.start_ms) as f64 / 1000.0;
        // Uploads can overlap.
        let active = (row.active_ms as f64 / 1000.0).min(duration);
        let end_time = milliseconds(row.end_ms);
        let (person_id, person_name) = persons.get(&row.distinct_id).cloned().unzip();
        Recording {
            person_id,
            person_name: person_name.flatten(),
            id: row.session_id,
            distinct_id: row.distinct_id,
            start_time: milliseconds(row.start_ms),
            end_time,
            recording_duration: duration,
            active_seconds: active,
            inactive_seconds: duration - active,
            start_url: Some(row.url).filter(|url| !url.is_empty()),
            click_count: row.clicks,
            keypress_count: row.keypresses,
            mouse_activity_count: row.mouse,
            console_log_count: row.logs,
            console_warn_count: row.warnings,
            console_error_count: row.errors,
            activity_score: row.score as f64 / 100.0,
            event_count: row.event_total,
            block_count: row.blocks,
            size: row.size,
            snapshot_source: row.source,
            ongoing: now - end_time < ONGOING,
            expires_at: DateTime::from_timestamp(row.expires, 0).unwrap_or_default(),
            viewed: false,
            viewers: vec![],
        }
    });
    Ok(recordings.collect())
}

/// Those that exist, from the newest to the oldest.
pub async fn recordings_by_id(
    context: &Context,
    team: TeamId,
    ids: &[String],
) -> Result<Vec<Recording>, ApiError> {
    let mut found = vec![];
    for ids in ids.chunks(IDS_PER_QUERY) {
        let mut sql = Sql::default();
        sql.rows
            .push_str(" AND b.session_id IN {ids:Array(String)}");
        sql.list("ids", ids.to_vec());
        let rows = sql.run(context, team, "").await?;
        found.extend(finish(context, team, rows).await?);
    }
    found.sort_by(|a, b| (b.start_time, &b.id).cmp(&(a.start_time, &a.id)));
    Ok(found)
}

async fn read_filters(
    context: &Context,
    team: TeamId,
    filters: &Filters,
    conditions: &Conditions,
) -> Result<Sql, ApiError> {
    let matches = filters.matches;
    let now = Utc::now();
    let mut sql = Sql::default();
    let default = if filters.session_ids.is_some() {
        "all"
    } else {
        "-3d"
    };
    let from = match filters.date_from.as_deref().unwrap_or(default) {
        "all" => None,
        text => Some(read_time("date_from", text, now, false)?),
    };
    let to = filters.date_to.as_deref();
    let to = to
        .map(|text| read_time("date_to", text, now, true))
        .transpose()?;
    // ClickHouse reads these as `DateTime64`, which ends in 2299.
    let limit = |time: i64| time.clamp(0, 10_000_000_000_000);
    // A recording that starts in this time has a block in it. All of its blocks are
    // read then, since the first one decides.
    let mut near = String::new();
    // Events and logs of a recording are up to a day away from its start.
    let mut around = String::new();
    if let Some(from) = from {
        sql.value("from", limit(from));
        near.push_str(" AND first_timestamp >= fromUnixTimestamp64Milli({from:Int64}, 'UTC')");
        around.push_str(
            " AND timestamp >= fromUnixTimestamp64Milli({from:Int64}, 'UTC') - INTERVAL 1 DAY",
        );
        sql.recordings.push("start_ms >= {from:Int64}".into());
    }
    if let Some(to) = to {
        sql.value("to", limit(to));
        near.push_str(" AND first_timestamp < fromUnixTimestamp64Milli({to:Int64}, 'UTC')");
        around.push_str(
            " AND timestamp < fromUnixTimestamp64Milli({to:Int64}, 'UTC') + INTERVAL 2 DAY",
        );
        sql.recordings.push("start_ms < {to:Int64}".into());
    }
    if !near.is_empty() {
        sql.rows.push_str(&format!(
            " AND b.session_id IN (SELECT session_id FROM replay_blocks \
             WHERE team_id = {{team:Int64}}{near})"
        ));
    }
    if let Some(ids) = &filters.session_ids {
        sql.rows
            .push_str(" AND b.session_id IN {ids:Array(String)}");
        sql.list("ids", read_list("session_ids", ids, IDS_PER_QUERY)?);
    }
    if let Some(playlist) = &filters.playlist {
        let missing = || ApiError::invalid("playlist", "This playlist does not exist.");
        check_id(playlist).map_err(|_| missing())?;
        let ids: Option<Vec<String>> = sqlx::query_scalar(
            "SELECT ARRAY(SELECT session_id FROM recording_playlist_items \
                WHERE playlist_id = playlist.id ORDER BY session_id DESC LIMIT $3) \
             FROM recording_playlists playlist \
             WHERE team_id = $1 AND short_id = $2 AND deleted_at IS NULL",
        )
        .bind(team)
        .bind(playlist)
        .bind(IDS_PER_QUERY as i64)
        .fetch_optional(&context.postgres)
        .await?;
        sql.rows
            .push_str(" AND b.session_id IN {playlist:Array(String)}");
        sql.list("playlist", ids.ok_or_else(missing)?);
    }
    let numbers = [
        ("duration_min", "end_ms - start_ms >=", filters.duration_min),
        ("duration_max", "end_ms - start_ms <=", filters.duration_max),
        (
            "active_seconds_min",
            "active_ms >=",
            filters.active_seconds_min,
        ),
        (
            "active_seconds_max",
            "active_ms <=",
            filters.active_seconds_max,
        ),
    ];
    for (name, condition, seconds) in numbers {
        if let Some(seconds) = seconds {
            sql.value(name, read_seconds(name, seconds)?);
            sql.recordings.push(format!("{condition} {{{name}:Int64}}"));
        }
    }
    for (name, column, count) in [
        ("errors_min", "errors", filters.console_errors_min),
        ("clicks_min", "clicks", filters.click_count_min),
        ("keys_min", "keypresses", filters.keypress_count_min),
        ("mouse_min", "mouse", filters.mouse_activity_count_min),
    ] {
        if let Some(count) = count {
            sql.value(name, count);
            sql.filter(matches, format!("{column} >= {{{name}:UInt64}}"));
        }
    }
    if let Some(levels) = &filters.console_levels {
        let mut any = vec![];
        for level in read_list("console_levels", levels, 3)? {
            any.push(match level.as_str() {
                "info" => "logs > 0",
                "warn" => "warnings > 0",
                "error" => "errors > 0",
                _ => {
                    let detail = "Use info, warn and error.";
                    return Err(ApiError::invalid("console_levels", detail));
                }
            });
        }
        if !any.is_empty() {
            sql.filter(matches, format!("({})", any.join(" OR ")));
        }
    }
    if let Some(source) = &filters.snapshot_source {
        if !["web", "mobile"].contains(&source.as_str()) {
            return Err(ApiError::invalid("snapshot_source", "Use web or mobile."));
        }
        sql.value("source", source);
        sql.filter(matches, "source = {source:String}".into());
    }
    if let Some(id) = &filters.distinct_id {
        sql.value("distinct_id", id);
        sql.recordings
            .push("countIf(b.distinct_id = {distinct_id:String}) > 0".into());
    }
    if let Some(url) = &filters.url {
        sql.value("url_part", url);
        let has_it = "countIf(position(b.first_url, {url_part:String}) > 0) > 0";
        sql.filter(matches, has_it.into());
    }
    if let Some(person) = filters.person_id {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT known.distinct_id FROM person_distinct_ids known \
             JOIN persons person ON person.team_id = known.team_id AND person.id = known.person_id \
             WHERE person.team_id = $1 AND person.uuid = $2 LIMIT $3",
        )
        .bind(team)
        .bind(person)
        .bind(MAX_DISTINCT_IDS as i64 + 1)
        .fetch_all(&context.postgres)
        .await?;
        if ids.len() > MAX_DISTINCT_IDS {
            let detail = "This person has too many distinct ids to filter on.";
            return Err(ApiError::invalid("person_id", detail));
        }
        sql.list("person", ids);
        sql.recordings
            .push("countIf(b.distinct_id IN {person:Array(String)}) > 0".into());
    }
    if let Some(text) = &filters.console_text {
        sql.value("console_text", text);
        let sessions = format!(
            "session_id IN (SELECT session_id FROM replay_console_logs \
             WHERE team_id = {{team:Int64}}{around} \
             AND positionCaseInsensitiveUTF8(message, {{console_text:String}}) > 0)"
        );
        sql.filter(matches, sessions);
    }
    let commented = filters.commented.unwrap_or_default().then_some("");
    let comments = [
        ("commented", commented),
        ("comment_text", filters.comment_text.as_deref()),
    ];
    for (name, text) in comments {
        let Some(text) = text else { continue };
        // Postgres takes no text with it.
        if text.contains('\0') {
            return Err(ApiError::invalid(name, "This has invalid text."));
        }
        sql.list(name, views::commented(context, team, text).await?);
        let sessions = format!("session_id IN {{{name}:Array(String)}}");
        sql.filter(matches, sessions);
    }
    let mut names = match &filters.events {
        Some(events) => read_list("events", events, MAX_EVENTS)?,
        None => vec![],
    };
    names.extend(conditions.names.iter().cloned());
    for (index, event) in names.into_iter().enumerate() {
        sql.value(&format!("event_{index}"), event);
        let sessions = format!(
            "session_id IN (SELECT session_id FROM events \
             WHERE team_id = {{team:Int64}} AND event = {{event_{index}:String}} \
             AND session_id != ''{around})"
        );
        sql.filter(matches, sessions);
    }
    if !conditions.one_of.is_empty() {
        // What fits nothing here can still fit one of those.
        sql.choices.push("0".into());
    } else if !sql.choices.is_empty() {
        sql.recordings.push("fits = 1".into());
    }
    Ok(sql)
}

/// The opposite of a filter that excludes. None for others.
fn excluded(filter: &Value) -> Option<Value> {
    let operator = filter["operator"].as_str()?;
    let opposite = match operator {
        "is_not" => "exact",
        "is_not_set" => "is_set",
        "semver_neq" => "semver_eq",
        other => other.strip_prefix("not_")?,
    };
    let mut filter = filter.clone();
    filter["operator"] = opposite.into();
    Some(filter)
}

/// Asks for one event with all of its properties.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EventFilter {
    event: Option<String>,
    action: Option<i64>,
    /// Of the action, for the web app.
    #[allow(dead_code)]
    name: Option<Value>,
    properties: Vec<Value>,
}

/// What the engine must look for in the events of a session, their persons and cohorts.
#[derive(Debug)]
struct Condition {
    event: Option<String>,
    action: Option<i64>,
    properties: Vec<Value>,
    /// No event may fit.
    excludes: bool,
}

impl Condition {
    /// One filter on a property.
    fn property(filter: &Value) -> Self {
        let opposite = excluded(filter);
        Self {
            event: None,
            action: None,
            excludes: opposite.is_some(),
            properties: vec![opposite.unwrap_or_else(|| filter.clone())],
        }
    }

    /// Those of the recordings that fit.
    async fn sessions(
        &self,
        context: &Context,
        (team, user): (TeamId, Option<UserId>),
        rows: &[&Row],
    ) -> Result<BTreeSet<String>, ApiError> {
        // The time spares the engine from reading all events.
        let from = rows.iter().map(|row| row.start_ms).min();
        let to = rows.iter().map(|row| row.end_ms).max();
        let (Some(from), Some(to)) = (from, to) else {
            return Ok(BTreeSet::new());
        };
        let day = |time: i64, days| (milliseconds(time) + TimeDelta::days(days)).to_rfc3339();
        let ids: Vec<&str> = rows.iter().map(|row| row.session_id.as_str()).collect();
        let mut values = json!({"ids": ids});
        let mut also = String::new();
        if let Some(event) = &self.event {
            values["event"] = event.as_str().into();
            also.push_str(" AND event = {event}");
        }
        if let Some(action) = self.action {
            also.push_str(&format!(" AND matchesAction({action})"));
        }
        let query = json!({
            "kind": "HogQLQuery",
            "query": format!("SELECT DISTINCT $session_id FROM events \
                WHERE {{filters}} AND $session_id IN {{ids}}{also} LIMIT {MAX_PAGE}"),
            "values": values,
            "filters": {
                "dateRange": {"date_from": day(from, -1), "date_to": day(to, 1),
                    "explicitDate": true},
                "properties": self.properties,
            },
        });
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        let answer = context.query.run_for(team, user, request).await?;
        let found = answer.results.as_array().into_iter().flatten();
        let found: BTreeSet<&str> = found.filter_map(|row| row[0].as_str()).collect();
        let fits = |row: &&&Row| found.contains(row.session_id.as_str()) != self.excludes;
        let rows = rows.iter().filter(fits);
        Ok(rows.map(|row| row.session_id.clone()).collect())
    }
}

/// Filters on the events of a session.
#[derive(Debug, Default)]
struct Conditions {
    /// The session has an event with each of these names. ClickHouse answers that faster.
    names: Vec<String>,
    all_of: Vec<Condition>,
    /// Of these and of `Sql::choices`, one is enough. Empty if there is no choice.
    one_of: Vec<Condition>,
}

impl Conditions {
    fn read(filters: &Filters, test_accounts: &Value) -> Result<Self, ApiError> {
        let read = |name: &str, json: &Option<String>| -> Result<Vec<Value>, ApiError> {
            let invalid = |detail: String| ApiError::invalid(name, detail);
            let list: Vec<Value> = match json {
                Some(json) => serde_json::from_str(json)
                    .map_err(|_| invalid("This is not a JSON list of filters.".into()))?,
                None => vec![],
            };
            if list.len() > MAX_PROPERTIES || list.iter().any(|filter| !filter.is_object()) {
                return Err(invalid(format!("At most {MAX_PROPERTIES} filters.")));
            }
            Ok(list)
        };
        let properties = read("properties", &filters.properties)?;
        let mut found: Vec<_> = properties.iter().map(Condition::property).collect();
        let mut names = vec![];
        for filter in read("event_filters", &filters.event_filters)? {
            let invalid = |detail: &str| ApiError::invalid("event_filters", detail);
            let filter: EventFilter = serde_json::from_value(filter)
                .map_err(|_| invalid("Use event, action and properties."))?;
            let is_wrong = |filter: &Value| !filter.is_object();
            if filter.properties.len() > MAX_PROPERTIES || filter.properties.iter().any(is_wrong) {
                return Err(invalid(&format!(
                    "At most {MAX_PROPERTIES} properties each."
                )));
            }
            match filter {
                EventFilter {
                    event: Some(event),
                    action: None,
                    properties,
                    ..
                } if properties.is_empty() => names.push(event),
                EventFilter {
                    event,
                    action,
                    properties,
                    ..
                } => {
                    if event.is_none() && action.is_none() && properties.is_empty() {
                        return Err(invalid("Each needs an event, an action or a property."));
                    }
                    found.push(Condition {
                        event,
                        action,
                        properties,
                        excludes: false,
                    });
                }
            }
        }
        if names.len() + found.len() > MAX_PROPERTIES + MAX_EVENTS {
            let detail = "There are too many filters.";
            return Err(ApiError::invalid("event_filters", detail));
        }
        let (mut all_of, one_of) = match filters.matches {
            Match::All => (found, vec![]),
            Match::Any => (vec![], found),
        };
        if filters.filter_test_accounts {
            let tests = test_accounts.as_array().into_iter().flatten();
            all_of.extend(tests.map(Condition::property));
        }
        Ok(Self {
            names,
            all_of,
            one_of,
        })
    }

    fn is_empty(&self) -> bool {
        self.all_of.is_empty() && self.one_of.is_empty()
    }

    /// Those of the recordings that fit.
    async fn matching(
        &self,
        context: &Context,
        caller: (TeamId, Option<UserId>),
        mut rows: Vec<Row>,
    ) -> Result<Vec<Row>, ApiError> {
        for condition in &self.all_of {
            let all: Vec<&Row> = rows.iter().collect();
            let found = condition.sessions(context, caller, &all).await?;
            rows.retain(|row| found.contains(&row.session_id));
        }
        if self.one_of.is_empty() {
            return Ok(rows);
        }
        let mut fitting: BTreeSet<String> = BTreeSet::new();
        for condition in &self.one_of {
            let open = |row: &&Row| row.fits == 0 && !fitting.contains(&row.session_id);
            let left: Vec<&Row> = rows.iter().filter(open).collect();
            let found = condition.sessions(context, caller, &left).await?;
            fitting.extend(found);
        }
        rows.retain(|row| row.fits == 1 || fitting.contains(&row.session_id));
        Ok(rows)
    }
}

/// Lists recordings.
///
/// Pages stay in order while new recordings arrive. A page can have fewer results than
/// `limit` although there are more: only `next` tells.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings",
    operation_id = "listRecordings", tag = "session_recordings",
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = RecordingList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    filters: Result<Query<Filters>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<RecordingList>, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let (team, user) = (access.team.id, access.user_id);
    let Query(filters) = filters.map_err(|error| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    })?;
    let limit = filters.limit.unwrap_or(50);
    if !(1..=MAX_PAGE).contains(&limit) {
        return Err(ApiError::invalid("limit", format!("Use 1 to {MAX_PAGE}.")));
    }
    if filters.playlist.is_some() {
        context.auth.team(&headers, team, READ_PLAYLIST).await?;
    }
    if filters.commented == Some(true) || filters.comment_text.is_some() {
        context.auth.team(&headers, team, READ_COMMENT).await?;
    }
    let conditions = Conditions::read(&filters, &access.team.test_account_filters)?;
    let base = read_filters(&context, team, &filters, &conditions).await?;
    let column = filters.order.column();
    let (compare, direction) = match filters.direction {
        Direction::Asc => (">", "ASC"),
        Direction::Desc => ("<", "DESC"),
    };
    let cursor = |row: &Row| format!("{}:{}", filters.order.value(row), row.session_id);
    let mut next = filters.after.clone();
    let mut found: Vec<Row> = Vec::new();
    // Whether a session fits is only known after a look at its events, and at who has watched
    // it. So pages are read until there are enough.
    let (rounds, page) = match conditions.is_empty() && filters.hide_viewed.is_none() {
        true => (1, limit),
        false => (ROUNDS, MAX_PAGE),
    };
    for _ in 0..rounds {
        let mut sql = base.clone();
        if let Some(after) = &next {
            let parts = after
                .split_once(':')
                .and_then(|(value, id)| Some((value.parse::<i64>().ok()?, id)));
            let invalid = || ApiError::invalid("after", "Use `next` of the page before.");
            let (value, id) = parts.ok_or_else(invalid)?;
            sql.value("after", value);
            sql.value("after_id", id);
            sql.recordings.push(format!(
                "(toInt64({column}), session_id) {compare} ({{after:Int64}}, {{after_id:String}})"
            ));
        }
        let end = format!(
            " ORDER BY toInt64({column}) {direction}, session_id {direction} LIMIT {}",
            page + 1
        );
        let mut rows = sql.run(&context, team, &end).await?;
        let has_more = rows.len() > page as usize;
        rows.truncate(page as usize);
        next = rows.last().filter(|_| has_more).map(cursor);
        if let Some(hide) = filters.hide_viewed {
            let ids: Vec<&str> = rows.iter().map(|row| row.session_id.as_str()).collect();
            let seen = views::viewed(&context, team, user, hide, &ids).await?;
            rows.retain(|row| !seen.contains(&row.session_id));
        }
        let mut rows = conditions.matching(&context, (team, user), rows).await?;
        let space = limit as usize - found.len();
        if rows.len() > space {
            rows.truncate(space);
            next = rows.last().map(cursor);
        }
        found.extend(rows);
        if next.is_none() || found.len() == limit as usize {
            break;
        }
    }
    let mut results = finish(&context, team, found).await?;
    views::add_viewers(&context, team, user, &mut results).await?;
    Ok(Json(RecordingList { results, next }))
}

/// One recording with its figures.
#[utoipa::path(get, path = "/api/projects/{team_id}/session_recordings/{session_id}",
    operation_id = "getRecording", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path)),
    responses((status = 200, body = Recording), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<Json<Recording>, ApiError> {
    let access = context.auth.team(&headers, team, READ).await?;
    let team = access.team.id;
    let mut found = recordings_by_id(&context, team, &[session_id]).await?;
    views::add_viewers(&context, team, access.user_id, &mut found).await?;
    found.pop().map(Json).ok_or(ApiError::NotFound)
}

/// Deletes recordings for good: later uploads and copies do not bring them back, also
/// for ids that have no data yet. They disappear at once, their rows within seconds, and
/// their data in the files after a day, at the latest after 7. For the migration too, so
/// it adds nothing to the activity log.
pub async fn delete_recordings(
    context: &Context,
    team: TeamId,
    session_ids: Vec<String>,
) -> Result<(), ApiError> {
    delete_for(context, team, session_ids, None).await
}

/// `caller` is noted in the activity log.
async fn delete_for(
    context: &Context,
    team: TeamId,
    session_ids: Vec<String>,
    caller: Option<&TeamAccess>,
) -> Result<(), ApiError> {
    for ids in session_ids.chunks(IDS_PER_QUERY) {
        let mut transaction = context.postgres.begin().await?;
        lock_playlists(&mut transaction, team, true).await?;
        // The time is that of the last request, so that the hourly job looks again.
        sqlx::query(
            "INSERT INTO recording_deletions (team_id, session_id) \
             SELECT DISTINCT $1, id FROM unnest($2::text[]) id \
             ON CONFLICT (team_id, session_id) DO UPDATE SET requested_at = now()",
        )
        .bind(team)
        .bind(ids)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "DELETE FROM recording_playlist_items item USING recording_playlists playlist \
             WHERE playlist.id = item.playlist_id AND playlist.team_id = $1 \
             AND item.session_id = ANY($2)",
        )
        .bind(team)
        .bind(ids)
        .execute(&mut *transaction)
        .await?;
        super::sharing::remove_links(&mut transaction, team, ids).await?;
        views::forget(&mut transaction, team, ids).await?;
        if let Some(access) = caller {
            for id in ids {
                let item = ("Replay", id.as_str());
                record(&mut transaction, access, item, "deleted", json!({})).await?;
            }
        }
        let job = Delete::job(team, ids.to_vec());
        context.jobs.enqueue_in(&mut transaction, job).await?;
        transaction.commit().await?;
    }
    Ok(())
}

/// Deletes a recording for good.
///
/// Nobody can open it any more, at once. Its data is erased from storage within 7 days.
/// Backups keep it until they expire.
#[utoipa::path(delete, path = "/api/projects/{team_id}/session_recordings/{session_id}",
    operation_id = "deleteRecording", tag = "session_recordings",
    params(("team_id" = i64, Path), ("session_id" = String, Path)),
    responses((status = 204), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Path((team, session_id)): Path<(TeamId, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    check_exists(&context, team, &session_id).await?;
    delete_for(&context, team, vec![session_id], Some(&access)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether a player could open it.
pub async fn check_exists(context: &Context, team: TeamId, id: &str) -> Result<(), ApiError> {
    check_not_deleted(context, team, id).await?;
    let found = existing(context, team, &[id.to_owned()]).await?;
    if found.is_empty() {
        Err(ApiError::NotFound)
    } else {
        Ok(())
    }
}

pub async fn existing(
    context: &Context,
    team: TeamId,
    ids: &[String],
) -> Result<Vec<String>, ApiError> {
    #[derive(Deserialize)]
    struct Id {
        session_id: String,
    }
    let mut found = vec![];
    for ids in ids.chunks(IDS_PER_QUERY) {
        let query = context.clickhouse_read.statement(
            "SELECT DISTINCT session_id FROM replay_blocks \
             WHERE team_id = {team:Int64} AND session_id IN {ids:Array(String)}",
        );
        let rows = query
            .param("team", team)
            .param_array("ids", ids)
            .rows()
            .await;
        let rows: Vec<Id> = rows.map_err(query_failed)?;
        found.extend(rows.into_iter().map(|row| row.session_id));
    }
    found.sort_unstable();
    Ok(found)
}

#[derive(Deserialize, ToSchema)]
pub struct BulkDelete {
    /// 1 to 1000.
    session_recording_ids: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct BulkDeleted {
    /// Ids that do not exist are left out.
    deleted_count: usize,
}

/// Deletes several recordings for good.
///
/// Nobody can open them any more, at once. Their data is erased from storage within 7 days.
/// Backups keep them until they expire.
#[utoipa::path(post, path = "/api/projects/{team_id}/session_recordings/bulk_delete",
    operation_id = "deleteRecordings", tag = "session_recordings",
    params(("team_id" = i64, Path)), request_body = BulkDelete,
    responses((status = 200, body = BulkDeleted), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn bulk_delete(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Result<Json<BulkDelete>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<BulkDeleted>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let Json(body) = super::playlists::read_body(body)?;
    let ids: BTreeSet<String> = body.session_recording_ids.into_iter().collect();
    if ids.is_empty() || ids.len() > MAX_DELETE {
        let detail = format!("Give 1 to {MAX_DELETE} ids.");
        return Err(ApiError::invalid("session_recording_ids", detail));
    }
    let ids: Vec<String> = ids.into_iter().collect();
    let found = existing(&context, team, &ids).await?;
    let deleted_count = found.len();
    delete_for(&context, team, found, Some(&access)).await?;
    Ok(Json(BulkDeleted { deleted_count }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_in_filters() {
        let now = milliseconds(1_800_000_000_000);
        let read = |text, end| read_time("x", text, now, end).ok();
        assert_eq!(read("-1h", false), Some(1_800_000_000_000 - 3_600_000));
        assert_eq!(read("-2w", false), read("-14d", true));
        assert_eq!(read("1970-01-02", false), Some(86_400_000));
        assert_eq!(read("1970-01-02", true), Some(2 * 86_400_000));
        assert_eq!(read("1970-01-01T01:00:00+01:00", true), Some(0));
        for text in [
            "",
            "-",
            "-d",
            "-1",
            "-é",
            "--1d",
            "-99999999999999d",
            "1970-01-32",
            "x",
            "5",
        ] {
            assert_eq!(read(text, false), None, "{text}");
        }
        assert!(read_seconds("x", f64::NAN).is_err() && read_seconds("x", -1.0).is_err());
        assert_eq!(read_seconds("x", 1.5).unwrap(), 1500);
    }
}
