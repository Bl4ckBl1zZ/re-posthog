//! The API of subscriptions, with PostHog's paths and shapes. Slack is the address of an
//! incoming webhook here, as there is no Slack app that a project could be connected to.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_core::mail::is_address;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::alerts::given;
use crate::deliver::{self, MAX_INSIGHTS};
use crate::destinations::seal;
use crate::messages;
use crate::recurrence::{FREQUENCIES, Rule, WEEKDAYS};
use crate::schedule;
use crate::shared::{self, Input, Page, Params, QueryOf, Range, access, log_change, user_json};

const TAG: &str = "subscriptions";
const MAX_SUBSCRIPTIONS: i64 = 500;
const MAX_ADDRESSES: usize = 50;
const MAX_MESSAGE: usize = 1000;
const LOG: &str = "Subscription";

/// A row of `subscriptions`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Record {
    pub id: i64,
    pub team_id: i64,
    pub insight_id: Option<i64>,
    pub dashboard_id: Option<i64>,
    pub dashboard_export_insights: Vec<i64>,
    pub title: Option<String>,
    pub target_type: String,
    pub target_value: String,
    pub sealed_url: Option<String>,
    pub frequency: String,
    pub interval: i32,
    pub count: Option<i32>,
    pub byweekday: Option<Vec<String>>,
    pub bysetpos: Option<i32>,
    pub message: Option<String>,
    pub start_date: DateTime<Utc>,
    pub until_date: Option<DateTime<Utc>>,
    pub next_delivery_date: Option<DateTime<Utc>>,
    pub enabled: bool,
    pub deleted: bool,
    pub moved_note: Option<String>,
}

macro_rules! columns {
    () => {
        "id, team_id, insight_id, dashboard_id, dashboard_export_insights, title, target_type, \
         target_value, sealed_url, frequency, interval, count, byweekday, bysetpos, message, start_date, \
         until_date, next_delivery_date, enabled, deleted, moved_note"
    };
}
pub(crate) use columns;

impl Record {
    /// `zone` is that of the project.
    pub fn rule(&self, zone: &str) -> Rule<'_> {
        Rule {
            frequency: &self.frequency,
            interval: self.interval.unsigned_abs(),
            start: self.start_date,
            zone: schedule::zone(zone),
            until: self.until_date,
            count: self.count,
            weekdays: self.byweekday.as_deref().filter(|days| !days.is_empty()),
            position: self.bysetpos,
        }
    }

    /// Whether both send the same to the same.
    fn sends_like(&self, other: &Self) -> bool {
        self.target_type == other.target_type
            && self.target_value == other.target_value
            && self.sealed_url == other.sealed_url
            && self.insight_id == other.insight_id
            && self.dashboard_id == other.dashboard_id
            && self.dashboard_export_insights == other.dashboard_export_insights
            && self.message == other.message
    }
}

/// The addresses in a `target_value`.
pub fn addresses(text: &str) -> impl Iterator<Item = &str> {
    let addresses = text.split([',', ';', '\n']).map(str::trim);
    addresses.filter(|address| !address.is_empty())
}

/// A new subscription, or a change of one. What is absent stays as it is.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct SubscriptionInput {
    /// Id of the insight, or give a `dashboard`.
    insight: Option<i64>,
    dashboard: Option<i64>,
    /// Up to 6 insights of the dashboard. Without any, the first ones are sent.
    dashboard_export_insights: Option<Vec<i64>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    title: Option<Option<String>>,
    /// `email`, `slack` or `teams`.
    target_type: Option<String>,
    /// Addresses with commas between them, or the address of a webhook of Slack or Microsoft
    /// Teams. Of that, only the host is ever shown again.
    target_value: Option<String>,
    /// Text of the person who makes it, above the results.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    message: Option<Option<String>>,
    /// `daily`, `weekly`, `monthly` or `yearly`.
    frequency: Option<String>,
    interval: Option<i32>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<String>>)]
    byweekday: Option<Option<Vec<String>>>,
    /// With weekdays and `monthly`: 1 is the first of them in the month, -1 the last.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i32>)]
    bysetpos: Option<Option<i32>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i32>)]
    count: Option<Option<i32>>,
    /// The first date. The others are at the same time in the time zone of the project.
    start_date: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<DateTime<Utc>>)]
    until_date: Option<Option<DateTime<Utc>>>,
    enabled: Option<bool>,
    deleted: Option<bool>,
    /// Sends one now as well. If absent: for a new one, and when what is sent or where to
    /// was changed.
    send_test_now: Option<bool>,
}

