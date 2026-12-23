//! Links that show a dashboard or an insight to people without an account.
//!
//! Links to recordings are in `app_replay`. Here they are only told apart and unlocked.

use std::net::IpAddr;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use app_core::auth::Scope;
use app_core::clickhouse::turn;
use app_core::client::ClientAddress;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::password::Hasher;
use app_core::sharing::{is_open, pass};
use app_core::teams::check_public_links;
use axum::Json;
use axum::extract::rejection::BytesRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use bytes::Bytes;
use chrono::{DateTime, Utc};
use moka::future::Cache;
use rand::RngExt as _;
use rand::distr::Alphanumeric;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use tokio::sync::Semaphore;
use utoipa_axum::router::OpenApiRouter;

use crate::http::{Access, Body, Params, access, log, user_json};
use crate::results::{ALONE, Question, Refresh, answer, tile_filters};
use crate::{dashboards, insights, looks};

const READ: Scope = Scope::read("sharing_configuration");
const WRITE: Scope = Scope::write("sharing_configuration");
/// Wrong passwords for a link from one address, and from all together. The second is
/// high, since whoever reaches it locks out everybody.
const MAX_WRONG: u32 = 10;
const MAX_WRONG_TOGETHER: u32 = 1000;

/// Pages of links that are put together at the same time. Each can have large results, and
/// strangers can ask for as many as they like.
static PAGES: Semaphore = Semaphore::const_new(2);
/// The same for single tiles. They have no time limit here, since each may wait for its query.
static TILES: Semaphore = Semaphore::const_new(4);
static HASHER: LazyLock<Hasher> = LazyLock::new(|| Hasher::new(2));
type Tries = Cache<(String, Option<IpAddr>), Arc<AtomicU32>>;
/// Wrong passwords in the last minutes, by link and address. Without an address: all.
static WRONG: LazyLock<Tries> = LazyLock::new(|| {
    Cache::builder()
        .max_capacity(100_000)
        .time_to_live(Duration::from_secs(300))
        .build()
});

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Dashboard,
    Insight,
}

impl Kind {
    fn column(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard_id",
            Self::Insight => "insight_id",
        }
    }

    fn scope(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::Insight => "Insight",
        }
    }
}

/// The endpoints that manage links are the same for both kinds.
pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for (kind, name) in [(Kind::Dashboard, "dashboards"), (Kind::Insight, "insights")] {
        for parent in ["projects", "environments"] {
            let base = format!("/api/{parent}/{{team_id}}/{name}/{{id}}/sharing");
            let settings = || {
                get(move |s, p, h| show(kind, s, p, h))
                    .patch(move |s, p, h, b| change(kind, s, p, h, b))
            };
            let renew = || post(move |s, p, h| renew(kind, s, p, h));
            let add = || post(move |s, p, h, b| add_password(kind, s, p, h, b));
            let remove = || delete(move |s, p, h| remove_password(kind, s, p, h));
            for end in ["", "/"] {
                router = router
                    .route(&format!("{base}{end}"), settings())
                    .route(&format!("{base}/refresh{end}"), renew())
                    .route(&format!("{base}/passwords{end}"), add())
                    .route(&format!("{base}/passwords/{{password}}{end}"), remove());
            }
        }
    }
    router
        .route("/api/shared/{token}/", get(open))
        .route(
            "/api/shared/{token}/unlock/",
            post(unlock).layer(DefaultBodyLimit::max(8 * 1024)),
        )
        .route("/api/shared/{token}/tiles/{tile}/", get(tile))
}

/// Checks that the object is there, and gives its number.
async fn target(
    context: &Context,
    access: &Access,
    kind: Kind,
    id: &str,
) -> Result<(i64, String), ApiError> {
    let sql = match kind {
        Kind::Dashboard => {
            "SELECT id, name FROM dashboards
             WHERE team_id = $1 AND id::text = $2 AND deleted_at IS NULL"
        }
        Kind::Insight => {
            "SELECT id, name FROM insights WHERE team_id = $1 AND deleted_at IS NULL
                AND (short_id = $2 OR id::text = $2) ORDER BY short_id <> $2 LIMIT 1"
        }
    };
    let found = sqlx::query_as(sql).bind(access.owner).bind(id);
    let found = found.fetch_optional(&context.postgres).await?;
    found.ok_or(ApiError::NotFound)
}

