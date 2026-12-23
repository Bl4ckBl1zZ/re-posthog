//! Dashboards and their tiles.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use futures::StreamExt as _;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use utoipa::IntoParams;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{
    Access, Body, HistoryQuery, Params, QueryOf, Window, access, add, contains, history, log,
};
use crate::insights::{complete, insert, insight_json, merge, order_by};
use crate::results::{Question, Refresh, answer, tile_filters};
use crate::templates;

const TAG: &str = "dashboards";
const READ: Scope = Scope::read("dashboard");
const WRITE: Scope = Scope::write("dashboard");
const SCOPE: &str = "Dashboard";
const MAX_TILES: i64 = 300;
const MAX_TEXT: usize = 4000;

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(list, create),
        routes!(get, update, delete),
        routes!(all_history),
        routes!(one_history),
        routes!(move_tile),
        routes!(copy_tile),
        routes!(from_template),
    ] {
        router = add(router, endpoints);
    }
    router
}

/// A dashboard `d` without its tiles.
macro_rules! dashboard_json {
    () => {
        concat!(
            "jsonb_build_object('id', d.id, 'name', d.name, 'description', d.description, ",
            "'pinned', d.pinned, 'filters', d.filters, 'persisted_filters', d.filters, ",
            "'variables', d.variables, 'persisted_variables', d.variables, 'tags', d.tags, ",
            "'deleted', d.deleted_at IS NOT NULL, 'created_at', d.created_at, ",
            "'last_accessed_at', d.last_accessed_at, 'updated_at', d.updated_at, 'created_by', ",
            crate::http::user_json!("d.created_by"),
            ", 'is_shared', EXISTS (SELECT FROM shared_links l WHERE l.dashboard_id = d.id ",
            "AND l.enabled), 'creation_mode', 'default', 'breakdown_colors', '[]'::jsonb, ",
            "'data_color_theme_id', null, 'restriction_level', 21, ",
            "'effective_restriction_level', 21, 'effective_privilege_level', 37, ",
            "'user_access_level', 'editor')"
        )
    };
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ListQuery {
    limit: Option<i64>,
    offset: Option<i64>,
    /// In the name, the description or the tags.
    search: Option<String>,
    pinned: Option<bool>,
    /// Id of a user.
    created_by: Option<i64>,
    /// `name`, `created_at`, `last_accessed_at` or `pinned`, with `-` for the reverse.
    order: Option<String>,
}

const ORDERS: [(&str, &str); 5] = [
    ("name", "lower(d.name)"),
    ("created_at", "d.created_at"),
    ("last_accessed_at", "d.last_accessed_at"),
    ("pinned", "d.pinned"),
    ("id", "d.id"),
];

/// Lists dashboards without tiles, the pinned ones first.
#[utoipa::path(get, path = "/api/projects/{team_id}/dashboards/", operation_id = "listDashboards",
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
    let order = match query.order.as_deref() {
        None | Some("") => "d.pinned DESC, lower(d.name)".into(),
        order => order_by(order, &ORDERS, "name")?,
    };
    let sql = format!(
        "SELECT {}, count(*) OVER () FROM dashboards d
         WHERE d.team_id = $1 AND d.deleted_at IS NULL
            AND ($2::text IS NULL OR d.name ILIKE $2 OR d.description ILIKE $2
                OR EXISTS (SELECT FROM unnest(d.tags) tag WHERE tag ILIKE $2))
            AND ($3::boolean IS NULL OR d.pinned = $3)
            AND ($4::bigint IS NULL OR d.created_by = $4)
         ORDER BY {order}, d.id LIMIT $5 OFFSET $6",
        dashboard_json!()
    );
    let rows: Vec<(Value, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(access.owner)
        .bind(
            query
                .search
                .filter(|text| !text.trim().is_empty())
                .map(|text| contains(&text)),
        )
        .bind(query.pinned)
        .bind(query.created_by)
        .bind(window.limit)
        .bind(window.offset)
        .fetch_all(&context.postgres)
        .await?;
    let count = rows.first().map_or(window.offset, |(_, count)| *count);
    let results = rows.into_iter().map(|(dashboard, _)| dashboard).collect();
    Ok(Json(window.page(&context, &uri, count, results)))
}

/// A dashboard with its tiles, without results.
pub async fn find(postgres: &PgPool, owner: TeamId, id: i64) -> Result<Value, ApiError> {
    const FIND: &str = concat!(
        "SELECT ",
        dashboard_json!(),
        " FROM dashboards d WHERE d.team_id = $1 AND d.id = $2 AND d.deleted_at IS NULL"
    );
    const TILES: &str = concat!(
        "SELECT jsonb_build_object('id', t.id, 'layouts', t.layouts, 'color', t.color, ",
        "'filters_overrides', t.filters_overrides, 'show_description', t.show_description, ",
        "'text', CASE WHEN t.text_body IS NOT NULL THEN ",
        "jsonb_build_object('id', t.id, 'body', t.text_body) END, ",
        "'insight', CASE WHEN i.id IS NOT NULL THEN ",
        insight_json!(),
        " END) FROM dashboard_tiles t LEFT JOIN insights i ON i.id = t.insight_id ",
        "WHERE t.dashboard_id = $1 AND (t.insight_id IS NULL OR i.deleted_at IS NULL) ",
        "ORDER BY coalesce((t.layouts -> 'sm' ->> 'y')::float8, 1e9), ",
        "coalesce((t.layouts -> 'sm' ->> 'x')::float8, 0), t.id"
    );
    let found: Option<Value> = sqlx::query_scalar(FIND)
        .bind(owner)
        .bind(id)
        .fetch_optional(postgres)
        .await?;
    let mut dashboard = found.ok_or(ApiError::NotFound)?;
    let mut tiles: Vec<Value> = sqlx::query_scalar(TILES)
        .bind(id)
        .fetch_all(postgres)
        .await?;
    for tile in &mut tiles {
        if tile["insight"].is_object() {
            tile["insight"] = complete(tile["insight"].take());
        }
    }
    dashboard["tiles"] = tiles.into();
    Ok(dashboard)
}

/// Adds the results, a few at a time.
pub async fn add_results(
    context: &Context,
    team: TeamId,
    dashboard: &mut Value,
    refresh: Refresh,
) -> Result<(), ApiError> {
    let (filters, variables) = (dashboard["filters"].clone(), dashboard["variables"].clone());
    let tiles = dashboard["tiles"].as_array().cloned().unwrap_or_default();
    let (filters, variables) = (&filters, &variables);
    let mut questions = Vec::new();
    for tile in &tiles {
        questions.push(async move {
            if !tile["insight"].is_object() {
                return Ok(None);
            }
            let question = Question {
                query: &tile["insight"]["query"],
                filters: tile_filters(filters, &tile["filters_overrides"]),
                variables: Some(variables.clone()),
            };
            answer(context, team, question, refresh).await.map(Some)
        });
    }
    let answers = futures::stream::iter(questions);
    let answers: Vec<Result<Option<Map<String, Value>>, ApiError>> =
        answers.buffered(4).collect().await;
    for (index, answer) in answers.into_iter().enumerate() {
        if let Some(answer) = answer? {
            merge(&mut dashboard["tiles"][index]["insight"], answer);
        }
    }
    Ok(())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct GetQuery {
    /// Without it, the last known results. `blocking` calculates old ones again,
    /// `force_blocking` all.
    refresh: Option<String>,
    /// Leaves the results out.
    basic: Option<bool>,
    /// JSON, in place of the filters of the dashboard.
    filters_override: Option<String>,
    variables_override: Option<String>,
}

/// One dashboard with its tiles and results.
#[utoipa::path(get, path = "/api/projects/{team_id}/dashboards/{id}/",
    operation_id = "getDashboard", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path), GetQuery),
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(query): QueryOf<GetQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let mut dashboard = find(&context.postgres, access.owner, id).await?;
    for (field, text) in [
        ("filters", query.filters_override),
        ("variables", query.variables_override),
    ] {
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            let value: Value = serde_json::from_str(&text).unwrap_or_default();
            if !value.is_object() {
                let attr = format!("{field}_override");
                return Err(ApiError::invalid(&attr, "A JSON object is needed."));
            }
            dashboard[field] = value;
        }
    }
    if query.basic != Some(true) {
        let refresh = Refresh::read(query.refresh.as_deref());
        add_results(&context, access.team.id, &mut dashboard, refresh).await?;
    }
    sqlx::query("UPDATE dashboards SET last_accessed_at = now() WHERE id = $1")
        .bind(id)
        .execute(&context.postgres)
        .await?;
    Ok(Json(dashboard))
}