/// A subscription, in the format of PostHog's API.
#[derive(Debug, Serialize, ToSchema)]
pub struct Subscription {
    id: i64,
    /// `insight` or `dashboard`.
    resource_type: &'static str,
    insight: Option<i64>,
    insight_short_id: Option<String>,
    dashboard: Option<i64>,
    resource_name: Option<String>,
    dashboard_export_insights: Vec<i64>,
    title: Option<String>,
    target_type: String,
    target_value: String,
    message: Option<String>,
    frequency: String,
    interval: i32,
    byweekday: Option<Vec<String>>,
    bysetpos: Option<i32>,
    count: Option<i32>,
    start_date: DateTime<Utc>,
    until_date: Option<DateTime<Utc>>,
    /// Null if there is no other one.
    next_delivery_date: Option<DateTime<Utc>>,
    /// Such as `sent every week on monday`.
    summary: String,
    enabled: bool,
    deleted: bool,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    integration_id: Option<i64>,
    /// Why a subscription that was moved from PostHog is off, and what to do.
    moved_note: Option<String>,
    /// `target_value` is the channel at PostHog, and nothing is sent until somebody enters the
    /// address of an incoming webhook for it.
    needs_address: bool,
}

#[derive(sqlx::FromRow)]
struct Shown {
    #[sqlx(flatten)]
    record: Record,
    created_at: DateTime<Utc>,
    created_by_user: Option<Value>,
    short_id: Option<String>,
    resource_name: Option<String>,
}

impl From<Shown> for Subscription {
    fn from(shown: Shown) -> Self {
        let record = shown.record;
        let needs_address = record.target_type != "email" && record.sealed_url.is_none();
        Self {
            summary: record.rule("").summary(),
            id: record.id,
            resource_type: match record.insight_id {
                Some(_) => "insight",
                None => "dashboard",
            },
            insight: record.insight_id,
            insight_short_id: shown.short_id,
            dashboard: record.dashboard_id,
            resource_name: shown.resource_name,
            dashboard_export_insights: record.dashboard_export_insights,
            title: record.title,
            target_type: record.target_type,
            target_value: record.target_value,
            message: record.message,
            frequency: record.frequency,
            interval: record.interval,
            byweekday: record.byweekday,
            bysetpos: record.bysetpos,
            count: record.count,
            start_date: record.start_date,
            until_date: record.until_date,
            next_delivery_date: record.next_delivery_date,
            enabled: record.enabled,
            deleted: record.deleted,
            created_by: shown.created_by_user,
            created_at: shown.created_at,
            integration_id: None,
            needs_address,
            moved_note: record.moved_note,
        }
    }
}

macro_rules! shown {
    ($end:literal) => {
        concat!(
            "SELECT s.*, ",
            user_json!("s.created_by"),
            " AS created_by_user, i.short_id, coalesce(
                 CASE WHEN i.id IS NOT NULL THEN coalesce(nullif(i.name, ''), 'Untitled insight') END,
                 CASE WHEN d.id IS NOT NULL THEN coalesce(nullif(d.name, ''), 'Untitled dashboard') END)
                 AS resource_name
             FROM subscriptions s LEFT JOIN insights i ON i.id = s.insight_id
                 LEFT JOIN dashboards d ON d.id = s.dashboard_id ",
            $end
        )
    };
}

async fn find(pool: &PgPool, team: TeamId, id: i64) -> Result<Subscription, ApiError> {
    const FIND: &str = shown!("WHERE s.team_id = $1 AND s.id = $2");
    let found: Option<Shown> = sqlx::query_as(FIND)
        .bind(team)
        .bind(id)
        .fetch_optional(pool)
        .await?;
    found.map(Into::into).ok_or(ApiError::NotFound)
}

