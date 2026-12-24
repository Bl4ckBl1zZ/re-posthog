//! Saved queries.

use std::sync::atomic::AtomicUsize;

use app_core::activity::{self, Entry};
use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use app_migrate::convert::{Outcome, convert_insight};
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use rand::RngExt as _;
use rand::distr::Alphanumeric;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{
    Access, Body, HistoryQuery, Params, QueryOf, Window, access, add, contains, history, log,
};
use crate::results::{ALONE, Question, Refresh, answer, tile_filters};
use crate::versions::{keep, keep_first, sql_of};

const TAG: &str = "insights";
const READ: Scope = Scope::read("insight");
const WRITE: Scope = Scope::write("insight");
const SCOPE: &str = "Insight";

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list, create),
        routes!(get, update, delete),
        routes!(all_history),
        routes!(one_history),
        routes!(last_viewed),
        routes!(viewed),
    ] {
        router = add(router, endpoints);
    }
    router
}

/// An insight `i` as JSON, in PostHog's form.
macro_rules! insight_json {
    () => {
        concat!(
            "jsonb_build_object('id', i.id, 'short_id', i.short_id, 'name', i.name, ",
            "'derived_name', null, 'description', i.description, 'query', i.query, ",
            "'filters', '{}'::jsonb, 'favorited', i.favorited, 'saved', i.saved, ",
            "'deleted', i.deleted_at IS NOT NULL, 'tags', i.tags, 'order', null, ",
            "'created_at', i.created_at, 'updated_at', i.updated_at, ",
            "'last_modified_at', i.last_modified_at, 'created_by', ",
            crate::http::user_json!("i.created_by"),
            ", 'last_modified_by', ",
            crate::http::user_json!("i.last_modified_by"),
            ", 'last_viewed_at', (SELECT max(v.viewed_at) FROM insight_views v ",
            "WHERE v.insight_id = i.id), 'dashboard_tiles', (SELECT coalesce(jsonb_agg(",
            "jsonb_build_object('id', t.id, 'dashboard_id', t.dashboard_id) ORDER BY t.id), '[]') ",
            "FROM dashboard_tiles t JOIN dashboards d ON d.id = t.dashboard_id ",
            "WHERE t.team_id = i.team_id AND t.insight_id = i.id AND d.deleted_at IS NULL), ",
            "'import_loss', ",
            app_core::import_loss!("i"),
            ", 'is_sample', false, 'user_access_level', 'editor', ",
            "'effective_restriction_level', 21, 'effective_privilege_level', 37)"
        )
    };
}
pub(crate) use insight_json;

/// Adds what can be told from the rest.
pub fn complete(mut insight: Value) -> Value {
    let tiles = insight["dashboard_tiles"].as_array();
    let dashboards = tiles.map(|tiles| tiles.iter().map(|tile| tile["dashboard_id"].clone()));
    insight["dashboards"] = dashboards.map_or(json!([]), |ids| ids.collect::<Vec<_>>().into());
    insight
}