/// Adds a dashboard, empty, as a copy (`use_dashboard`) or from a template
/// (`use_template`).
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/",
    operation_id = "createDashboard", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    mut body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let id = if let Some(from) = body.0.get("use_dashboard").and_then(Value::as_i64) {
        duplicate(&context, &access, from, &body).await?
    } else if let Some(name) = body
        .text("use_template", 400)?
        .filter(|name| !name.is_empty())
    {
        let template = templates::find(&context.postgres, &access, &name).await?;
        build(&context, &access, &template, &body).await?
    } else {
        // A new dashboard without a name is not worth an error.
        body.0.entry("name").or_insert("New dashboard".into());
        let mut transaction = context.postgres.begin().await?;
        let id = add_dashboard(&mut transaction, &access, &body).await?;
        transaction.commit().await?;
        id
    };
    let dashboard = find(&context.postgres, access.owner, id).await?;
    Ok((StatusCode::CREATED, Json(dashboard)))
}

async fn add_dashboard(
    connection: &mut PgConnection,
    access: &Access,
    body: &Body,
) -> Result<i64, ApiError> {
    let name = body.text("name", 400)?.unwrap_or_default();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO dashboards
            (team_id, name, description, pinned, filters, variables, tags, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
    )
    .bind(access.owner)
    .bind(name.trim())
    .bind(body.text("description", 10_000)?.unwrap_or_default())
    .bind(body.flag("pinned")?.unwrap_or(false))
    .bind(body.object("filters")?.unwrap_or(json!({})))
    .bind(body.object("variables")?.unwrap_or(json!({})))
    .bind(body.tags()?.unwrap_or_default())
    .bind(access.user)
    .fetch_one(&mut *connection)
    .await?;
    if let Some(tiles) = body.0.get("tiles").and_then(Value::as_array) {
        change_tiles(connection, access, id, tiles).await?;
    }
    log(connection, access, (SCOPE, id), "created", name.trim(), &[]).await?;
    Ok(id)
}