async fn lock(db: &mut PgConnection, team: TeamId, id: i64) -> Result<Record, ApiError> {
    const FIND: &str = concat!(
        "SELECT ",
        columns!(),
        " FROM subscriptions WHERE id = $1 AND team_id = $2 FOR UPDATE"
    );
    let found = sqlx::query_as(FIND).bind(id).bind(team).fetch_optional(db);
    found.await?.ok_or(ApiError::NotFound)
}

/// Lays the input over a subscription and checks the result.
async fn apply(
    context: &Context,
    access: &TeamAccess,
    record: &mut Record,
    input: SubscriptionInput,
) -> Result<(), ApiError> {
    let choice = |attr: &str, value: &str, choices: &[&str]| match choices.contains(&value) {
        true => Ok(()),
        false => {
            let detail = format!("\"{value}\" is not a valid choice.");
            Err(ApiError::invalid(attr, detail))
        }
    };
    let source = (
        record.insight_id,
        record.dashboard_id,
        record.dashboard_export_insights.clone(),
    );
    if let Some(insight) = input.insight {
        record.insight_id = Some(insight);
        if input.dashboard.is_none() {
            record.dashboard_id = None;
            record.dashboard_export_insights = vec![];
        }
    }
    if let Some(dashboard) = input.dashboard {
        record.dashboard_id = Some(dashboard);
        if input.insight.is_none() {
            record.insight_id = None;
        }
    }
    if let Some(insights) = input.dashboard_export_insights {
        record.dashboard_export_insights = insights;
    }
    if let Some(title) = input.title {
        let title = title.map(|title| title.trim().to_owned());
        if title
            .as_ref()
            .is_some_and(|title| title.chars().count() > 100)
        {
            return Err(ApiError::invalid("title", "At most 100 characters."));
        }
        record.title = title;
    }
    if let Some(message) = input.message {
        let message = message.map(|message| message.trim().to_owned());
        let message = message.filter(|message| !message.is_empty());
        let length = message.as_ref().map_or(0, |text| text.chars().count());
        if length > MAX_MESSAGE {
            let detail = format!("At most {MAX_MESSAGE} characters.");
            return Err(ApiError::invalid("message", detail));
        }
        record.message = message;
    }
    target(context, record, input.target_type, input.target_value)?;

    if let Some(frequency) = input.frequency {
        choice("frequency", &frequency, &FREQUENCIES)?;
        record.frequency = frequency;
    }
    if let Some(interval) = input.interval {
        if !(1..=1000).contains(&interval) {
            return Err(ApiError::invalid("interval", "Must be between 1 and 1000."));
        }
        record.interval = interval;
    }
    if let Some(days) = input.byweekday {
        for day in days.iter().flatten() {
            choice("byweekday", day, &WEEKDAYS)?;
        }
        record.byweekday = days;
    }
    if let Some(position) = input.bysetpos {
        if position.is_some_and(|position| !(-5..=31).contains(&position)) {
            return Err(ApiError::invalid("bysetpos", "Must be between -5 and 31."));
        }
        record.bysetpos = position;
    }
    if let Some(count) = input.count {
        if count.is_some_and(|count| count < 1) {
            return Err(ApiError::invalid("count", "Must be 1 or more."));
        }
        record.count = count;
    }
    if let Some(start) = input.start_date {
        if !(2000..=2100).contains(&start.year()) {
            return Err(ApiError::invalid(
                "start_date",
                "The year must be 2000 to 2100.",
            ));
        }
        record.start_date = start;
    }
    if let Some(until) = input.until_date {
        record.until_date = until;
    }
    if let Some(enabled) = input.enabled {
        record.enabled = enabled;
    }
    if record.enabled && record.target_type != "email" && record.sealed_url.is_none() {
        let channel = &record.target_value;
        let detail = format!("Enter the address of an incoming webhook for {channel} first.");
        return Err(ApiError::invalid("target_value", detail));
    }
    if record.enabled {
        record.moved_note = None;
    }
    if let Some(deleted) = input.deleted {
        record.deleted = deleted;
    }
    let is_same = source.0 == record.insight_id
        && source.1 == record.dashboard_id
        && source.2 == record.dashboard_export_insights;
    if !is_same {
        check_source(context, access, record).await?;
    }
    Ok(())
}