pub fn merge(insight: &mut Value, fields: Map<String, Value>) {
    if let Value::Object(insight) = insight {
        insight.extend(fields);
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// In the name, the description or the tags.
    search: Option<String>,
    /// `TRENDS`, `FUNNELS`, `RETENTION`, `PATHS`, `STICKINESS`, `LIFECYCLE`, `SQL` or
    /// `JSON` for all others.
    insight: Option<String>,
    short_id: Option<String>,
    /// Only insights that were saved.
    saved: Option<String>,
    /// Only favourites. `favourite` means the same.
    favorited: Option<String>,
    /// Only insights of the caller.
    user: Option<String>,
    /// Id of a user, or a JSON list of them.
    created_by: Option<String>,
    /// Ids of dashboards as a JSON list. The insight has to be on all of them.
    dashboards: Option<String>,
    /// Names of tags as a JSON list. One of them is enough.
    tags: Option<String>,
    /// Changed after this date.
    date_from: Option<String>,
    date_to: Option<String>,
    /// Without insights that were made only for an alert on logs.
    hide_log_alerts: Option<String>,
    /// A column, with `-` for the reverse order.
    order: Option<String>,
}

/// How the description of an insight begins that was made for an alert on logs. The alert itself says it too, but it
/// may be gone, and one that was moved from PostHog does not have it.
const FOR_LOG_ALERT: &str = "Made for an alert on logs.";

/// For parameters that are on by being there.
fn is_on(value: Option<&String>) -> bool {
    value.is_some_and(|value| !matches!(value.as_str(), "false" | "False" | "0"))
}

fn json_list<T: serde::de::DeserializeOwned>(
    text: Option<&String>,
    attr: &str,
) -> Result<Option<Vec<T>>, ApiError> {
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    let one = |_| serde_json::from_str(&format!("[{text}]"));
    let list: Vec<T> = serde_json::from_str(text)
        .or_else(one)
        .map_err(|_| ApiError::invalid(attr, "A JSON list is needed."))?;
    Ok((!list.is_empty()).then_some(list))
}

const ORDERS: [(&str, &str); 8] = [
    ("name", "lower(i.name)"),
    ("created_at", "i.created_at"),
    ("updated_at", "i.updated_at"),
    ("last_modified_at", "i.last_modified_at"),
    (
        "last_viewed_at",
        "(SELECT max(viewed_at) FROM insight_views v WHERE v.insight_id = i.id)",
    ),
    ("favorited", "i.favorited"),
    (
        "created_by",
        "(SELECT lower(name) FROM users WHERE id = i.created_by)",
    ),
    ("id", "i.id"),
];

pub fn order_by(
    order: Option<&str>,
    allowed: &[(&str, &'static str)],
    default: &str,
) -> Result<String, ApiError> {
    let order = order.filter(|order| !order.is_empty()).unwrap_or(default);
    let (name, direction) = match order.strip_prefix('-') {
        Some(name) => (name, "DESC NULLS LAST"),
        None => (order, "ASC NULLS LAST"),
    };
    let found = allowed.iter().find(|(allowed, _)| *allowed == name);
    let (_, column) =
        found.ok_or_else(|| ApiError::invalid("order", "Not a column to sort by."))?;
    Ok(format!("{column} {direction}"))
}

/// Lists insights, without their results.
#[utoipa::path(get, path = "/api/projects/{team_id}/insights/", operation_id = "listInsights",
    tag = TAG, params(("team_id" = i64, Path), ListQuery),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ListQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let window = Window::new(query.limit, query.offset)?;
    let order = order_by(query.order.as_deref(), &ORDERS, "-last_modified_at")?;
    let dashboards: Option<Vec<i64>> = json_list(query.dashboards.as_ref(), "dashboards")?;
    let mut created_by: Option<Vec<i64>> = json_list(query.created_by.as_ref(), "created_by")?;
    if is_on(query.user.as_ref()) {
        created_by = Some(access.user.iter().map(|user| user.0).collect());
    }
    let tags: Option<Vec<String>> = json_list(query.tags.as_ref(), "tags")?;
    let date = |text: &Option<String>, attr: &str| {
        let Some(text) = text
            .as_deref()
            .filter(|text| !text.is_empty() && *text != "all")
        else {
            return Ok(None);
        };
        since(text)
            .map(Some)
            .ok_or_else(|| ApiError::invalid(attr, "Not a date."))
    };
    let kind = query.insight.map(|kind| kind.to_uppercase());
    let kind = kind.filter(|kind| !kind.is_empty() && kind != "ALL TYPES");
    const KIND: &str = "CASE coalesce(i.query -> 'source' ->> 'kind', i.query ->> 'kind') \
        WHEN 'TrendsQuery' THEN 'TRENDS' WHEN 'FunnelsQuery' THEN 'FUNNELS' \
        WHEN 'RetentionQuery' THEN 'RETENTION' WHEN 'PathsQuery' THEN 'PATHS' \
        WHEN 'StickinessQuery' THEN 'STICKINESS' WHEN 'LifecycleQuery' THEN 'LIFECYCLE' \
        WHEN 'HogQLQuery' THEN 'SQL' ELSE 'JSON' END";
    let sql = format!(
        "SELECT {}, count(*) OVER () FROM insights i
         WHERE i.team_id = $1 AND i.deleted_at IS NULL
            AND (NOT $2 OR i.saved) AND (NOT $3 OR i.favorited)
            AND ($4::text IS NULL OR i.name ILIKE $4 OR i.description ILIKE $4
                OR EXISTS (SELECT FROM unnest(i.tags) tag WHERE tag ILIKE $4))
            AND ($5::text IS NULL OR i.short_id = $5)
            AND ($6::bigint[] IS NULL OR i.created_by = ANY($6))
            AND ($7::text[] IS NULL OR i.tags && $7)
            AND ($8::text IS NULL OR {KIND} = $8)
            AND ($9::timestamptz IS NULL OR i.last_modified_at >= $9)
            AND ($10::timestamptz IS NULL OR i.last_modified_at <= $10)
            AND ($11::bigint[] IS NULL OR NOT EXISTS (SELECT FROM unnest($11) wanted
                WHERE NOT EXISTS (SELECT FROM dashboard_tiles t
                    WHERE t.dashboard_id = wanted AND t.insight_id = i.id)))
            AND (NOT $14 OR NOT (starts_with(i.description, $15) OR EXISTS (SELECT FROM alerts a
                WHERE a.insight_id = i.id AND a.team_id = i.team_id AND a.config ? 'logs')))
         ORDER BY {order}, i.id DESC LIMIT $12 OFFSET $13",
        insight_json!()
    );
    let rows: Vec<(Value, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.owner)
        .bind(is_on(query.saved.as_ref()))
        .bind(is_on(query.favorited.as_ref()))
        .bind(
            query
                .search
                .filter(|text| !text.trim().is_empty())
                .map(|text| contains(&text)),
        )
        .bind(query.short_id)
        .bind(created_by)
        .bind(tags)
        .bind(kind)
        .bind(date(&query.date_from, "date_from")?)
        .bind(date(&query.date_to, "date_to")?)
        .bind(dashboards)
        .bind(window.limit)
        .bind(window.offset)
        .bind(is_on(query.hide_log_alerts.as_ref()))
        .bind(FOR_LOG_ALERT)
        .fetch_all(&context.postgres)
        .await?;
    let count = rows.first().map_or(window.offset, |(_, count)| *count);
    let results = rows
        .into_iter()
        .map(|(insight, _)| complete(insight))
        .collect();
    Ok(Json(window.page(&context, &uri, count, results)))
}

/// `-7d`, `2026-12-01`, or an instant.
fn since(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    if let Some(ago) = text.strip_prefix('-') {
        let split = ago.find(|c: char| !c.is_ascii_digit())?;
        let number: i64 = ago[..split].parse().ok()?;
        let days = match &ago[split..] {
            "h" => {
                return chrono::Utc::now().checked_sub_signed(chrono::Duration::try_hours(number)?);
            }
            "d" => 1,
            "w" => 7,
            "m" => 30,
            "q" => 91,
            "y" => 365,
            _ => return None,
        };
        let ago = chrono::Duration::try_days(number.checked_mul(days)?)?;
        return chrono::Utc::now().checked_sub_signed(ago);
    }
    if let Ok(date) = text.parse::<chrono::NaiveDate>() {
        return Some(date.and_hms_opt(0, 0, 0)?.and_utc());
    }
    text.parse().ok()
}

/// By its number or by its short id, which is in addresses.
pub async fn find(
    postgres: &PgPool,
    owner: TeamId,
    id: &str,
    deleted: bool,
) -> Result<Value, ApiError> {
    const FIND: &str = concat!(
        "SELECT ",
        insight_json!(),
        " FROM insights i WHERE i.team_id = $1 AND (i.short_id = $2 OR i.id = $3) ",
        "AND ($4 OR i.deleted_at IS NULL) ORDER BY i.short_id <> $2 LIMIT 1"
    );
    let found: Option<Value> = sqlx::query_scalar(FIND)
        .bind(owner)
        .bind(id)
        .bind(id.parse::<i64>().ok())
        .bind(deleted)
        .fetch_optional(postgres)
        .await?;
    found.map(complete).ok_or(ApiError::NotFound)
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct GetQuery {
    /// Without it, the last known result. `blocking` calculates an old one again,
    /// `force_blocking` every one.
    refresh: Option<String>,
    /// Use the filters of this dashboard and of the tile on it.
    from_dashboard: Option<i64>,
    /// JSON, laid over those of the insight.
    filters_override: Option<String>,
    variables_override: Option<String>,
}

fn json_object(text: Option<String>, attr: &str) -> Result<Option<Value>, ApiError> {
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    match serde_json::from_str(&text) {
        Ok(value @ Value::Object(_)) => Ok(Some(value)),
        _ => Err(ApiError::invalid(attr, "A JSON object is needed.")),
    }
}

/// One insight with its result. The id can be the short id.
#[utoipa::path(get, path = "/api/projects/{team_id}/insights/{id}/", operation_id = "getInsight",
    tag = TAG, params(("team_id" = i64, Path), ("id" = String, Path), GetQuery),
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, String)>,
    QueryOf(query): QueryOf<GetQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let mut insight = find(&context.postgres, access.owner, &id, false).await?;
    let mut filters = json_object(query.filters_override, "filters_override")?;
    let mut variables = json_object(query.variables_override, "variables_override")?;
    if let Some(dashboard) = query.from_dashboard {
        let found: Option<(Value, Value, Value)> = sqlx::query_as(
            "SELECT d.filters, d.variables, t.filters_overrides
             FROM dashboards d JOIN dashboard_tiles t ON t.dashboard_id = d.id
             WHERE d.team_id = $1 AND d.id = $2 AND d.deleted_at IS NULL AND t.insight_id = $3",
        )
        .bind(access.owner)
        .bind(dashboard)
        .bind(insight["id"].as_i64())
        .fetch_optional(&context.postgres)
        .await?;
        if let Some((of_dashboard, of_variables, of_tile)) = found {
            let base = filters.take().unwrap_or(of_dashboard);
            filters = tile_filters(&base, &of_tile);
            variables = variables.or(Some(of_variables));
        }
    }
    let question = Question {
        query: &insight["query"],
        filters,
        variables,
        user: access.user,
        room: &AtomicUsize::new(ALONE),
    };
    let refresh = Refresh::read(query.refresh.as_deref());
    let result = answer(&context, access.team.id, question, refresh).await?;
    merge(&mut insight, result);
    insight["timezone"] = access.team.timezone.clone().into();
    Ok(Json(insight))
}

/// A name for addresses.
pub fn short_id() -> String {
    let random = rand::rng().sample_iter(Alphanumeric).take(8);
    random.map(char::from).collect()
}

/// What a body says about an insight. `None`: not in it.
struct Change {
    name: Option<String>,
    description: Option<String>,
    query: Option<Value>,
    favorited: Option<bool>,
    saved: Option<bool>,
    deleted: Option<bool>,
    tags: Option<Vec<String>>,
    dashboards: Option<Vec<i64>>,
    /// Somebody has looked at what the copy from PostHog lost, and it is fine now.
    is_checked: bool,
}

impl Change {
    fn read(body: &Body) -> Result<Self, ApiError> {
        Ok(Self {
            name: body.text("name", 400)?,
            description: body.text("description", 10_000)?,
            query: query_of(body)?,
            favorited: body.flag("favorited")?,
            saved: body.flag("saved")?,
            deleted: body.flag("deleted")?,
            tags: body.tags()?,
            dashboards: body.ids("dashboards")?,
            is_checked: match body.0.get("import_loss") {
                None => false,
                Some(Value::Null) => true,
                Some(_) => return Err(ApiError::invalid("import_loss", "Must be null.")),
            },
        })
    }

    fn fields(&self) -> Vec<&'static str> {
        let fields = [
            ("name", self.name.is_some()),
            ("description", self.description.is_some()),
            ("query", self.query.is_some()),
            ("favorited", self.favorited.is_some()),
            ("saved", self.saved.is_some()),
            ("deleted", self.deleted.is_some()),
            ("tags", self.tags.is_some()),
            ("dashboards", self.dashboards.is_some()),
            ("import_loss", self.is_checked),
        ];
        fields
            .into_iter()
            .filter(|(_, is)| *is)
            .map(|(name, _)| name)
            .collect()
    }
}

