//! How often issues happened. The counts come from the events, the rest from Postgres.

use std::collections::HashMap;

use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::json::{Room, too_large};
use app_core::patterns::Budget;
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::Team;
use app_query::dates::Clock;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

use super::issues::{COLUMNS, Issue, IssueRow, Severity, Status, find};
use super::{Body, READ, page, read_body};
use crate::rules::Filter;

/// More are not counted: the ones with the most events are.
const MAX_ISSUES: usize = 10_000;
const BUCKETS: i64 = 30;
const MAX_BUCKETS: i64 = 200;
const DEFAULT_FROM: &str = "-7d";
const MAX_EXCLUDED: usize = 1000;
/// Values of a property that are counted one by one.
const MAX_VALUES: usize = 500;

/// Dates are in PostHog's format, such as `-7d`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct Range {
    date_from: Option<String>,
    date_to: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    #[default]
    LastSeen,
    FirstSeen,
    Occurrences,
    Users,
    Sessions,
    /// From critical to low, and then those without one.
    Severity,
}

#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct ListQuery {
    date_range: Range,
    /// None: all of them.
    status: Option<Status>,
    /// None: all of them.
    severity: Option<Severity>,
    /// None: all of them.
    tag: Option<String>,
    /// Id of a person.
    assignee: Option<i64>,
    /// Part of the name or description.
    search: String,
    /// These are left out, though they fit.
    exclude: Vec<Uuid>,
    /// Property filters, as in insights: a list, or a group such as
    /// `{"type": "OR", "values": [...]}`.
    #[schema(value_type = Object)]
    filters: Value,
    filter_test_accounts: bool,
    order_by: Order,
    ascending: bool,
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct Numbers {
    occurrences: u64,
    users: u64,
    sessions: u64,
    volume_buckets: Vec<Bucket>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Bucket {
    /// Its start.
    label: DateTime<Utc>,
    value: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ListedIssue {
    #[serde(flatten)]
    issue: Issue,
    /// In the date range.
    last_seen: DateTime<Utc>,
    /// Name of the SDK of the last event.
    library: Option<String>,
    /// File in which it happened.
    source: Option<String>,
    /// And the function.
    function: Option<String>,
    aggregations: Numbers,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssueList {
    count: usize,
    results: Vec<ListedIssue>,
}

/// Both ends of a date range.
#[derive(Clone, Copy)]
struct Span {
    from: DateTime<Utc>,
    to: DateTime<Utc>,
}

impl Span {
    fn read(team: &Team, range: &Range) -> Result<Self, ApiError> {
        let now = Utc::now();
        let clock = Clock {
            now,
            timezone: team.timezone.parse().unwrap_or(chrono_tz::Tz::UTC),
            week_starts_monday: team.week_starts_monday,
        };
        let from = range.date_from.as_deref().unwrap_or(DEFAULT_FROM);
        let range = clock.range(Some(from), range.date_to.as_deref(), false);
        let range = range
            .map_err(|text| ApiError::invalid("date_range", format!("`{text}` is not a date.")))?;
        // For all time: long enough for this product.
        let from = range.from.unwrap_or(now - TimeDelta::days(730));
        let to = range.to.unwrap_or(now).min(now + TimeDelta::days(1));
        Ok(Self {
            from,
            to: to.max(from + TimeDelta::seconds(1)),
        })
    }

    /// Length of a bucket in seconds.
    fn width(self, buckets: i64) -> i64 {
        let seconds = (self.to - self.from).num_seconds() + 1;
        (seconds + buckets - 1) / buckets
    }

    fn buckets(self, width: i64, values: &HashMap<i64, u64>) -> Vec<Bucket> {
        let count = ((self.to - self.from).num_seconds() / width + 1).min(MAX_BUCKETS);
        let buckets = (0..count).map(|n| Bucket {
            label: self.from + TimeDelta::seconds(n * width),
            value: values.get(&n).copied().unwrap_or(0),
        });
        buckets.collect()
    }
}

/// A query on the exceptions of a team. `{issue}` in the text is the issue of an event.
struct Exceptions<'a> {
    context: &'a Context,
    team: TeamId,
    span: Span,
    filters: &'a Value,
    without_tests: bool,
}

impl Exceptions<'_> {
    async fn run(&self, sql: &str, mut values: Value) -> Result<Vec<Vec<Value>>, ApiError> {
        let time = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Micros, true);
        let mut issue = "properties.$exception_issue_id".to_owned();
        if sql.contains("{issue}") {
            let moved: Vec<(String, Uuid)> = sqlx::query_as(
                "SELECT fingerprint, issue_id FROM error_fingerprints \
                 WHERE team_id = $1 AND is_moved ORDER BY fingerprint",
            )
            .bind(self.team)
            .fetch_all(&self.context.postgres)
            .await?;
            if !moved.is_empty() {
                issue = format!(
                    "transform(ifNull(properties.$exception_fingerprint, ''), \
                     {{moved}}, {{targets}}, ifNull({issue}, ''))"
                );
                let (names, ids): (Vec<_>, Vec<_>) = moved.into_iter().unzip();
                values["moved"] = json!(names);
                values["targets"] = json!(ids);
            }
        }
        values["from"] = json!(time(self.span.from));
        let query = json!({
            "kind": "HogQLQuery",
            "query": sql.replace("{issue}", &issue),
            "values": values,
            "filters": {
                "dateRange": {
                    "date_from": time(self.span.from),
                    "date_to": time(self.span.to),
                    "explicitDate": true,
                },
                "properties": self.filters,
                "filterTestAccounts": self.without_tests,
            },
        });
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        let answer = self.context.query.run(self.team, request).await?;
        let rows = answer.results.as_array().cloned().unwrap_or_default();
        let rows = rows.into_iter().filter_map(|row| match row {
            Value::Array(row) => Some(row),
            _ => None,
        });
        Ok(rows.collect())
    }

    /// Events by bucket, for each of these issues.
    async fn volumes(
        &self,
        issues: &[Uuid],
        width: i64,
        search: &str,
    ) -> Result<HashMap<Uuid, HashMap<i64, u64>>, ApiError> {
        let sql = format!(
            "SELECT {{issue}} AS issue, \
                 intDiv(dateDiff('second', toDateTime({{from}}), timestamp), {{width}}) AS bucket, \
                 count() FROM events \
             WHERE event = '$exception' AND {{filters}} AND issue IN {{ids}} AND {} \
             GROUP BY issue, bucket LIMIT 50000",
            searched(search)
        );
        let values = json!({"width": width, "ids": issues, "search": pattern(search)});
        let rows = self.run(&sql, values).await?;
        let mut volumes: HashMap<Uuid, HashMap<i64, u64>> = HashMap::new();
        for row in rows {
            let [issue, bucket, count] = &row[..] else {
                continue;
            };
            if let (Some(issue), Some(bucket)) = (read_id(issue), bucket.as_i64()) {
                let values = volumes.entry(issue).or_default();
                values.insert(bucket, read_count(count));
            }
        }
        Ok(volumes)
    }
}