fn target(
    context: &Context,
    record: &mut Record,
    kind: Option<String>,
    value: Option<String>,
) -> Result<(), ApiError> {
    let is_other = kind
        .as_ref()
        .is_some_and(|kind| *kind != record.target_type);
    if let Some(kind) = kind {
        if !matches!(kind.as_str(), "email" | "slack" | "teams") {
            let detail = "Must be email, slack or teams.";
            return Err(ApiError::invalid("target_type", detail));
        }
        record.target_type = kind;
    }
    let attr = "target_value";
    let value = match value.map(|value| value.trim().to_owned()) {
        // The host is all that anyone gets to see, so it means no change.
        Some(value) if !is_other && value == record.target_value => return Ok(()),
        Some(value) => value,
        None if is_other => return Err(ApiError::invalid(attr, "This field is required.")),
        None => return Ok(()),
    };
    if record.target_type != "email" {
        let (sealed, host) = seal(context, attr, &value)?;
        (record.sealed_url, record.target_value) = (Some(sealed), host);
        return Ok(());
    }
    let mut list: Vec<String> = vec![];
    for address in addresses(&value) {
        if !is_address(address) {
            let detail = format!("\"{address}\" is not an e-mail address.");
            return Err(ApiError::invalid(attr, detail));
        }
        if !list.iter().any(|other| other.eq_ignore_ascii_case(address)) {
            list.push(address.to_owned());
        }
    }
    if list.is_empty() || list.len() > MAX_ADDRESSES {
        let detail = format!("Give 1 to {MAX_ADDRESSES} e-mail addresses.");
        return Err(ApiError::invalid(attr, detail));
    }
    (record.sealed_url, record.target_value) = (None, list.join(","));
    Ok(())
}

async fn check_source(
    context: &Context,
    access: &TeamAccess,
    record: &Record,
) -> Result<(), ApiError> {
    let (pool, team) = (&context.postgres, &access.team);
    let dashboard = match (record.insight_id, record.dashboard_id) {
        (Some(insight), None) => {
            let found = shared::insight(pool, team, insight).await?;
            found.ok_or(ApiError::invalid("insight", "This insight does not exist."))?;
            if !record.dashboard_export_insights.is_empty() {
                let detail = "Only a dashboard has a choice of insights.";
                return Err(ApiError::invalid("dashboard_export_insights", detail));
            }
            return Ok(());
        }
        (None, Some(dashboard)) => dashboard,
        _ => {
            let detail = "Choose either an insight or a dashboard.";
            return Err(ApiError::invalid("insight", detail));
        }
    };
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM dashboards
         WHERE id = $1 AND team_id IN ($2, $3) AND deleted_at IS NULL)",
    )
    .bind(dashboard)
    .bind(team.id)
    .bind(team.project_id.0)
    .fetch_one(pool)
    .await?;
    if !exists {
        let detail = "This dashboard does not exist.";
        return Err(ApiError::invalid("dashboard", detail));
    }
    let mut chosen = record.dashboard_export_insights.clone();
    chosen.sort_unstable();
    chosen.dedup();
    let attr = "dashboard_export_insights";
    if chosen.len() > MAX_INSIGHTS {
        let detail = format!("At most {MAX_INSIGHTS} insights fit in a report.");
        return Err(ApiError::invalid(attr, detail));
    }
    let on_it: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM dashboard_tiles WHERE dashboard_id = $1 AND insight_id = ANY($2)",
    )
    .bind(dashboard)
    .bind(&chosen)
    .fetch_one(pool)
    .await?;
    if on_it != chosen.len() as i64 {
        return Err(ApiError::invalid(attr, "They must be on the dashboard."));
    }
    Ok(())
}