/// A copy. With `duplicate_tiles` the insights are copied as well, otherwise both
/// dashboards show the same ones.
async fn duplicate(
    context: &Context,
    access: &Access,
    from: i64,
    body: &Body,
) -> Result<i64, ApiError> {
    let source = find(&context.postgres, access.owner, from).await?;
    let deep = body.flag("duplicate_tiles")?.unwrap_or(false);
    let mut copy = Body(Map::new());
    let old_name = source["name"].as_str().unwrap_or_default();
    copy.0
        .insert("name".into(), format!("{old_name} (copy)").into());
    for key in ["description", "filters", "variables", "tags"] {
        copy.0.insert(key.into(), source[key].clone());
    }
    for (key, value) in &body.0 {
        if ["name", "description", "tags", "pinned"].contains(&key.as_str()) {
            copy.0.insert(key.clone(), value.clone());
        }
    }
    let mut transaction = context.postgres.begin().await?;
    let id = add_dashboard(&mut transaction, access, &copy).await?;
    for tile in source["tiles"].as_array().into_iter().flatten() {
        let mut insight = tile["insight"]["id"].as_i64();
        if deep && insight.is_some() {
            let of = &tile["insight"];
            let text = |key: &str| of[key].as_str().unwrap_or_default();
            let tags: Vec<String> = of["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tag| tag.as_str().map(str::to_owned))
                .collect();
            let texts = (text("name"), text("description"), &tags[..]);
            insight = Some(
                insert(&mut transaction, access, texts, &of["query"])
                    .await?
                    .0,
            );
        }
        copy_row(
            &mut transaction,
            access.owner,
            tile["id"].as_i64(),
            id,
            insight,
        )
        .await?;
    }
    transaction.commit().await?;
    Ok(id)
}

/// Copies a tile to a dashboard, maybe with another insight.
async fn copy_row(
    connection: &mut PgConnection,
    owner: TeamId,
    tile: Option<i64>,
    to: i64,
    insight: Option<i64>,
) -> Result<(), ApiError> {
    sqlx::query(
        "INSERT INTO dashboard_tiles (team_id, dashboard_id, insight_id, text_body, layouts,
            color, filters_overrides, show_description)
         SELECT team_id, $3, $4, text_body, layouts, color, filters_overrides, show_description
         FROM dashboard_tiles WHERE team_id = $1 AND id = $2
         ON CONFLICT (dashboard_id, insight_id) DO NOTHING",
    )
    .bind(owner)
    .bind(tile)
    .bind(to)
    .bind(insight)
    .execute(connection)
    .await?;
    Ok(())
}