/// The query of a body. Programs from before 2024 send `filters` instead.
fn query_of(body: &Body) -> Result<Option<Value>, ApiError> {
    let query = body.0.get("query").filter(|query| !query.is_null());
    let filters = body.0.get("filters");
    let filters = filters.filter(|f| f.as_object().is_some_and(|f| !f.is_empty()));
    if let Some(query) = query {
        if query["kind"].as_str().is_none_or(str::is_empty) {
            return Err(ApiError::invalid("query", "The query has no `kind`."));
        }
        return Ok(Some(query.clone()));
    }
    let Some(filters) = filters else {
        return Ok(None);
    };
    let converted = convert_insight(None, Some(filters));
    if converted.outcome == Outcome::Ready {
        return Ok(Some(converted.value));
    }
    let notes: Vec<_> = converted
        .notes
        .iter()
        .take(3)
        .map(|note| format!("{}: {}", note.path, note.message))
        .collect();
    let detail = format!("These filters cannot be read. {}", notes.join("; "));
    Err(ApiError::invalid("filters", detail))
}

/// Puts the insight on exactly these dashboards.
async fn place(
    connection: &mut PgConnection,
    owner: TeamId,
    insight: i64,
    dashboards: &[i64],
) -> Result<(), ApiError> {
    let known: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM dashboards WHERE team_id = $1 AND id = ANY($2)
            AND deleted_at IS NULL",
    )
    .bind(owner)
    .bind(dashboards)
    .fetch_one(&mut *connection)
    .await?;
    let mut unique = dashboards.to_vec();
    unique.sort_unstable();
    unique.dedup();
    if known != i64::try_from(unique.len()).unwrap_or(i64::MAX) {
        return Err(ApiError::invalid("dashboards", "Dashboard not found."));
    }
    // Tiles on deleted dashboards stay, as those can come back.
    sqlx::query(
        "DELETE FROM dashboard_tiles t USING dashboards d WHERE d.id = t.dashboard_id
            AND d.deleted_at IS NULL AND t.team_id = $1 AND t.insight_id = $2
            AND t.dashboard_id <> ALL($3)",
    )
    .bind(owner)
    .bind(insight)
    .bind(&unique)
    .execute(&mut *connection)
    .await?;
    sqlx::query(
        "INSERT INTO dashboard_tiles (team_id, dashboard_id, insight_id)
         SELECT $1, id, $2 FROM unnest($3::bigint[]) id
         ON CONFLICT (dashboard_id, insight_id) DO NOTHING",
    )
    .bind(owner)
    .bind(insight)
    .bind(&unique)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Adds an insight in the caller's transaction and gives its id and short id.