/// What the link of an object is now. Without one it is off and has no token.
async fn state(postgres: &PgPool, owner: TeamId, kind: Kind, id: i64) -> Result<Value, ApiError> {
    let sql = format!(
        "SELECT jsonb_build_object('created_at', l.created_at, 'enabled', l.enabled
                AND l.team_id IN (SELECT id FROM public_teams),
            'access_token', l.token, 'settings', l.settings,
            'password_required', l.needs_password, 'share_passwords',
            (SELECT coalesce(jsonb_agg(jsonb_build_object('id', p.id, 'note', p.note,
                'created_at', p.created_at, 'is_active', true, 'created_by', {}) ORDER BY p.id),
                '[]') FROM shared_link_passwords p WHERE p.token = l.token))
         FROM shared_links l WHERE l.team_id = $1 AND l.{} = $2
            AND (l.expires_at IS NULL OR l.expires_at > now())
         ORDER BY l.expires_at IS NOT NULL, l.created_at DESC LIMIT 1",
        user_json!("p.created_by"),
        kind.column()
    );
    let found: Option<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(owner)
        .bind(id)
        .fetch_optional(postgres)
        .await?;
    Ok(found.unwrap_or_else(|| {
        json!({"created_at": null, "enabled": false, "access_token": null, "settings": {},
            "password_required": false, "share_passwords": []})
    }))
}

fn new_token() -> String {
    let random = rand::rng().sample_iter(Alphanumeric).take(30);
    random.map(char::from).collect()
}

async fn add_link(
    connection: &mut PgConnection,
    access: &Access,
    (kind, id): (Kind, i64),
    enabled: bool,
    settings: &Value,
) -> Result<String, ApiError> {
    let token = new_token();
    // As protected as those from before, also one whose time is over.
    let sql = format!(
        "INSERT INTO shared_links
            (token, team_id, {0}, enabled, settings, created_by, needs_password)
         VALUES ($1, $2, $3, $4, $5, $6, EXISTS (SELECT FROM shared_links
            WHERE team_id = $2 AND {0} = $3 AND needs_password))",
        kind.column()
    );
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(&token)
        .bind(access.owner)
        .bind(id)
        .bind(enabled)
        .bind(settings)
        .bind(access.user)
        .execute(connection)
        .await?;
    Ok(token)
}

type Of = (i64, String);
type OfPassword = (i64, String, i64);

async fn show(
    kind: Kind,
    State(context): State<Context>,
    Params((team, id)): Params<Of>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let (id, _) = target(&context, &access, kind, &id).await?;
    Ok(Json(
        state(&context.postgres, access.owner, kind, id).await?,
    ))
}