/// Makes the dashboard that a template describes. The body can have a name, and
/// `variables` with the events to use.
async fn build(
    context: &Context,
    access: &Access,
    template: &Value,
    body: &Body,
) -> Result<i64, ApiError> {
    let chosen = body
        .0
        .get("template_variables")
        .cloned()
        .unwrap_or_default();
    let tiles = templates::fill(template, &chosen);
    let text = |of: &Value, key: &str| of[key].as_str().unwrap_or_default().to_owned();
    let mut fields = Body(Map::new());
    fields
        .0
        .insert("name".into(), template["template_name"].clone());
    fields.0.insert(
        "description".into(),
        text(template, "dashboard_description").into(),
    );
    for (from, to) in [("tags", "tags"), ("dashboard_filters", "filters")] {
        fields.0.insert(to.into(), template[from].clone());
    }
    for (key, value) in &body.0 {
        if ["name", "description", "pinned"].contains(&key.as_str()) && *value != "" {
            fields.0.insert(key.clone(), value.clone());
        }
    }
    let mut transaction = context.postgres.begin().await?;
    let id = add_dashboard(&mut transaction, access, &fields).await?;
    for tile in tiles.iter().take(MAX_TILES as usize) {
        let mut insight = None;
        let mut body = None;
        if tile["type"] == "TEXT" {
            body = tile["body"].as_str();
            if body.is_none() {
                continue;
            }
        } else {
            if tile["query"]["kind"].as_str().is_none() {
                return Err(ApiError::invalid("tiles", "A tile has no query."));
            }
            let (name, description) = (text(tile, "name"), text(tile, "description"));
            let texts = (name.as_str(), description.as_str(), &[][..]);
            insight = Some(
                insert(&mut transaction, access, texts, &tile["query"])
                    .await?
                    .0,
            );
        }
        let layouts = Some(&tile["layouts"]).filter(|l| l.is_object());
        sqlx::query(
            "INSERT INTO dashboard_tiles
                (team_id, dashboard_id, insight_id, text_body, layouts, color)
             VALUES ($1, $2, $3, $4, coalesce($5, '{}'::jsonb), $6)",
        )
        .bind(access.owner)
        .bind(id)
        .bind(insight)
        .bind(body)
        .bind(layouts)
        .bind(tile["color"].as_str())
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(id)
}

/// Makes a dashboard from the `template` in the body.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/create_from_template_json/",
    operation_id = "createDashboardFromTemplate", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody)))]