pub async fn insert(
    connection: &mut PgConnection,
    access: &Access,
    (name, description, tags): (&str, &str, &[String]),
    query: &Value,
) -> Result<(i64, String), ApiError> {
    let short_id = short_id();
    let id = sqlx::query_scalar(
        "INSERT INTO insights
            (team_id, short_id, name, description, query, tags, created_by, last_modified_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $7) RETURNING id",
    )
    .bind(access.owner)
    .bind(&short_id)
    .bind(name)
    .bind(description)
    .bind(query)
    .bind(tags)
    .bind(access.user)
    .fetch_one(connection)
    .await?;
    Ok((id, short_id))
}

/// A copy of an insight that lost something in the move from PostHog has lost it too.
pub async fn keep_loss(
    connection: &mut PgConnection,
    owner: TeamId,
    (from, to): (i64, i64),
) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE insights i SET imported_filters = f.imported_filters FROM insights f
         WHERE i.id = $3 AND f.id = $2 AND i.team_id = $1 AND f.team_id = $1
            AND f.imported_filters ? 'outcome'",
    )
    .bind(owner)
    .bind(from)
    .bind(to)
    .execute(connection)
    .await?;
    Ok(())
}

/// Saves a query.
#[utoipa::path(post, path = "/api/projects/{team_id}/insights/", operation_id = "createInsight",
    tag = TAG, params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let change = Change::read(&body)?;
    let query = change.query.as_ref();
    let query = query.ok_or_else(|| ApiError::invalid("query", "This field is required."))?;
    let mut transaction = context.postgres.begin().await?;
    let texts = (
        change.name.as_deref().unwrap_or_default().trim(),
        change.description.as_deref().unwrap_or_default(),
        change.tags.as_deref().unwrap_or_default(),
    );
    let (id, short_id) = insert(&mut transaction, &access, texts, query).await?;
    sqlx::query("UPDATE insights SET favorited = $2, saved = $3 WHERE id = $1")
        .bind(id)
        .bind(change.favorited.unwrap_or(false))
        .bind(change.saved.unwrap_or(true))
        .execute(&mut *transaction)
        .await?;
    // The id of the insight that this one is made from.
    if let Some(from) = body.0.get("copy_of").and_then(Value::as_i64) {
        keep_loss(&mut transaction, access.owner, (from, id)).await?;
    }
    if let Some(dashboards) = &change.dashboards {
        place(&mut transaction, access.owner, id, dashboards).await?;
    }
    if let Some(sql) = sql_of(query) {
        keep(&mut transaction, id, access.user, sql).await?;
    }
    log(
        &mut transaction,
        &access,
        (SCOPE, id),
        "created",
        texts.0,
        &[],
    )
    .await?;
    transaction.commit().await?;
    let insight = find(&context.postgres, access.owner, &short_id, true).await?;
    Ok((StatusCode::CREATED, Json(insight)))
}