async fn store(db: &mut PgConnection, record: &Record) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE subscriptions SET insight_id = $2, dashboard_id = $3,
             dashboard_export_insights = $4, title = $5, target_type = $6, target_value = $7,
             sealed_url = $8, frequency = $9, interval = $10, count = $11, byweekday = $12,
             bysetpos = $13, start_date = $14, until_date = $15, next_delivery_date = $16,
             enabled = $17, deleted = $18, moved_note = $19, message = $20
         WHERE id = $1",
    )
    .bind(record.id)
    .bind(record.insight_id)
    .bind(record.dashboard_id)
    .bind(&record.dashboard_export_insights)
    .bind(&record.title)
    .bind(&record.target_type)
    .bind(&record.target_value)
    .bind(&record.sealed_url)
    .bind(&record.frequency)
    .bind(record.interval)
    .bind(record.count)
    .bind(&record.byweekday)
    .bind(record.bysetpos)
    .bind(record.start_date)
    .bind(record.until_date)
    .bind(record.next_delivery_date)
    .bind(record.enabled)
    .bind(record.deleted)
    .bind(&record.moved_note)
    .bind(&record.message)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    insight: Option<i64>,
    dashboard: Option<i64>,
    /// `email`, `slack` or `teams`.
    target_type: Option<String>,
    /// `insight` or `dashboard`.
    resource_type: Option<String>,
    search: Option<String>,
    /// UUID of the person who made it.
    created_by: Option<Uuid>,
    /// `title`, `next_delivery_date`, `created_by` or `created_at`, with `-` in front from the
    /// last to the first. If absent, the newest come first.
    order: Option<String>,
}

const ORDERS: [&str; 4] = ["title", "next_delivery_date", "created_by", "created_at"];

/// Those that are not deleted.
#[utoipa::path(get, path = "/api/projects/{project_id}/subscriptions/", tag = TAG,
    operation_id = "listSubscriptions", params(("project_id" = i64, Path), ListQuery),
    responses((status = 200, body = Page<Subscription>), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
) -> Result<Json<Page<Subscription>>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("subscription")).await?;
    let range = Range::new(query.limit, query.offset)?;
    let search = query.search.unwrap_or_default().trim().to_lowercase();
    let kind = query.target_type.unwrap_or_default();
    if search.contains('\0') || kind.contains('\0') {
        return Err(ApiError::invalid("search", "Must not contain NUL."));
    }
    let resource = query.resource_type.unwrap_or_default();
    if !matches!(resource.as_str(), "" | "insight" | "dashboard") {
        let detail = "Must be insight or dashboard.";
        return Err(ApiError::invalid("resource_type", detail));
    }
    let order = query.order.unwrap_or_default();
    if !order.is_empty() && !ORDERS.contains(&order.strip_prefix('-').unwrap_or(&order)) {
        let detail = format!("Must be one of {}.", ORDERS.join(", "));
        return Err(ApiError::invalid("order", detail));
    }
    macro_rules! matching {
        () => {
            "WHERE s.team_id = $1 AND NOT s.deleted
                 AND ($2::bigint IS NULL OR s.insight_id = $2)
                 AND ($3::bigint IS NULL OR s.dashboard_id = $3)
                 AND ($4 = '' OR s.target_type = $4)
                 AND ($5 = '' OR strpos(lower(concat_ws(' ', s.title, i.name, d.name)), $5) > 0)
                 AND ($6 = '' OR (s.insight_id IS NOT NULL) = ($6 = 'insight'))
                 AND ($7::uuid IS NULL
                     OR s.created_by = (SELECT id FROM users WHERE uuid = $7))"
        };
    }
    const COUNT: &str = concat!(
        "SELECT count(*) FROM subscriptions s LEFT JOIN insights i ON i.id = s.insight_id
             LEFT JOIN dashboards d ON d.id = s.dashboard_id ",
        matching!()
    );
    let count = sqlx::query_scalar(COUNT)
        .bind(access.team.id)
        .bind(query.insight)
        .bind(query.dashboard)
        .bind(&kind)
        .bind(&search)
        .bind(&resource)
        .bind(query.created_by)
        .fetch_one(&context.postgres)
        .await?;
    const LIST: &str = concat!(
        shown!(""),
        matching!(),
        // The name is what the list shows for it, and one that is off has no next date.
        " ORDER BY
              CASE $8 WHEN 'title' THEN lower(coalesce(nullif(s.title, ''), i.name, d.name))
                  WHEN 'created_by' THEN (SELECT lower(coalesce(nullif(u.name, ''), u.email))
                      FROM users u WHERE u.id = s.created_by) END NULLS LAST,
              CASE $8 WHEN '-title' THEN lower(coalesce(nullif(s.title, ''), i.name, d.name))
                  WHEN '-created_by' THEN (SELECT lower(coalesce(nullif(u.name, ''), u.email))
                      FROM users u WHERE u.id = s.created_by) END DESC NULLS LAST,
              CASE $8 WHEN 'next_delivery_date' THEN
                      CASE WHEN s.enabled THEN s.next_delivery_date END
                  WHEN 'created_at' THEN s.created_at END NULLS LAST,
              CASE $8 WHEN '-next_delivery_date' THEN
                  CASE WHEN s.enabled THEN s.next_delivery_date END END DESC NULLS LAST,
              s.created_at DESC, s.id DESC LIMIT $9 OFFSET $10"
    );
    let found: Vec<Shown> = sqlx::query_as(LIST)
        .bind(access.team.id)
        .bind(query.insight)
        .bind(query.dashboard)
        .bind(&kind)
        .bind(&search)
        .bind(&resource)
        .bind(query.created_by)
        .bind(&order)
        .bind(range.limit)
        .bind(range.offset)
        .fetch_all(&context.postgres)
        .await?;
    let results = found.into_iter().map(Into::into).collect();
    Ok(Json(range.page(&context, &uri, count, results)))
}