async fn from_template(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let template = body
        .0
        .get("template")
        .filter(|template| template.is_object());
    let template =
        template.ok_or_else(|| ApiError::invalid("template", "This field is required."))?;
    let id = build(&context, &access, template, &body).await?;
    Ok(Json(find(&context.postgres, access.owner, id).await?))
}

/// Locks a dashboard for a change. Gives its name and whether it was deleted.
async fn lock(
    connection: &mut PgConnection,
    owner: TeamId,
    id: i64,
    deleted: bool,
) -> Result<(String, bool), ApiError> {
    let found = sqlx::query_as(
        "SELECT name, deleted_at IS NOT NULL FROM dashboards
         WHERE team_id = $1 AND id = $2 AND ($3 OR deleted_at IS NULL) FOR UPDATE",
    );
    let found = found
        .bind(owner)
        .bind(id)
        .bind(deleted)
        .fetch_optional(connection);
    found.await?.ok_or(ApiError::NotFound)
}

/// Changes, adds and removes tiles. One without `id` is new and has a text or an insight.
async fn change_tiles(
    connection: &mut PgConnection,
    access: &Access,
    dashboard: i64,
    tiles: &[Value],
) -> Result<(), ApiError> {
    let invalid = |detail: &str| ApiError::invalid("tiles", detail);
    for tile in tiles {
        if !tile.is_object() {
            return Err(invalid("A tile must be an object."));
        }
        let object = |key: &str| match &tile[key] {
            Value::Null => Ok(None),
            value @ Value::Object(_) => Ok(Some(value.clone())),
            _ => Err(ApiError::invalid(
                "tiles",
                format!("`{key}` must be an object."),
            )),
        };
        let text = tile["text"]["body"].as_str();
        if text.is_some_and(|text| text.chars().count() > MAX_TEXT) {
            return Err(invalid("A text can have 4000 characters."));
        }
        // Null removes the colour, a missing one stays.
        let has_color = tile.get("color").is_some();
        let color = tile["color"].as_str();
        let (layouts, overrides) = (object("layouts")?, object("filters_overrides")?);
        let show_description = tile["show_description"].as_bool();
        let changed = if tile["deleted"] == true {
            sqlx::query("DELETE FROM dashboard_tiles WHERE dashboard_id = $1 AND id = $2")
                .bind(dashboard)
                .bind(tile["id"].as_i64())
                .execute(&mut *connection)
                .await?
        } else if let Some(id) = tile["id"].as_i64() {
            sqlx::query(
                "UPDATE dashboard_tiles SET layouts = coalesce($3, layouts),
                    color = CASE WHEN $4 THEN $5 ELSE color END,
                    filters_overrides = coalesce($6, filters_overrides),
                    show_description = coalesce($7, show_description),
                    text_body = CASE WHEN text_body IS NULL THEN NULL ELSE coalesce($8, text_body) END
                 WHERE dashboard_id = $1 AND id = $2",
            )
            .bind(dashboard)
            .bind(id)
            .bind(layouts)
            .bind(has_color)
            .bind(color)
            .bind(overrides)
            .bind(show_description)
            .bind(text)
            .execute(&mut *connection)
            .await?
        } else {
            let insight = tile["insight"].as_i64().or(tile["insight"]["id"].as_i64());
            if text.is_some() == insight.is_some() {
                return Err(invalid("A new tile needs a text or an insight."));
            }
            sqlx::query(
                "INSERT INTO dashboard_tiles (team_id, dashboard_id, insight_id, text_body,
                    layouts, color, filters_overrides, show_description)
                 SELECT $1, $2, $3, $4, coalesce($5, '{}'::jsonb), $6,
                    coalesce($7, '{}'::jsonb), coalesce($8, false)
                 WHERE $3::bigint IS NULL OR EXISTS (SELECT FROM insights
                    WHERE id = $3 AND team_id = $1 AND deleted_at IS NULL)
                 ON CONFLICT (dashboard_id, insight_id) DO UPDATE SET layouts = excluded.layouts",
            )
            .bind(access.owner)
            .bind(dashboard)
            .bind(insight)
            .bind(text)
            .bind(layouts)
            .bind(color)
            .bind(overrides)
            .bind(show_description)
            .execute(&mut *connection)
            .await?
        };
        // One that somebody else has removed in the meantime needs no error.
        if changed.rows_affected() == 0 && tile["id"].is_null() {
            return Err(invalid("The insight does not exist."));
        }
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM dashboard_tiles WHERE dashboard_id = $1")
            .bind(dashboard)
            .fetch_one(connection)
            .await?;
    if count > MAX_TILES {
        return Err(invalid("A dashboard can have 300 tiles."));
    }
    Ok(())
}