/// What changed, for the history. Whoever can read that can read the insight as well, so it has
/// the values.
fn changes(before: &Value, change: &Change, fields: &[&str]) -> Vec<Value> {
    let mut after = before.clone();
    let mut set = |name: &str, value: Option<Value>| {
        if let Some(value) = value {
            after[name] = value;
        }
    };
    set(
        "name",
        change.name.as_deref().map(|name| name.trim().into()),
    );
    set(
        "description",
        change.description.as_deref().map(Value::from),
    );
    set("query", change.query.clone());
    set("favorited", change.favorited.map(Value::from));
    set("tags", change.tags.as_ref().map(|tags| json!(tags)));
    const KEPT: [&str; 5] = ["name", "description", "query", "favorited", "tags"];
    let mut all = activity::changes(before, &after, &KEPT);
    let others = fields.iter().filter(|field| !KEPT.contains(field));
    all.extend(others.map(|field| activity::only_name(field)));
    all
}

async fn change(
    context: &Context,
    access: &Access,
    id: &str,
    change: Change,
) -> Result<Value, ApiError> {
    let mut transaction = context.postgres.begin().await?;
    // Only one that is to come back may be a deleted one.
    let found: Option<(i64, String, bool, Value)> = sqlx::query_as(
        "SELECT id, name, deleted_at IS NOT NULL, jsonb_build_object('name', name,
            'description', description, 'query', query, 'favorited', favorited, 'tags', tags)
         FROM insights
         WHERE team_id = $1 AND (short_id = $2 OR id = $3) AND ($4 OR deleted_at IS NULL)
         ORDER BY short_id <> $2 LIMIT 1 FOR UPDATE",
    )
    .bind(access.owner)
    .bind(id)
    .bind(id.parse::<i64>().ok())
    .bind(change.deleted == Some(false))
    .fetch_optional(&mut *transaction)
    .await?;
    let (id, name, was_deleted, before) = found.ok_or(ApiError::NotFound)?;
    // A favourite is no change of the insight.
    let is_content = change.fields().iter().any(|field| *field != "favorited");
    if change.query.is_some() {
        keep_first(&mut transaction, id).await?;
    }
    sqlx::query(
        "UPDATE insights SET name = coalesce($2, name), description = coalesce($3, description),
            query = coalesce($4, query), favorited = coalesce($5, favorited),
            saved = coalesce($6, saved), tags = coalesce($7, tags),
            deleted_at = CASE $8 WHEN true THEN coalesce(deleted_at, now())
                WHEN false THEN NULL ELSE deleted_at END,
            last_modified_at = CASE WHEN $9 THEN now() ELSE last_modified_at END,
            last_modified_by = CASE WHEN $9 THEN $10 ELSE last_modified_by END,
            updated_at = now(),
            imported_filters = CASE WHEN $11 AND imported_filters ? 'outcome'
                THEN imported_filters || '{\"outcome\": \"checked\"}' ELSE imported_filters END
         WHERE id = $1",
    )
    .bind(id)
    .bind(change.name.as_deref().map(str::trim))
    .bind(&change.description)
    .bind(&change.query)
    .bind(change.favorited)
    .bind(change.saved)
    .bind(&change.tags)
    .bind(change.deleted)
    .bind(is_content)
    .bind(access.user)
    .bind(change.is_checked)
    .execute(&mut *transaction)
    .await?;
    if let Some(dashboards) = &change.dashboards {
        place(&mut transaction, access.owner, id, dashboards).await?;
    }
    if let Some(sql) = change.query.as_ref().and_then(sql_of) {
        keep(&mut transaction, id, access.user, sql).await?;
    }
    let action = match (was_deleted, change.deleted) {
        (false, Some(true)) => "deleted",
        (true, Some(false)) => "restored",
        _ => "updated",
    };
    let name = change.name.as_deref().unwrap_or(&name);
    let fields = change.fields();
    if !fields.is_empty() {
        let entry = Entry {
            organization: access.team.organization_id,
            team: Some(access.owner),
            user: access.user,
            scope: SCOPE,
            item: &id.to_string(),
            action,
            detail: json!({"name": name, "changes": changes(&before, &change, &fields)}),
        };
        activity::record(&mut transaction, entry).await?;
    }
    transaction.commit().await?;
    find(&context.postgres, access.owner, &id.to_string(), true).await
}