#[utoipa::path(post, path = "/api/projects/{project_id}/subscriptions/", tag = TAG,
    operation_id = "createSubscription", params(("project_id" = i64, Path)),
    request_body = SubscriptionInput,
    responses((status = 201, body = Subscription), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    headers: HeaderMap,
    Params(team): Params<i64>,
    Input(input): Input<SubscriptionInput>,
) -> Result<(StatusCode, Json<Subscription>), ApiError> {
    let access = access(&context, &headers, team, Scope::write("subscription")).await?;
    for (attr, is_missing) in [
        ("target_type", input.target_type.is_none()),
        ("target_value", input.target_value.is_none()),
        ("frequency", input.frequency.is_none()),
        ("start_date", input.start_date.is_none()),
    ] {
        if is_missing {
            return Err(ApiError::invalid(attr, "This field is required."));
        }
    }
    if input.insight.is_some() == input.dashboard.is_some() {
        let detail = "Choose either an insight or a dashboard.";
        return Err(ApiError::invalid("insight", detail));
    }
    let send_now = input.send_test_now.unwrap_or(true);
    let mut record = Record {
        id: 0,
        team_id: access.team.id.0,
        insight_id: None,
        dashboard_id: None,
        dashboard_export_insights: vec![],
        title: None,
        target_type: String::new(),
        target_value: String::new(),
        sealed_url: None,
        frequency: String::new(),
        interval: 1,
        count: None,
        byweekday: None,
        bysetpos: None,
        message: None,
        start_date: Utc::now(),
        until_date: None,
        next_delivery_date: None,
        enabled: true,
        deleted: false,
        moved_note: None,
    };
    apply(&context, &access, &mut record, input).await?;
    record.next_delivery_date = Some(next(&record, &access.team.timezone)?);
    if send_now {
        messages::check_tests(&context.postgres, access.team.id).await?;
    }
    let mut db = context.postgres.begin().await?;
    let count = "SELECT count(*) FROM subscriptions WHERE team_id = $1 AND NOT deleted";
    let count: i64 = sqlx::query_scalar(count)
        .bind(access.team.id)
        .fetch_one(&mut *db)
        .await?;
    if count >= MAX_SUBSCRIPTIONS {
        let detail = format!("A project has at most {MAX_SUBSCRIPTIONS} subscriptions.");
        return Err(ApiError::invalid("subscription", detail));
    }
    record.id = sqlx::query_scalar(
        "INSERT INTO subscriptions (team_id, insight_id, dashboard_id, target_type, target_value,
             sealed_url, frequency, start_date, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(access.team.id)
    .bind(record.insight_id)
    .bind(record.dashboard_id)
    .bind(&record.target_type)
    .bind(&record.target_value)
    .bind(&record.sealed_url)
    .bind(&record.frequency)
    .bind(record.start_date)
    .bind(access.user_id)
    .fetch_one(&mut *db)
    .await?;
    store(&mut db, &record).await?;
    if send_now && record.enabled {
        deliver::start(&mut db, &context, &record, "subscription_update").await?;
    }
    log(&mut db, &access, &record, "created").await?;
    db.commit().await?;
    let shown = find(&context.postgres, access.team.id, record.id).await?;
    Ok((StatusCode::CREATED, Json(shown)))
}

fn next(record: &Record, zone: &str) -> Result<DateTime<Utc>, ApiError> {
    let next = record.rule(zone).after(Utc::now());
    let detail = "With these settings, nothing would ever be sent.";
    next.ok_or(ApiError::invalid("start_date", detail))
}

async fn log(
    db: &mut PgConnection,
    access: &TeamAccess,
    record: &Record,
    action: &str,
) -> Result<(), ApiError> {
    let name = record.title.as_deref().unwrap_or_default();
    log_change(db, access, LOG, &record.id.to_string(), action, name).await
}

#[utoipa::path(get, path = "/api/projects/{project_id}/subscriptions/{id}/", tag = TAG,
    operation_id = "getSubscription", params(("project_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Subscription), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, i64)>,
) -> Result<Json<Subscription>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("subscription")).await?;
    Ok(Json(find(&context.postgres, access.team.id, id).await?))
}