async fn change(context: &Context, access: &Access, id: i64, body: &Body) -> Result<(), ApiError> {
    let deleted = body.flag("deleted")?;
    let mut transaction = context.postgres.begin().await?;
    let restore = deleted == Some(false);
    let (old_name, was_deleted) = lock(&mut transaction, access.owner, id, restore).await?;
    let name = body.text("name", 400)?;
    sqlx::query(
        "UPDATE dashboards SET name = coalesce($2, name), description = coalesce($3, description),
            pinned = coalesce($4, pinned), filters = coalesce($5, filters),
            variables = coalesce($6, variables), tags = coalesce($7, tags),
            deleted_at = CASE $8 WHEN true THEN coalesce(deleted_at, now())
                WHEN false THEN NULL ELSE deleted_at END, updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(name.as_deref().map(str::trim))
    .bind(body.text("description", 10_000)?)
    .bind(body.flag("pinned")?)
    .bind(body.object("filters")?)
    .bind(body.object("variables")?)
    .bind(body.tags()?)
    .bind(deleted)
    .execute(&mut *transaction)
    .await?;
    if deleted == Some(true) && body.flag("delete_insights")? == Some(true) {
        // Not those that are on another dashboard too.
        sqlx::query(
            "UPDATE insights i SET deleted_at = now() FROM dashboard_tiles t
             WHERE t.dashboard_id = $1 AND t.insight_id = i.id AND i.deleted_at IS NULL
                AND NOT EXISTS (SELECT FROM dashboard_tiles o JOIN dashboards d
                    ON d.id = o.dashboard_id WHERE o.insight_id = i.id AND d.id <> $1
                    AND d.deleted_at IS NULL)",
        )
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    }
    match body.0.get("tiles") {
        None | Some(Value::Null) => {}
        Some(Value::Array(tiles)) => change_tiles(&mut transaction, access, id, tiles).await?,
        Some(_) => return Err(ApiError::invalid("tiles", "A list is needed.")),
    }
    let known = [
        "name",
        "description",
        "pinned",
        "filters",
        "variables",
        "tags",
        "deleted",
        "tiles",
    ];
    let fields: Vec<_> = known
        .into_iter()
        .filter(|key| body.0.contains_key(*key))
        .collect();
    let action = match (was_deleted, deleted) {
        (false, Some(true)) => "deleted",
        (true, Some(false)) => "restored",
        _ => "updated",
    };
    let name = name.unwrap_or(old_name);
    log(
        &mut transaction,
        access,
        (SCOPE, id),
        action,
        &name,
        &fields,
    )
    .await?;
    Ok(transaction.commit().await?)
}

/// Changes the fields that are in the body, and the tiles in `tiles`.
#[utoipa::path(patch, path = "/api/projects/{team_id}/dashboards/{id}/",
    operation_id = "updateDashboard", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    change(&context, &access, id, &body).await?;
    if body.flag("deleted")? == Some(true) {
        return Ok(Json(json!({"id": id, "deleted": true})));
    }
    Ok(Json(find(&context.postgres, access.owner, id).await?))
}