/// Changes the fields that are in the body.
#[utoipa::path(patch, path = "/api/projects/{team_id}/insights/{id}/",
    operation_id = "updateInsight", tag = TAG,
    params(("team_id" = i64, Path), ("id" = String, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, String)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let insight = change(&context, &access, &id, Change::read(&body)?).await?;
    Ok(Json(insight))
}

/// The same as changing `deleted` to true, so it can be undone.
#[utoipa::path(delete, path = "/api/projects/{team_id}/insights/{id}/",
    operation_id = "deleteInsight", tag = TAG,
    params(("team_id" = i64, Path), ("id" = String, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, String)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let body = Body(Map::from_iter([("deleted".to_owned(), true.into())]));
    change(&context, &access, &id, Change::read(&body)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Who changed which insight.
#[utoipa::path(get, path = "/api/projects/{team_id}/insights/activity/",
    operation_id = "listInsightActivity", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object)))]
async fn all_history(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<HistoryQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let page = history(&context.postgres, &access, SCOPE, None, &query).await?;
    Ok(Json(page))
}

/// Who changed this insight.
#[utoipa::path(get, path = "/api/projects/{team_id}/insights/{id}/activity/",
    operation_id = "getInsightActivity", tag = TAG,
    params(("team_id" = i64, Path), ("id" = String, Path)),
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn one_history(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, String)>,
    QueryOf(query): QueryOf<HistoryQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let insight = find(&context.postgres, access.owner, &id, true).await?;
    let id = insight["id"].as_i64();
    let page = history(&context.postgres, &access, SCOPE, id, &query).await?;
    Ok(Json(page))
}