/// To delete one, set `deleted`.
#[utoipa::path(patch, path = "/api/projects/{project_id}/subscriptions/{id}/", tag = TAG,
    operation_id = "updateSubscription", params(("project_id" = i64, Path), ("id" = i64, Path)),
    request_body = SubscriptionInput,
    responses((status = 200, body = Subscription), (status = 400, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn update(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, i64)>,
    Input(input): Input<SubscriptionInput>,
) -> Result<Json<Subscription>, ApiError> {
    let access = access(&context, &headers, team, Scope::write("subscription")).await?;
    let mut db = context.postgres.begin().await?;
    let mut record = lock(&mut db, access.team.id, id).await?;
    let before = record.clone();
    let send_now = input.send_test_now;
    apply(&context, &access, &mut record, input).await?;
    let is_on = record.enabled && !record.deleted;
    let was_on = before.enabled && !before.deleted;
    let schedule = |record: &Record| {
        (
            record.frequency.clone(),
            record.interval,
            record.count,
            record.byweekday.clone(),
            record.bysetpos,
            record.start_date,
            record.until_date,
        )
    };
    if schedule(&record) != schedule(&before) || (is_on && !was_on) {
        record.next_delivery_date = Some(next(&record, &access.team.timezone)?);
    }
    store(&mut db, &record).await?;
    let is_other = !record.sends_like(&before) || (is_on && !was_on);
    if is_on && send_now.unwrap_or(is_other) {
        messages::check_tests(&context.postgres, access.team.id).await?;
        deliver::start(&mut db, &context, &record, "subscription_update").await?;
    }
    let action = match record.deleted && !before.deleted {
        true => "deleted",
        false => "updated",
    };
    log(&mut db, &access, &record, action).await?;
    db.commit().await?;
    Ok(Json(find(&context.postgres, access.team.id, id).await?))
}

/// Sends a report now. The regular ones do not change.
#[utoipa::path(post, path = "/api/projects/{project_id}/subscriptions/{id}/test-delivery/",
    tag = TAG, operation_id = "testSubscription",
    params(("project_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 202), (status = 404, body = ErrorBody),
        (status = 409, description = "It is paused, or one is on its way", body = ErrorBody),
        (status = 429, body = ErrorBody)))]