fn read_id(value: &Value) -> Option<Uuid> {
    value.as_str()?.parse().ok()
}

fn read_count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn read_time(value: &Value) -> Option<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    Some(time.to_utc())
}

fn read_text(value: &Value) -> Option<String> {
    let text = value.as_str().filter(|text| !text.is_empty())?;
    Some(text.to_owned())
}

/// For `LIKE`.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// A condition on events for a text that somebody looks for. `{search}` is its pattern.
fn searched(search: &str) -> &'static str {
    match search.trim() {
        "" => "true",
        _ => {
            "(properties.$exception_types ILIKE {search} \
                OR properties.$exception_values ILIKE {search} \
                OR properties.$exception_sources ILIKE {search} \
                OR properties.$exception_functions ILIKE {search} \
                OR properties.$current_url ILIKE {search} \
                OR distinct_id ILIKE {search} \
                OR person.properties.email ILIKE {search})"
        }
    }
}

fn pattern(search: &str) -> String {
    format!("%{}%", escaped(search.trim()))
}

/// What is asked for of the events of an issue.
struct Counted {
    last_seen: DateTime<Utc>,
    library: Option<String>,
    source: Option<String>,
    function: Option<String>,
    numbers: Numbers,
}

/// Lists issues that happened in a date range, with their counts.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/query",
    operation_id = "listErrorIssues", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = ListQuery,
    responses((status = 200, body = IssueList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<ListQuery>,
) -> Result<Json<IssueList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team;
    let query = read_body(body)?;
    super::check_text("search", &query.search, 400)?;
    super::check_text("tag", query.tag.as_deref().unwrap_or_default(), 400)?;
    if query.exclude.len() > MAX_EXCLUDED {
        let detail = format!("At most {MAX_EXCLUDED} issues.");
        return Err(ApiError::invalid("exclude", detail));
    }
    let span = Span::read(&team, &query.date_range)?;
    let exceptions = Exceptions {
        context: &context,
        team: team.id,
        span,
        filters: &query.filters,
        without_tests: query.filter_test_accounts,
    };
    let sql = format!(
        "SELECT {{issue}} AS issue, count() AS occurrences, count(DISTINCT person_id), \
             uniqIf($session_id, $session_id != ''), max(timestamp), \
             argMax(properties.$lib, timestamp), \
             argMax(JSONExtractString(properties.$exception_sources, -1), timestamp), \
             argMax(JSONExtractString(properties.$exception_functions, -1), timestamp) \
         FROM events WHERE event = '$exception' AND {{filters}} \
             AND properties.$exception_issue_id IS NOT NULL \
         GROUP BY issue ORDER BY occurrences DESC LIMIT {MAX_ISSUES}"
    );
    let rows = exceptions.run(&sql, json!({})).await?;
    let mut counted: HashMap<Uuid, Counted> = HashMap::new();
    for row in rows {
        let [
            issue,
            occurrences,
            users,
            sessions,
            last,
            library,
            source,
            function,
        ] = &row[..]
        else {
            continue;
        };
        if let (Some(issue), Some(last_seen)) = (read_id(issue), read_time(last)) {
            let one = Counted {
                last_seen,
                library: read_text(library),
                source: read_text(source),
                function: read_text(function),
                numbers: Numbers {
                    occurrences: read_count(occurrences),
                    users: read_count(users),
                    sessions: read_count(sessions),
                    volume_buckets: vec![],
                },
            };
            counted.insert(issue, one);
        }
    }
    let ids: Vec<Uuid> = counted.keys().copied().collect();
    let search = escaped(query.search.trim());
    let sql = format!(
        "SELECT {COLUMNS} FROM error_issues i WHERE i.team_id = $1 AND i.id = ANY($2) \
             AND ($3::text IS NULL OR i.status = $3) \
             AND ($4::bigint IS NULL OR i.assignee_id = $4) \
             AND ($5 = '' OR i.name ILIKE '%' || $5 || '%' \
                 OR i.description ILIKE '%' || $5 || '%') \
             AND ($6::text IS NULL OR i.severity = $6) \
             AND ($7::text IS NULL OR EXISTS (SELECT FROM error_issue_tags t \
                 WHERE t.issue_id = i.id AND t.name = $7 AND NOT t.is_removed)) \
             AND i.id <> ALL($8)"
    );
    let rows: Vec<IssueRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team.id)
        .bind(ids)
        .bind(query.status.map(Status::name))
        .bind(query.assignee)
        .bind(search)
        .bind(query.severity.map(Severity::name))
        .bind(query.tag)
        .bind(&query.exclude)
        .fetch_all(&context.postgres)
        .await?;
    let mut found: Vec<ListedIssue> = rows
        .into_iter()
        .filter_map(|row| {
            let counted = counted.remove(&row.id)?;
            Some(ListedIssue {
                issue: row.into(),
                last_seen: counted.last_seen,
                library: counted.library,
                source: counted.source,
                function: counted.function,
                aggregations: counted.numbers,
            })
        })
        .collect();
    let key = |one: &ListedIssue| match query.order_by {
        Order::LastSeen => one.last_seen.timestamp_micros(),
        Order::FirstSeen => one.issue.first_seen.timestamp_micros(),
        Order::Occurrences => one.aggregations.occurrences as i64,
        Order::Users => one.aggregations.users as i64,
        Order::Sessions => one.aggregations.sessions as i64,
        Order::Severity => one.issue.severity.map_or(0, |severity| severity as i64 + 1),
    };
    // Of those that are equal the newest is first, in both directions.
    found.sort_by_key(|one| {
        let key = if query.ascending { key(one) } else { -key(one) };
        (key, -one.last_seen.timestamp_micros(), one.issue.id)
    });
    let count = found.len();
    let (limit, offset) = page(query.limit, query.offset);
    let results = found.into_iter().skip(offset as usize);
    let mut results: Vec<ListedIssue> = results.take(limit.min(100) as usize).collect();
    if !results.is_empty() {
        let ids: Vec<Uuid> = results.iter().map(|one| one.issue.id).collect();
        let width = span.width(BUCKETS);
        let volumes = exceptions.volumes(&ids, width, "").await?;
        let none = HashMap::new();
        for one in &mut results {
            let values = volumes.get(&one.issue.id).unwrap_or(&none);
            one.aggregations.volume_buckets = span.buckets(width, values);
        }
    }
    Ok(Json(IssueList { count, results }))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct IssueQuery {
    date_range: Range,
    #[schema(value_type = Object)]
    filters: Value,
    filter_test_accounts: bool,
    /// Text of the exception, the address, or the email address of the person.
    search: String,
    /// Up to 200.
    buckets: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Share {
    value: String,
    count: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssueNumbers {
    #[serde(flatten)]
    numbers: Numbers,
    last_seen: Option<DateTime<Utc>>,
    /// The most frequent values of some properties, by the name of the property.
    breakdowns: HashMap<String, Vec<Share>>,
}

const BREAKDOWNS: [&str; 6] = [
    "$browser",
    "$os",
    "$device_type",
    "$geoip_country_code",
    "$pathname",
    "$lib",
];

/// Counts the events of an issue.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/{id}/numbers",
    operation_id = "getErrorIssueNumbers", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = IssueQuery,
    responses((status = 200, body = IssueNumbers), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn numbers(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<IssueQuery>,
) -> Result<Json<IssueNumbers>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team;
    let query = read_body(body)?;
    let issue = find(&context, team.id, id).await?.id;
    let span = Span::read(&team, &query.date_range)?;
    let exceptions = Exceptions {
        context: &context,
        team: team.id,
        span,
        filters: &query.filters,
        without_tests: query.filter_test_accounts,
    };
    let width = span.width(query.buckets.unwrap_or(BUCKETS).clamp(1, MAX_BUCKETS));
    super::check_text("search", &query.search, 400)?;
    let totals = format!(
        "SELECT count(), count(DISTINCT person_id), \
             uniqIf($session_id, $session_id != ''), max(timestamp) \
         FROM events WHERE event = '$exception' AND {{filters}} AND {{issue}} = {{id}} AND {}",
        searched(&query.search)
    );
    let shares = "SELECT part.1 AS name, part.2 AS value, count() AS found FROM ( \
             SELECT arrayJoin(arrayZip({names}, [ \
                 toString(properties.$browser), toString(properties.$os), \
                 toString(properties.$device_type), toString(properties.$geoip_country_code), \
                 toString(properties.$pathname), toString(properties.$lib)])) AS part \
             FROM events WHERE event = '$exception' AND {filters} AND {issue} = {id}) \
         WHERE isNotNull(value) GROUP BY name, value ORDER BY found DESC LIMIT 10 BY name";
    let ids = [issue];
    let totals = exceptions.run(
        &totals,
        json!({"id": issue, "search": pattern(&query.search)}),
    );
    let shares = exceptions.run(shares, json!({"id": issue, "names": BREAKDOWNS}));
    let volumes = exceptions.volumes(&ids, width, &query.search);
    let (totals, shares, volumes) = futures::try_join!(totals, shares, volumes)?;
    let mut numbers = Numbers::default();
    let mut last_seen = None;
    if let Some([occurrences, users, sessions, last]) = totals.first().map(|row| &row[..]) {
        numbers.occurrences = read_count(occurrences);
        numbers.users = read_count(users);
        numbers.sessions = read_count(sessions);
        last_seen = read_time(last).filter(|_| numbers.occurrences > 0);
    }
    let none = HashMap::new();
    numbers.volume_buckets = span.buckets(width, volumes.get(&issue).unwrap_or(&none));
    let mut breakdowns: HashMap<String, Vec<Share>> = HashMap::new();
    for row in shares {
        let [name, value, count] = &row[..] else {
            continue;
        };
        if let (Some(name), Some(value)) = (read_text(name), read_text(value)) {
            let count = read_count(count);
            breakdowns
                .entry(name)
                .or_default()
                .push(Share { value, count });
        }
    }
    Ok(Json(IssueNumbers {
        numbers,
        last_seen,
        breakdowns,
    }))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct EventQuery {
    date_range: Range,
    #[schema(value_type = Object)]
    filters: Value,
    filter_test_accounts: bool,
    /// Text of the exception, the address, or the email address of the person.
    search: String,
    /// Only this one.
    uuid: Option<Uuid>,
    /// Only those of a session that has a recording.
    with_recording: bool,
    /// Up to 100.
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssueEvent {
    uuid: Uuid,
    timestamp: DateTime<Utc>,
    distinct_id: String,
    person_id: Option<Uuid>,
    /// Of the recording, if there is one.
    session_id: Option<String>,
    has_recording: bool,
    /// With `$exception_list`, which has the stack.
    #[schema(value_type = Object)]
    properties: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EventList {
    /// From the newest to the oldest.
    results: Vec<IssueEvent>,
    has_more: bool,
}

/// Lists the events of an issue.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/{id}/events",
    operation_id = "listErrorIssueEvents", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = EventQuery,
    responses((status = 200, body = EventList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn events(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<EventQuery>,
) -> Result<Json<EventList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team;
    let query = read_body(body)?;
    let issue = find(&context, team.id, id).await?.id;
    let exceptions = Exceptions {
        context: &context,
        team: team.id,
        span: Span::read(&team, &query.date_range)?,
        filters: &query.filters,
        without_tests: query.filter_test_accounts,
    };
    let (limit, offset) = page(Some(query.limit.unwrap_or(20).min(100)), query.offset);
    super::check_text("search", &query.search, 400)?;
    let one = match query.uuid {
        Some(_) => "uuid = {uuid}",
        None => "true",
    };
    let recorded = match query.with_recording {
        true => {
            "$session_id IN (SELECT session_id FROM session_replay_events \
                WHERE start_time >= toDateTime({from}) - INTERVAL 1 DAY)"
        }
        false => "true",
    };
    let sql = format!(
        "SELECT uuid, timestamp, distinct_id, person_id, $session_id, properties FROM events \
         WHERE event = '$exception' AND {{filters}} AND {{issue}} = {{id}} \
             AND {one} AND {recorded} AND {} \
         ORDER BY timestamp DESC, uuid LIMIT {} OFFSET {}",
        searched(&query.search),
        limit + 1,
        offset.min(100_000)
    );
    let mut rows = exceptions
        .run(
            &sql,
            json!({"id": issue, "uuid": query.uuid, "search": pattern(&query.search)}),
        )
        .await?;
    let has_more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let mut room = Room::default();
    let mut results: Vec<IssueEvent> = rows
        .into_iter()
        .filter_map(|row| {
            let [uuid, timestamp, distinct_id, person, session, properties] =
                <[Value; 6]>::try_from(row).ok()?;
            Some(IssueEvent {
                uuid: read_id(&uuid)?,
                timestamp: read_time(&timestamp)?,
                distinct_id: distinct_id.as_str()?.to_owned(),
                person_id: read_id(&person),
                session_id: read_text(&session),
                has_recording: false,
                properties: match properties {
                    Value::String(text) if !room.takes(&text) => too_large(),
                    Value::String(text) => serde_json::from_str(&text).unwrap_or_default(),
                    other => other,
                },
            })
        })
        .collect();
    let sessions: Vec<&String> = results
        .iter()
        .filter_map(|e| e.session_id.as_ref())
        .collect();
    if !sessions.is_empty() {
        let query = json!({"kind": "HogQLQuery", "values": {"ids": sessions}, "query":
            "SELECT DISTINCT session_id FROM session_replay_events WHERE session_id IN {ids}"});
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::CacheAllowed,
        };
        let answer = context.query.run(team.id, request).await?;
        let found = answer.results;
        let found = found.as_array().into_iter().flatten();
        let found: Vec<&str> = found.filter_map(|row| row[0].as_str()).collect();
        for event in &mut results {
            let session = event.session_id.as_deref();
            event.has_recording = session.is_some_and(|session| found.contains(&session));
        }
    }
    Ok(Json(EventList { results, has_more }))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct BreakdownQuery {
    date_range: Range,
    #[schema(value_type = Object)]
    filters: Value,
    filter_test_accounts: bool,
    search: String,
    /// Name of a property of the events.
    property: String,
    /// Up to 500.
    limit: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssueValueCount {
    /// None: events without the property.
    value: Option<String>,
    count: u64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IssueBreakdown {
    /// Of all values, also of those that are not in the list.
    total: u64,
    /// The most frequent first.
    results: Vec<IssueValueCount>,
}

/// Counts the values that a property has in the events of an issue.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/issues/{id}/breakdown",
    operation_id = "getErrorIssueBreakdown", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = BreakdownQuery,
    responses((status = 200, body = IssueBreakdown), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn breakdown(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
    body: Body<BreakdownQuery>,
) -> Result<Json<IssueBreakdown>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team;
    let query = read_body(body)?;
    super::check_text("property", &query.property, 400)?;
    super::check_text("search", &query.search, 400)?;
    // Braces would be read as a placeholder.
    if query.property.is_empty() || query.property.contains(['{', '}']) {
        return Err(ApiError::invalid("property", "Pick a property."));
    }
    let issue = find(&context, team.id, id).await?.id;
    let exceptions = Exceptions {
        context: &context,
        team: team.id,
        span: Span::read(&team, &query.date_range)?,
        filters: &query.filters,
        without_tests: query.filter_test_accounts,
    };
    let name = query.property.replace('\\', "\\\\").replace('`', "\\`");
    let limit = query.limit.unwrap_or(100).clamp(1, MAX_VALUES as i64);
    let events = format!(
        "FROM events WHERE event = '$exception' AND {{filters}} AND {{issue}} = {{id}} AND {}",
        searched(&query.search)
    );
    let values = json!({"id": issue, "search": pattern(&query.search)});
    let all = format!("SELECT count() {events}");
    let sql = format!(
        "SELECT nullIf(toString(properties.`{name}`), '') AS value, count() AS found {events} \
         GROUP BY value ORDER BY found DESC, value LIMIT {limit}"
    );
    let all = exceptions.run(&all, values.clone());
    let (all, rows) = futures::try_join!(all, exceptions.run(&sql, values))?;
    let total = all.first().and_then(|row| row.first());
    let total = total.map_or(0, read_count);
    let results = rows.iter().filter_map(|row| {
        let [value, count] = &row[..] else {
            return None;
        };
        Some(IssueValueCount {
            value: read_text(value),
            count: read_count(count),
        })
    });
    Ok(Json(IssueBreakdown {
        total,
        results: results.collect(),
    }))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct RuleTest {
    /// Dates such as `-7d`.
    date_range: Range,
    /// The property group of a rule.
    #[schema(value_type = Object)]
    filters: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RuleTestResult {
    exceptions: u64,
    issues: u64,
}

/// Counts the stored exceptions that a rule with these filters would match.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/rules/{kind}/test",
    operation_id = "testErrorRule", tag = "error_tracking",
    params(("team_id" = i64, Path), ("kind" = inline(super::rules::Kind), Path)),
    request_body = RuleTest,
    responses((status = 200, body = RuleTestResult), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn test_rule(
    State(context): State<Context>,
    Path((team, _kind)): Path<(TeamId, super::rules::Kind)>,
    headers: HeaderMap,
    body: Body<RuleTest>,
) -> Result<Json<RuleTestResult>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team;
    let query = read_body(body)?;
    // What cannot be saved cannot be tried either.
    let checked = Filter::read(&query.filters, &mut Budget::default());
    checked.map_err(|detail| ApiError::invalid("filters", detail))?;
    let exceptions = Exceptions {
        context: &context,
        team: team.id,
        span: Span::read(&team, &query.date_range)?,
        filters: &query.filters,
        without_tests: false,
    };
    let sql = "SELECT count(), count(DISTINCT {issue}) FROM events \
         WHERE event = '$exception' AND {filters}";
    let rows = exceptions.run(sql, json!({})).await?;
    let count = |place: usize| {
        let value = rows.first().and_then(|row| row.get(place));
        value.map_or(0, read_count)
    };
    Ok(Json(RuleTestResult {
        exceptions: count(0),
        issues: count(1),
    }))
}