/// The insights that the caller has opened last.
pub async fn recent(
    postgres: &PgPool,
    access: &Access,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    const FIND: &str = concat!(
        "SELECT ",
        insight_json!(),
        " || jsonb_build_object('last_viewed_at', seen.viewed_at) FROM insight_views seen ",
        "JOIN insights i ON i.id = seen.insight_id WHERE seen.user_id = $1 AND i.team_id = $2 ",
        "AND i.deleted_at IS NULL ORDER BY seen.viewed_at DESC LIMIT $3"
    );
    let rows: Vec<Value> = sqlx::query_scalar(FIND)
        .bind(access.user)
        .bind(access.owner)
        .bind(limit)
        .fetch_all(postgres)
        .await?;
    Ok(rows.into_iter().map(complete).collect())
}

/// The insights that the caller has opened last.
#[utoipa::path(get, path = "/api/projects/{team_id}/insights/my_last_viewed/",
    operation_id = "listMyLastViewedInsights", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object)))]
async fn last_viewed(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    Ok(Json(recent(&context.postgres, &access, 5).await?.into()))
}

/// Remembers that the caller has opened these insights: `insight_ids`.
#[utoipa::path(post, path = "/api/projects/{team_id}/insights/viewed/",
    operation_id = "markInsightsViewed", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object, responses((status = 201)))]
async fn viewed(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let ids = body.ids("insight_ids")?;
    let ids = ids.ok_or_else(|| ApiError::invalid("insight_ids", "This field is required."))?;
    if let Some(user) = access.user {
        sqlx::query(
            "INSERT INTO insight_views (insight_id, user_id)
             SELECT id, $1 FROM insights WHERE team_id = $2 AND id = ANY($3)
             ON CONFLICT (insight_id, user_id) DO UPDATE SET viewed_at = now()",
        )
        .bind(user)
        .bind(access.owner)
        .bind(ids)
        .execute(&context.postgres)
        .await?;
    }
    Ok(StatusCode::CREATED)
}