pub async fn test_delivery(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, Scope::write("subscription")).await?;
    let mut db = context.postgres.begin().await?;
    let record = lock(&mut db, access.team.id, id).await?;
    if record.deleted {
        return Err(ApiError::NotFound);
    }
    if !record.enabled {
        let detail = "Subscription is disabled. Re-enable it before sending a test delivery.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let is_running: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM subscription_deliveries
         WHERE subscription_id = $1 AND status = 'starting'
             AND created_at > now() - interval '10 minutes')",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    if is_running {
        return Err(ApiError::Conflict("Delivery already in progress".into()));
    }
    messages::check_tests(&context.postgres, access.team.id).await?;
    deliver::start(&mut db, &context, &record, "manual").await?;
    db.commit().await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct SubscriptionDelivery {
    id: Uuid,
    subscription: i64,
    idempotency_key: String,
    /// `scheduled`, `manual` or `subscription_update`.
    trigger_type: String,
    scheduled_at: Option<DateTime<Utc>>,
    target_type: String,
    target_value: String,
    /// `starting`, `completed`, `failed` or `skipped`.
    status: String,
    /// Which insights were in it, without their results.
    #[schema(value_type = Object)]
    content_snapshot: Value,
    /// Each with `recipient`, `status` and `error`.
    #[schema(value_type = Vec<Object>)]
    recipient_results: Value,
    #[schema(value_type = Option<Object>)]
    error: Option<Value>,
    created_at: DateTime<Utc>,
    last_updated_at: DateTime<Utc>,
    finished_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeliveriesQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// `starting`, `completed`, `failed` or `skipped`.
    status: Option<String>,
}

/// What was sent, the latest first.
#[utoipa::path(get, path = "/api/projects/{project_id}/subscriptions/{id}/deliveries/",
    tag = TAG, operation_id = "listSubscriptionDeliveries",
    params(("project_id" = i64, Path), ("id" = i64, Path), DeliveriesQuery),
    responses((status = 200, body = Page<SubscriptionDelivery>),
        (status = 404, body = ErrorBody)))]
pub async fn deliveries(
    State(context): State<Context>,
    headers: HeaderMap,
    OriginalUri(uri): OriginalUri,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(query): QueryOf<DeliveriesQuery>,
) -> Result<Json<Page<SubscriptionDelivery>>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("subscription")).await?;
    let range = Range::new(query.limit, query.offset)?;
    let pool = &context.postgres;
    find(pool, access.team.id, id).await?;
    let status = query.status.unwrap_or_default();
    if !matches!(
        status.as_str(),
        "" | "starting" | "completed" | "failed" | "skipped"
    ) {
        let detail = "Must be starting, completed, failed or skipped.";
        return Err(ApiError::invalid("status", detail));
    }
    let count = "SELECT count(*) FROM subscription_deliveries
         WHERE subscription_id = $1 AND ($2 = '' OR status = $2)";
    let count = sqlx::query_scalar(count)
        .bind(id)
        .bind(&status)
        .fetch_one(pool)
        .await?;
    let results = sqlx::query_as(
        "SELECT d.id, d.subscription_id AS subscription, idempotency_key, trigger_type,
             scheduled_at, target_type, target_value, status, content_snapshot, error,
             created_at, last_updated_at, finished_at,
             coalesce((SELECT jsonb_agg(jsonb_build_object('recipient', m.recipient,
                     'status', CASE m.state WHEN 'sent' THEN 'success' ELSE m.state END,
                     'error', m.error) ORDER BY m.created_at, m.recipient)
                 FROM outgoing_messages m WHERE m.delivery_id = d.id), '[]') AS recipient_results
         FROM subscription_deliveries d
         WHERE subscription_id = $1 AND ($4 = '' OR status = $4)
         ORDER BY created_at DESC, id LIMIT $2 OFFSET $3",
    )
    .bind(id)
    .bind(range.limit)
    .bind(range.offset)
    .bind(&status)
    .fetch_all(pool)
    .await?;
    Ok(Json(range.page(&context, &uri, count, results)))
}