/// The same as changing `deleted` to true, so it can be undone.
#[utoipa::path(delete, path = "/api/projects/{team_id}/dashboards/{id}/",
    operation_id = "deleteDashboard", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let body = Body(Map::from_iter([("deleted".to_owned(), true.into())]));
    change(&context, &access, id, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Moves the tile in `tile.id` to the dashboard `to_dashboard`.
#[utoipa::path(patch, path = "/api/projects/{team_id}/dashboards/{id}/move_tile/",
    operation_id = "moveDashboardTile", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn move_tile(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let to = body.0.get("to_dashboard").and_then(Value::as_i64);
    let to = to.ok_or_else(|| ApiError::invalid("to_dashboard", "A dashboard is needed."))?;
    let tile = body.0.get("tile").and_then(|tile| tile["id"].as_i64());
    transfer(&context, &access, (id, tile, to), true).await?;
    Ok(Json(find(&context.postgres, access.owner, id).await?))
}

/// Copies the tile `tile_id` of the dashboard `from_dashboard_id` to this one.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/copy_tile/",
    operation_id = "copyDashboardTile", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn copy_tile(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let number = |key: &str| body.0.get(key).and_then(Value::as_i64);
    let from = number("from_dashboard_id");
    let from = from.ok_or_else(|| ApiError::invalid("from_dashboard_id", "Is needed."))?;
    transfer(&context, &access, (from, number("tile_id"), id), false).await?;
    Ok(Json(find(&context.postgres, access.owner, id).await?))
}

async fn transfer(
    context: &Context,
    access: &Access,
    (from, tile, to): (i64, Option<i64>, i64),
    remove: bool,
) -> Result<(), ApiError> {
    let mut transaction = context.postgres.begin().await?;
    // Always in the same order, so that two cannot wait for each other.
    for id in [from.min(to), from.max(to)] {
        lock(&mut transaction, access.owner, id, false).await?;
    }
    let insight: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT insight_id FROM dashboard_tiles WHERE dashboard_id = $1 AND id = $2",
    )
    .bind(from)
    .bind(tile)
    .fetch_optional(&mut *transaction)
    .await?;
    let insight = insight.ok_or(ApiError::NotFound)?;
    if from != to || insight.is_none() {
        copy_row(&mut transaction, access.owner, tile, to, insight).await?;
        // Its old place means nothing on the other dashboard, so it goes to the end.
        sqlx::query(
            "UPDATE dashboard_tiles SET layouts = '{}' WHERE id = (SELECT max(id)
             FROM dashboard_tiles WHERE dashboard_id = $1 AND insight_id IS NOT DISTINCT FROM $2)",
        )
        .bind(to)
        .bind(insight)
        .execute(&mut *transaction)
        .await?;
        if remove {
            sqlx::query("DELETE FROM dashboard_tiles WHERE id = $1")
                .bind(tile)
                .execute(&mut *transaction)
                .await?;
        }
        for id in [from, to] {
            if remove || id == to {
                log(
                    &mut transaction,
                    access,
                    (SCOPE, id),
                    "updated",
                    "",
                    &["tiles"],
                )
                .await?;
            }
        }
    }
    Ok(transaction.commit().await?)
}

/// Who changed which dashboard.
#[utoipa::path(get, path = "/api/projects/{team_id}/dashboards/activity/",
    operation_id = "listDashboardActivity", tag = TAG, params(("team_id" = i64, Path)),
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

/// Who changed this dashboard.
#[utoipa::path(get, path = "/api/projects/{team_id}/dashboards/{id}/activity/",
    operation_id = "getDashboardActivity", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 200, body = Object)))]
async fn one_history(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(query): QueryOf<HistoryQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let page = history(&context.postgres, &access, SCOPE, Some(id), &query).await?;
    Ok(Json(page))
}