/// `enabled`, `settings` and `password_required`. The last one is the only way to open a
/// protected link to everybody who has it.
async fn change(
    kind: Kind,
    State(context): State<Context>,
    Params((team, id)): Params<Of>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let (id, name) = target(&context, &access, kind, &id).await?;
    let (enabled, settings) = (body.flag("enabled")?, body.object("settings")?);
    let protected = body.flag("password_required")?;
    if settings
        .as_ref()
        .is_some_and(|settings| settings.to_string().len() > 10_000)
    {
        return Err(ApiError::invalid("settings", "Too large."));
    }
    if enabled == Some(true) {
        check_public_links(&context.postgres, access.owner).await?;
    }
    let now = state(&context.postgres, access.owner, kind, id).await?;
    let mut transaction = context.postgres.begin().await?;
    let token = match now["access_token"].as_str() {
        Some(token) => {
            // Off means that every address of it is off, also older ones.
            let sql = format!(
                "UPDATE shared_links SET enabled = coalesce($4, enabled),
                    settings = CASE WHEN token = $3 THEN coalesce($5, settings) ELSE settings END
                 WHERE team_id = $1 AND {} = $2 AND (token = $3 OR $4 IS FALSE)",
                kind.column()
            );
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(access.owner)
                .bind(id)
                .bind(token)
                .bind(enabled)
                .bind(settings)
                .execute(&mut *transaction)
                .await?;
            token.to_owned()
        }
        None => {
            let settings = settings.unwrap_or(json!({}));
            let enabled = enabled.unwrap_or(false);
            add_link(&mut transaction, &access, (kind, id), enabled, &settings).await?
        }
    };
    if let Some(protected) = protected {
        // On is for every address of it, as off is for `enabled`.
        let sql = format!(
            "UPDATE shared_links SET needs_password = $4
             WHERE team_id = $1 AND {} = $2 AND (token = $3 OR $4)",
            kind.column()
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(access.owner)
            .bind(id)
            .bind(token)
            .bind(protected)
            .execute(&mut *transaction)
            .await?;
    }
    if enabled.is_some() || protected.is_some() {
        log(
            &mut transaction,
            &access,
            (kind.scope(), id),
            "updated",
            &name,
            &["sharing"],
        )
        .await?;
    }
    transaction.commit().await?;
    Ok(Json(
        state(&context.postgres, access.owner, kind, id).await?,
    ))
}

/// A new address. The old one stops working at once.
async fn renew(
    kind: Kind,
    State(context): State<Context>,
    Params((team, id)): Params<Of>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let (id, name) = target(&context, &access, kind, &id).await?;
    let now = state(&context.postgres, access.owner, kind, id).await?;
    let old = now["access_token"].as_str().ok_or(ApiError::NotFound)?;
    let mut transaction = context.postgres.begin().await?;
    // Nobody changes its passwords while they move.
    sqlx::query("SELECT FROM shared_links WHERE token = $1 FOR UPDATE")
        .bind(old)
        .execute(&mut *transaction)
        .await?;
    let enabled = now["enabled"] == true;
    let place = (kind, id);
    let token = add_link(&mut transaction, &access, place, enabled, &now["settings"]).await?;
    sqlx::query("UPDATE shared_link_passwords SET token = $2 WHERE token = $1")
        .bind(old)
        .bind(token)
        .execute(&mut *transaction)
        .await?;
    sqlx::query("DELETE FROM shared_links WHERE token = $1")
        .bind(old)
        .execute(&mut *transaction)
        .await?;
    log(
        &mut transaction,
        &access,
        (kind.scope(), id),
        "updated",
        &name,
        &["sharing"],
    )
    .await?;
    transaction.commit().await?;
    Ok(Json(
        state(&context.postgres, access.owner, kind, id).await?,
    ))
}

/// Adds a password: `raw_password`, or a random one, and a `note`. The answer is the only
/// place that shows it.
async fn add_password(
    kind: Kind,
    State(context): State<Context>,
    Params((team, id)): Params<Of>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let (id, name) = target(&context, &access, kind, &id).await?;
    let password = body
        .text("raw_password", 200)?
        .filter(|text| !text.is_empty());
    if password
        .as_ref()
        .is_some_and(|text| text.chars().count() < 8)
    {
        return Err(ApiError::invalid(
            "raw_password",
            "Use at least 8 characters.",
        ));
    }
    let password = password.unwrap_or_else(|| new_token().chars().take(16).collect());
    let note = body.text("note", 100)?.unwrap_or_default();
    let hash = HASHER.hash(password.clone()).await?;
    let now = state(&context.postgres, access.owner, kind, id).await?;
    let mut transaction = context.postgres.begin().await?;
    let token = match now["access_token"].as_str() {
        Some(token) => token.to_owned(),
        None => add_link(&mut transaction, &access, (kind, id), false, &json!({})).await?,
    };
    sqlx::query("UPDATE shared_links SET needs_password = true WHERE token = $1")
        .bind(&token)
        .execute(&mut *transaction)
        .await?;
    let (number, created_at): (i64, DateTime<Utc>) = sqlx::query_as(
        "INSERT INTO shared_link_passwords (token, password_hash, note, created_by)
         VALUES ($1, $2, $3, $4) RETURNING id, created_at",
    )
    .bind(token)
    .bind(hash)
    .bind(&note)
    .bind(access.user)
    .fetch_one(&mut *transaction)
    .await?;
    log(
        &mut transaction,
        &access,
        (kind.scope(), id),
        "updated",
        &name,
        &["sharing"],
    )
    .await?;
    transaction.commit().await?;
    let answer =
        json!({"id": number, "password": password, "note": note, "created_at": created_at});
    Ok((StatusCode::CREATED, Json(answer)))
}

/// Without its last one the link lets in nobody: what was protected must not become open.
async fn remove_password(
    kind: Kind,
    State(context): State<Context>,
    Params((team, id, password)): Params<OfPassword>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let (id, name) = target(&context, &access, kind, &id).await?;
    let mut transaction = context.postgres.begin().await?;
    let sql = format!(
        "DELETE FROM shared_link_passwords p USING shared_links l
         WHERE l.token = p.token AND l.team_id = $1 AND l.{} = $2 AND p.id = $3",
        kind.column()
    );
    let done = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(access.owner)
        .bind(id)
        .bind(password)
        .execute(&mut *transaction)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    log(
        &mut transaction,
        &access,
        (kind.scope(), id),
        "updated",
        &name,
        &["sharing"],
    )
    .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A link that somebody has opened.
#[derive(sqlx::FromRow)]
struct Link {
    team_id: TeamId,
    dashboard_id: Option<i64>,
    insight_id: Option<i64>,
    is_recording: bool,
    settings: Value,
    needs_password: bool,
    passwords: Vec<i64>,
}

impl Link {
    fn is_open(&self, context: &Context, token: &str, headers: &HeaderMap) -> bool {
        let Self {
            needs_password,
            passwords,
            ..
        } = self;
        is_open(&context.secrets, token, *needs_password, passwords, headers)
    }
}

async fn link(context: &Context, token: &str) -> Result<Link, ApiError> {
    let found = sqlx::query_as(
        "SELECT team_id, dashboard_id, insight_id, settings, needs_password,
            recording_session_id IS NOT NULL AS is_recording,
            ARRAY(SELECT id FROM shared_link_passwords p WHERE p.token = l.token) AS passwords
         FROM shared_links l WHERE token = $1 AND enabled
            AND (expires_at IS NULL OR expires_at > now())
            AND num_nonnulls(dashboard_id, insight_id, recording_session_id) = 1
            AND team_id IN (SELECT id FROM public_teams)",
    );
    let found = found.bind(token).fetch_optional(&context.postgres).await?;
    found.ok_or(ApiError::NotFound)
}

/// The query as far as the page needs it to draw the result. Filters often have names and
/// addresses of people or customers, and SQL tells how the data is built.
fn public_query(query: &Value) -> Value {
    const HIDDEN: [&str; 10] = [
        "properties",
        "fixedProperties",
        "filters",
        "variables",
        "values",
        "where",
        "having",
        "modifiers",
        "pathsHogQLExpression",
        "math_hogql",
    ];
    match query {
        Value::Array(items) => items.iter().map(public_query).collect(),
        Value::Object(map) => {
            let shown = map
                .iter()
                .filter(|(key, _)| !HIDDEN.contains(&key.as_str()));
            let shown = shown.map(|(key, value)| match value {
                // `query` of a SQL query is its text.
                Value::String(_) if key == "query" => (key.clone(), Value::from("")),
                value => (key.clone(), public_query(value)),
            });
            Value::Object(shown.collect())
        }
        other => other.clone(),
    }
}

/// PostHog's results repeat the filters of each series. Rows of SQL stay as they are.
fn public_result(result: &mut Value) {
    let Value::Array(items) = result else { return };
    for item in items {
        if let Value::Object(map) = item {
            for key in ["action", "filter", "persons", "persons_urls"] {
                map.remove(key);
            }
        } else {
            // Steps of a funnel, by breakdown.
            public_result(item);
        }
    }
}

/// Only what is needed to draw it: no people, no addresses, no filters.
/// `filters` are those of the dashboard with those of the tile.
fn public_insight(insight: &Value, filters: Option<&Value>) -> Value {
    let shown = [
        "id",
        "short_id",
        "name",
        "description",
        "result",
        "columns",
        "types",
        "hasMore",
        "last_refresh",
        "is_cached",
        "query_error",
    ];
    let fields = shown
        .iter()
        .filter_map(|key| Some(((*key).to_owned(), insight.get(*key)?.clone())));
    let mut shown = fields.collect::<Map<_, _>>();
    // Only that something is lost: what it is can name properties.
    let is_partial = !insight["import_loss"].is_null();
    shown.insert("import_loss".into(), is_partial.then(|| json!([])).into());
    public_answer(&insight["query"], &mut shown);
    let mut query = insight["query"].clone();
    // Filters that change how the result is drawn, which the page does not know.
    let source = match query["source"].is_object() {
        true => &mut query["source"],
        false => &mut query,
    };
    for (from, to) in [
        ("interval", "interval"),
        ("compareFilter", "compareFilter"),
        ("breakdown_filter", "breakdownFilter"),
    ] {
        let value = filters.and_then(|filters| filters.get(from));
        if let Some(value) = value.filter(|_| source["kind"] != "HogQLQuery") {
            source[to] = value.clone();
        }
    }
    shown.insert("query".into(), public_query(&query));
    Value::Object(shown)
}

/// Cleans the fields of a result. An error can quote the query.
fn public_answer(query: &Value, answer: &mut Map<String, Value>) {
    let is_sql = query["source"]["kind"] == "HogQLQuery" || query["kind"] == "HogQLQuery";
    if let Some(result) = answer.get_mut("result").filter(|_| !is_sql) {
        public_result(result);
    }
    if let Some(error) = answer
        .get_mut("query_error")
        .filter(|error| !error.is_null())
    {
        *error = json!({"code": "error", "detail": "This insight cannot be calculated now."});
    }
}

/// What the link shows, with the last known results. The page asks for new ones by tile.
async fn open(
    State(context): State<Context>,
    Params(token): Params<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let link = link(&context, &token).await?;
    if !link.is_open(&context, &token, &headers) {
        // Closed: no password opens it, so the page does not ask for one.
        let closed = link.passwords.is_empty();
        return Ok(Json(json!({"password_required": true, "closed": closed})));
    }
    let _turn = turn(&PAGES).await?;
    let team = context
        .teams
        .by_id(link.team_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let mut shown = json!({"password_required": false, "settings": link.settings,
        "timezone": team.timezone, "week_starts_monday": team.week_starts_monday});
    // Only the colours: the name of a theme can be that of a customer.
    let themes = looks::themes(&context.postgres, team.project_id).await?;
    let themes = themes
        .iter()
        .map(|theme| json!({"id": theme["id"], "colors": theme["colors"]}));
    shown["themes"] = themes.collect();
    shown["default_data_theme"] = team.settings["default_data_theme"].clone();
    if let Some(id) = link.dashboard_id {
        let mut dashboard = dashboards::find(&context.postgres, link.team_id, id).await?;
        dashboards::add_results(&context, link.team_id, &mut dashboard, Refresh::Stored).await?;
        let tiles = dashboard["tiles"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|tile| {
                json!({"id": tile["id"], "layouts": tile["layouts"], "color": tile["color"],
                "show_description": tile["show_description"], "text": tile["text"],
                "button_tile": tile["button_tile"], "group_key": tile["group_key"],
                "transparent_background": tile["transparent_background"], "badge": tile["badge"],
                // Its settings can have filters and ids.
                "widget": tile["widget"].is_object().then(|| json!({
                    "widget_type": tile["widget"]["widget_type"], "name": tile["widget"]["name"],
                    "description": tile["widget"]["description"]})),
                "insight": if tile["insight"].is_object() {
                    let filters = tile_filters(&dashboard["filters"], &tile["filters_overrides"]);
                    public_insight(&tile["insight"], filters.as_ref())
                } else {
                    Value::Null
                }})
            });
        let tiles: Vec<_> = tiles.collect();
        shown["dashboard"] = json!({"id": id, "name": dashboard["name"],
            "description": dashboard["description"],
            "customization": dashboard["customization"],
            "breakdown_colors": dashboard["breakdown_colors"],
            "data_color_theme_id": dashboard["data_color_theme_id"],
            "tiles": tiles});
    } else if let Some(id) = link.insight_id {
        let id = id.to_string();
        let mut insight = insights::find(&context.postgres, link.team_id, &id, false).await?;
        let question = Question {
            query: &insight["query"],
            filters: None,
            variables: None,
            user: None,
            room: &AtomicUsize::new(ALONE),
        };
        let result = answer(&context, link.team_id, question, Refresh::Stored).await?;
        insights::merge(&mut insight, result);
        shown["insight"] = public_insight(&insight, None);
    } else if link.is_recording {
        // The page gets it from `/api/shared_recordings/`.
        shown["recording"] = json!(true);
    }
    Ok(Json(shown))
}

/// The current result of one tile. For a link to an insight the tile is `0`.
async fn tile(
    State(context): State<Context>,
    Params((token, tile)): Params<(String, i64)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let link = link(&context, &token).await?;
    if !link.is_open(&context, &token, &headers) {
        return Err(ApiError::Forbidden);
    }
    let (query, filters, variables) = if let Some(dashboard) = link.dashboard_id {
        let found: Option<(Value, Value, Value, Value)> = sqlx::query_as(
            "SELECT i.query, d.filters, d.variables, t.filters_overrides
             FROM dashboard_tiles t JOIN dashboards d ON d.id = t.dashboard_id
                JOIN insights i ON i.id = t.insight_id
             WHERE t.id = $1 AND d.id = $2 AND d.deleted_at IS NULL AND i.deleted_at IS NULL",
        )
        .bind(tile)
        .bind(dashboard)
        .fetch_optional(&context.postgres)
        .await?;
        let (query, filters, variables, own) = found.ok_or(ApiError::NotFound)?;
        (query, tile_filters(&filters, &own), Some(variables))
    } else {
        let query: Option<Value> =
            sqlx::query_scalar("SELECT query FROM insights WHERE id = $1 AND deleted_at IS NULL")
                .bind(link.insight_id)
                .fetch_optional(&context.postgres)
                .await?;
        (query.ok_or(ApiError::NotFound)?, None, None)
    };
    let question = Question {
        query: &query,
        filters,
        variables,
        user: None,
        room: &AtomicUsize::new(ALONE),
    };
    // The answer has values of its own for each request, also if it was known.
    let _place = TILES.acquire().await.map_err(ApiError::internal)?;
    // Strangers cannot make us calculate again and again.
    let mut result = answer(&context, link.team_id, question, Refresh::Allowed).await?;
    public_answer(&query, &mut result);
    Ok(Json(result.into()))
}

/// Takes the `password` and gives a pass for the other requests.
/// Counts one more try. Counted before the check, so that many at once do not help.
async fn count_try(
    token: &str,
    address: Option<IpAddr>,
    most: u32,
) -> Result<Arc<AtomicU32>, ApiError> {
    let key = (token.to_owned(), address);
    let tries = WRONG.get_with(key, async { Arc::default() }).await;
    let count = |tries: u32| (tries < most).then_some(tries + 1);
    match tries.try_update(Ordering::Relaxed, Ordering::Relaxed, count) {
        Ok(_) => Ok(tries),
        Err(_) => Err(ApiError::TooManyRequests),
    }
}

async fn unlock(
    State(context): State<Context>,
    address: ClientAddress,
    Params(token): Params<String>,
    body: Result<Bytes, BytesRejection>,
) -> Result<Json<Value>, ApiError> {
    #[derive(Default, Deserialize)]
    struct Given {
        password: Option<String>,
    }
    let link = link(&context, &token).await?;
    let given = match body {
        Ok(body) if body.is_empty() => Ok(Given::default()),
        Ok(body) => serde_json::from_slice(&body).map_err(|error| error.to_string()),
        Err(error) => Err(error.body_text()),
    };
    let given = given.map_err(|error| ApiError::invalid("password", error))?;
    let password = given.password.unwrap_or_default();
    if password.chars().count() > 1000 {
        let detail = "Ensure this field has no more than 1000 characters.";
        return Err(ApiError::invalid("password", detail));
    }
    if !link.needs_password {
        return Ok(Json(json!({"pass": null})));
    }
    // The address first: what it is refused must not count for the others.
    let own = count_try(&token, Some(address.network()), MAX_WRONG).await?;
    let together = count_try(&token, None, MAX_WRONG_TOGETHER).await?;
    let hashes: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, password_hash FROM shared_link_passwords WHERE token = $1")
            .bind(&token)
            .fetch_all(&context.postgres)
            .await?;
    for (id, hash) in hashes {
        if HASHER
            .verify(password.clone(), Some(hash), None)
            .await?
            .matches
        {
            own.store(0, Ordering::Relaxed);
            together.fetch_sub(1, Ordering::Relaxed);
            let pass = pass(&context.secrets, &token, id);
            return Ok(Json(json!({"pass": pass})));
        }
    }
    Err(ApiError::invalid("password", "This password is not right."))
}
