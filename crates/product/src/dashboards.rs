//! Dashboards and their tiles.

use std::sync::atomic::AtomicUsize;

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
use crate::insights::{complete, insert, insight_json, keep_loss, merge, order_by};
use crate::results::{Question, ROOM, Refresh, answer, tile_filters};
use crate::{looks, templates, tiles};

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
        routes!(duplicate_tile),
        routes!(copy_to_project),
        routes!(add_insight),
        routes!(create_text_tile),
        routes!(update_text_tile),
        routes!(delete_tile),
        routes!(reorder_tiles),
        routes!(bulk_delete),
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
            "'customization', d.customization, ",
            "'deleted', d.deleted_at IS NOT NULL, 'deleted_at', d.deleted_at, ",
            "'created_at', d.created_at, ",
            "'last_accessed_at', d.last_accessed_at, 'updated_at', d.updated_at, 'created_by', ",
            crate::http::user_json!("d.created_by"),
            ", 'is_shared', EXISTS (SELECT FROM shared_links l WHERE l.dashboard_id = d.id ",
            "AND l.enabled), 'creation_mode', 'default', 'breakdown_colors', d.breakdown_colors, ",
            "'data_color_theme_id', d.data_color_theme_id, ",
            "'quick_filter_ids', d.quick_filter_ids, 'restriction_level', 21, ",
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
    /// Those that were deleted in the last 24 hours, the last one first, instead of the others.
    deleted: Option<bool>,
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
    let gone = query.deleted == Some(true);
    let order = match query.order.as_deref() {
        None | Some("") if gone => "d.deleted_at DESC".into(),
        None | Some("") => "d.pinned DESC, lower(d.name)".into(),
        order => order_by(order, &ORDERS, "name")?,
    };
    let shown = match gone {
        true => "d.deleted_at > now() - interval '24 hours'",
        false => "d.deleted_at IS NULL",
    };
    let sql = format!(
        "SELECT {} || jsonb_build_object('last_viewed_at', (SELECT v.viewed_at
                FROM dashboard_views v WHERE v.dashboard_id = d.id AND v.user_id = $7)),
            count(*) OVER () FROM dashboards d
         WHERE d.team_id = $1 AND {shown}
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
        .bind(access.user)
        .fetch_all(&context.postgres)
        .await?;
    let count = rows.first().map_or(window.offset, |(_, count)| *count);
    let results = rows.into_iter().map(|(dashboard, _)| dashboard).collect();
    Ok(Json(window.page(&context, &uri, count, results)))
}

/// In filters that lost a part in the move from PostHog: which one.
const LOSS: &str = "import_loss";

/// Filters that somebody saves are what they want.
fn without_loss(mut filters: Option<Value>) -> Option<Value> {
    let map = filters.as_mut().and_then(Value::as_object_mut);
    map.map(|map| map.remove(LOSS));
    filters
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
        "'button_tile', t.button || jsonb_build_object('id', t.id), ",
        "'widget', t.widget || jsonb_build_object('id', t.id), 'group_key', t.group_key, ",
        "'transparent_background', t.transparent_background, 'badge', t.badge, ",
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
            // Its numbers are also wrong if the filters around it lost something.
            let around = tile_filters(&dashboard["filters"], &tile["filters_overrides"]);
            let lost = around.and_then(|mut filters| Some(filters.get_mut(LOSS)?.take()));
            if let Some(lost) = lost.filter(|_| tile["insight"][LOSS].is_null()) {
                tile["insight"][LOSS] = lost;
            }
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
    let room = &AtomicUsize::new(ROOM);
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
                user: None,
                room,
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
    if let Some(user) = access.user {
        sqlx::query(
            "INSERT INTO dashboard_views (dashboard_id, user_id) VALUES ($1, $2)
             ON CONFLICT (dashboard_id, user_id) DO UPDATE SET viewed_at = now()",
        )
        .bind(id)
        .bind(user)
        .execute(&context.postgres)
        .await?;
    }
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
            (team_id, name, description, pinned, filters, variables, tags, created_by,
             customization)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(access.owner)
    .bind(name.trim())
    .bind(body.text("description", 10_000)?.unwrap_or_default())
    .bind(body.flag("pinned")?.unwrap_or(false))
    .bind(body.object("filters")?.unwrap_or(json!({})))
    .bind(body.object("variables")?.unwrap_or(json!({})))
    .bind(body.tags()?.unwrap_or_default())
    .bind(access.user)
    .bind(tiles::customization(body)?.unwrap_or(json!({})))
    .fetch_one(&mut *connection)
    .await?;
    looks::change(connection, access, id, body).await?;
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
    for key in [
        "description",
        "filters",
        "variables",
        "tags",
        "breakdown_colors",
        "data_color_theme_id",
        "quick_filter_ids",
    ] {
        copy.0.insert(key.into(), source[key].clone());
    }
    for (key, value) in &body.0 {
        if ["name", "description", "tags", "pinned"].contains(&key.as_str()) {
            copy.0.insert(key.clone(), value.clone());
        }
    }
    let mut transaction = context.postgres.begin().await?;
    let id = add_dashboard(&mut transaction, access, &copy).await?;
    sqlx::query("UPDATE dashboards SET customization = $2 WHERE id = $1")
        .bind(id)
        .bind(&source["customization"])
        .execute(&mut *transaction)
        .await?;
    for tile in source["tiles"].as_array().into_iter().flatten() {
        let mut insight = tile["insight"]["id"].as_i64();
        if deep && insight.is_some() {
            let name = tile["insight"]["name"].as_str().unwrap_or_default();
            insight = Some(copy_insight(&mut transaction, access, &tile["insight"], name).await?);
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

/// A copy of an insight with another name.
async fn copy_insight(
    connection: &mut PgConnection,
    access: &Access,
    of: &Value,
    name: &str,
) -> Result<i64, ApiError> {
    let tags = of["tags"].as_array().into_iter().flatten();
    let tags = tags.filter_map(|tag| tag.as_str().map(str::to_owned));
    let tags: Vec<String> = tags.collect();
    let description = of["description"].as_str().unwrap_or_default();
    let texts = (name, description, &tags[..]);
    let (copy, _) = insert(connection, access, texts, &of["query"]).await?;
    if let Some(from) = of["id"].as_i64() {
        keep_loss(connection, access.owner, (from, copy)).await?;
    }
    Ok(copy)
}

/// Copies a tile to a dashboard, maybe with another insight. Gives the id of the new one.
/// None if the insight is there already.
async fn copy_row(
    connection: &mut PgConnection,
    owner: TeamId,
    tile: Option<i64>,
    to: i64,
    insight: Option<i64>,
) -> Result<Option<i64>, ApiError> {
    let copy = sqlx::query_scalar(
        "INSERT INTO dashboard_tiles (team_id, dashboard_id, insight_id, text_body, button,
            widget, group_key, layouts, color, filters_overrides, show_description,
            transparent_background, badge)
         SELECT team_id, $3, $4, text_body, button, widget, group_key, layouts, color,
            filters_overrides, show_description, transparent_background, badge
         FROM dashboard_tiles WHERE team_id = $1 AND id = $2
         ON CONFLICT (dashboard_id, insight_id) DO NOTHING RETURNING id",
    )
    .bind(owner)
    .bind(tile)
    .bind(to)
    .bind(insight)
    .fetch_optional(connection);
    Ok(copy.await?)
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
    fields
        .0
        .extend(tiles::as_fields(&template["customization"]));
    for (key, value) in &body.0 {
        if ["name", "description", "pinned"].contains(&key.as_str()) && *value != "" {
            fields.0.insert(key.clone(), value.clone());
        }
    }
    let mut transaction = context.postgres.begin().await?;
    let id = add_dashboard(&mut transaction, access, &fields).await?;
    let mut made = Vec::new();
    for tile in tiles.iter().take(MAX_TILES as usize) {
        let mut new = json!({});
        for key in [
            "layouts",
            "color",
            "group_key",
            "transparent_background",
            "filters_overrides",
            "show_description",
        ] {
            new[key] = tile[key].clone();
        }
        if tile["type"] == "TEXT" {
            if !tile["body"].is_string() {
                continue;
            }
            new["text"] = json!({"body": tile["body"]});
        } else if tile["type"] == "BUTTON" {
            new["button_tile"] = tile["button_tile"].clone();
        } else if tile["type"] == "WIDGET" {
            new["widget"] = tile["widget"].clone();
        } else {
            if tile["query"]["kind"].as_str().is_none() {
                return Err(ApiError::invalid("tiles", "A tile has no query."));
            }
            let (name, description) = (text(tile, "name"), text(tile, "description"));
            let texts = (name.as_str(), description.as_str(), &[][..]);
            let insight = insert(&mut transaction, access, texts, &tile["query"]).await?;
            new["insight"] = insight.0.into();
        }
        made.push(new);
    }
    change_tiles(&mut transaction, access, id, &made).await?;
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

/// Changes, adds and removes tiles. One without `id` is new and has one content: a text,
/// an insight, a button or a widget.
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
        // A new one can be a tile that was removed and comes back as it was, with what it lost.
        let overrides = match tile["id"].is_null() {
            true => overrides,
            false => without_loss(overrides),
        };
        let show_description = tile["show_description"].as_bool();
        let is_transparent = tile["transparent_background"].as_bool();
        let badge = looks::badge(tile)?;
        let has_badge = badge.is_some();
        let badge = badge.flatten();
        let button = tiles::button(&tile["button_tile"])?;
        let widget = tiles::widget(&tile["widget"], tile["id"].is_null())?;
        let group = tiles::group_key(tile)?;
        let has_group = group.is_some();
        let group = group.flatten();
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
                    text_body = CASE WHEN text_body IS NULL THEN NULL ELSE coalesce($8, text_body) END,
                    button = CASE WHEN button IS NULL THEN NULL ELSE coalesce($9, button) END,
                    widget = widget || coalesce($10, '{}'::jsonb),
                    group_key = CASE WHEN $11 THEN $12 ELSE group_key END,
                    transparent_background = coalesce($13, transparent_background),
                    badge = CASE WHEN $14 THEN $15 ELSE badge END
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
            .bind(button)
            .bind(widget)
            .bind(has_group)
            .bind(group)
            .bind(is_transparent)
            .bind(has_badge)
            .bind(badge)
            .execute(&mut *connection)
            .await?
        } else {
            let insight = tile["insight"].as_i64().or(tile["insight"]["id"].as_i64());
            let contents = [
                text.is_some(),
                insight.is_some(),
                button.is_some(),
                widget.is_some(),
            ];
            if contents.into_iter().filter(|is_given| *is_given).count() != 1 {
                let detail = "A new tile needs a text, an insight, a button or a widget.";
                return Err(invalid(detail));
            }
            sqlx::query(
                "INSERT INTO dashboard_tiles (team_id, dashboard_id, insight_id, text_body,
                    layouts, color, filters_overrides, show_description, button, widget,
                    group_key, transparent_background, badge)
                 SELECT $1, $2, $3, $4, coalesce($5, '{}'::jsonb), $6,
                    coalesce($7, '{}'::jsonb), coalesce($8, false), $9, $10, $11,
                    coalesce($12, false), $13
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
            .bind(button)
            .bind(widget)
            .bind(group)
            .bind(is_transparent)
            .bind(badge)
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
    if restore && was_deleted {
        // The insights that went with it, or with another one that they are on too. Those have
        // the time of that deletion. What somebody deleted by itself stays deleted.
        sqlx::query(
            "UPDATE insights i SET deleted_at = NULL FROM dashboard_tiles t
             WHERE t.dashboard_id = $1 AND t.insight_id = i.id
                AND EXISTS (SELECT FROM dashboard_tiles o JOIN dashboards d
                    ON d.id = o.dashboard_id
                    WHERE o.insight_id = i.id AND d.deleted_at = i.deleted_at)",
        )
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    }
    sqlx::query(
        "UPDATE dashboards SET name = coalesce($2, name), description = coalesce($3, description),
            pinned = coalesce($4, pinned), filters = coalesce($5, filters),
            variables = coalesce($6, variables), tags = coalesce($7, tags),
            deleted_at = CASE $8 WHEN true THEN coalesce(deleted_at, now())
                WHEN false THEN NULL ELSE deleted_at END,
            customization = customization || coalesce($9, '{}'::jsonb), updated_at = now()
         WHERE id = $1",
    )
    .bind(id)
    .bind(name.as_deref().map(str::trim))
    .bind(body.text("description", 10_000)?)
    .bind(body.flag("pinned")?)
    .bind(without_loss(body.object("filters")?))
    .bind(body.object("variables")?)
    .bind(body.tags()?)
    .bind(deleted)
    .bind(tiles::customization(body)?)
    .execute(&mut *transaction)
    .await?;
    looks::change(&mut transaction, access, id, body).await?;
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
        "groups",
        "group_display",
        "grid_spacing",
        "layout_compaction",
        "breakdown_colors",
        "data_color_theme_id",
        "quick_filter_ids",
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

/// Deletes up to 100 dashboards, `ids`. With `delete_insights` also the insights that are on
/// no other one. Those that do not exist are in `skipped`.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/bulk_delete/",
    operation_id = "deleteDashboards", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody)))]
async fn bulk_delete(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let mut ids = body.ids("ids")?.unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    ids.retain(|id| seen.insert(*id));
    if ids.is_empty() || ids.len() > 100 {
        let detail = "Between 1 and 100 ids are needed.";
        return Err(ApiError::invalid("ids", detail));
    }
    let with_insights = body.flag("delete_insights")?.unwrap_or(false);
    let fields = json!({"deleted": true, "delete_insights": with_insights});
    let fields = Body(fields.as_object().cloned().unwrap_or_default());
    let (mut deleted, mut skipped) = (Vec::new(), Vec::new());
    for id in ids {
        match change(&context, &access, id, &fields).await {
            Ok(()) => deleted.push(id),
            Err(ApiError::NotFound) => {
                skipped.push(json!({"id": id, "reason": "Dashboard not found"}));
            }
            Err(error) => return Err(error),
        }
    }
    // Everybody who may delete dashboards may delete insights too, so none is left out.
    Ok(Json(
        json!({"deleted": deleted, "skipped": skipped, "skipped_insights": []}),
    ))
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

/// Copies the tile `tileId` of the dashboard `fromDashboardId` to this one.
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
    // PostHog's names, and those of the web app.
    let from = number("fromDashboardId").or(number("from_dashboard_id"));
    let from = from.ok_or_else(|| ApiError::invalid("fromDashboardId", "Is needed."))?;
    let tile = number("tileId").or(number("tile_id"));
    transfer(&context, &access, (from, tile, id), false).await?;
    Ok(Json(find(&context.postgres, access.owner, id).await?))
}

/// Puts a copy of the tile `tile_id` below it. An insight is copied too, since a dashboard
/// shows each only once.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/duplicate_tile/",
    operation_id = "duplicateDashboardTile", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn duplicate_tile(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let number = needed(&body, "tile_id")?;
    let tile = one_tile(&context, &access, id, |tile| tile["id"] == number).await?;
    let mut transaction = context.postgres.begin().await?;
    lock(&mut transaction, access.owner, id, false).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM dashboard_tiles WHERE dashboard_id = $1")
            .bind(id)
            .fetch_one(&mut *transaction)
            .await?;
    if count >= MAX_TILES {
        return Err(ApiError::invalid(
            "tile_id",
            "A dashboard can have 300 tiles.",
        ));
    }
    let insight = match &tile["insight"] {
        Value::Null => None,
        of => {
            let old = of["name"].as_str().unwrap_or_default();
            // One without a name is called after what it counts.
            let name = match old {
                "" => String::new(),
                old => format!("{} (copy)", old.chars().take(390).collect::<String>()),
            };
            Some(copy_insight(&mut transaction, &access, of, &name).await?)
        }
    };
    let copy = copy_row(&mut transaction, access.owner, Some(number), id, insight).await?;
    let copy = copy.ok_or(ApiError::NotFound)?;
    let place = &tile["layouts"]["sm"];
    if let (Some(y), Some(h)) = (place["y"].as_f64(), place["h"].as_f64()) {
        // What is below makes room.
        sqlx::query(
            "UPDATE dashboard_tiles SET layouts = jsonb_set(layouts, '{sm,y}',
                to_jsonb(CASE WHEN id = $2 THEN $3::float8
                    ELSE (layouts -> 'sm' ->> 'y')::float8 + $4::float8 END))
             WHERE dashboard_id = $1 AND jsonb_typeof(layouts -> 'sm' -> 'y') = 'number'
                AND (id = $2 OR (layouts -> 'sm' ->> 'y')::float8 >= $3::float8)",
        )
        .bind(id)
        .bind(copy)
        .bind(y + h)
        .bind(h)
        .execute(&mut *transaction)
        .await?;
    }
    log(
        &mut transaction,
        &access,
        (SCOPE, id),
        "updated",
        "",
        &["tiles"],
    )
    .await?;
    transaction.commit().await?;
    Ok(Json(find(&context.postgres, access.owner, id).await?))
}

/// Makes a copy of the dashboard and its insights in the project `to_project`, the id of an
/// environment. The caller needs the right to write there too. What the insights use of this
/// project, such as cohorts and actions, does not come along.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/copy_to_project/",
    operation_id = "copyDashboardToProject", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn copy_to_project(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let from = access(&context, &headers, team, WRITE).await?;
    let source = find(&context.postgres, from.owner, id).await?;
    let to = needed(&body, "to_project")?;
    let to = access(&context, &headers, to, WRITE).await?;
    let tiles: Vec<Value> = source["tiles"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tile| {
            let mut copy = json!({});
            for key in [
                "layouts",
                "color",
                "group_key",
                "transparent_background",
                "filters_overrides",
                "show_description",
                "button_tile",
                "widget",
            ] {
                copy[key] = tile[key].clone();
            }
            let insight = &tile["insight"];
            if insight.is_object() {
                copy["type"] = "INSIGHT".into();
                for key in ["name", "description", "query"] {
                    copy[key] = insight[key].clone();
                }
            } else if tile["text"].is_object() {
                copy["type"] = "TEXT".into();
                copy["body"] = tile["text"]["body"].clone();
            } else {
                let is_button = tile["button_tile"].is_object();
                copy["type"] = if is_button { "BUTTON" } else { "WIDGET" }.into();
            }
            copy
        })
        .collect();
    let template = json!({"template_name": source["name"],
        "dashboard_description": source["description"], "tags": source["tags"],
        "dashboard_filters": source["filters"], "customization": source["customization"],
        "variables": [], "tiles": tiles});
    let made = build(&context, &to, &template, &Body(Map::new())).await?;
    let made = find(&context.postgres, to.owner, made).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// A change to one tile, through the same path as all others. `tile` has its id, unless it
/// is new.
async fn change_one(
    context: &Context,
    access: &Access,
    id: i64,
    tile: Value,
) -> Result<(), ApiError> {
    if let Some(tile) = tile.get("id") {
        // Here, unlike in a list of changes, a tile that is not there is an error.
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM dashboard_tiles t JOIN dashboards d ON d.id = t.dashboard_id
             WHERE t.team_id = $1 AND d.id = $2 AND t.id = $3 AND d.deleted_at IS NULL)",
        )
        .bind(access.owner)
        .bind(id)
        .bind(tile.as_i64())
        .fetch_one(&context.postgres)
        .await?;
        if !found {
            return Err(ApiError::NotFound);
        }
    }
    let body = Body(Map::from_iter([("tiles".to_owned(), json!([tile]))]));
    change(context, access, id, &body).await
}

/// The tile with this id, or the newest one that fits.
async fn one_tile(
    context: &Context,
    access: &Access,
    id: i64,
    fits: impl Fn(&Value) -> bool,
) -> Result<Json<Value>, ApiError> {
    let mut dashboard = find(&context.postgres, access.owner, id).await?;
    let tiles = dashboard["tiles"].as_array_mut().map(std::mem::take);
    let tiles = tiles.unwrap_or_default().into_iter().filter(fits);
    let tile = tiles.max_by_key(|tile| tile["id"].as_i64());
    tile.map(Json).ok_or(ApiError::NotFound)
}

fn needed(body: &Body, key: &str) -> Result<i64, ApiError> {
    let value = body.0.get(key).and_then(Value::as_i64);
    value.ok_or_else(|| ApiError::invalid(key, "A valid integer is required."))
}

fn text_body(body: &Body) -> Result<Option<String>, ApiError> {
    let text = body.text("body", MAX_TEXT)?;
    if text.as_deref().is_some_and(|text| text.trim().is_empty()) {
        return Err(ApiError::invalid("body", "Text body cannot be empty"));
    }
    Ok(text)
}

/// The fields of a tile that a request for a text can have too.
fn look(body: &Body, tile: &mut Value) {
    for key in ["layouts", "color", "transparent_background"] {
        if let Some(value) = body.0.get(key) {
            tile[key] = value.clone();
        }
    }
}

/// Puts the insight `insight_id` on the dashboard. One that is there already stays as it is.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/add_insight/",
    operation_id = "addInsightToDashboard", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn add_insight(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let insight = needed(&body, "insight_id")?;
    let is_it = |tile: &Value| tile["insight"]["id"] == insight;
    match one_tile(&context, &access, id, is_it).await {
        Err(ApiError::NotFound) => {}
        found => return found,
    }
    change_one(&context, &access, id, json!({"insight": insight})).await?;
    one_tile(&context, &access, id, is_it).await
}

/// Adds the text in `body` as a tile.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/create_text_tile/",
    operation_id = "createDashboardText", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn create_text_tile(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let text = text_body(&body)?;
    let text = text.ok_or_else(|| ApiError::invalid("body", "This field is required."))?;
    let mut tile = json!({"text": {"body": text}});
    look(&body, &mut tile);
    change_one(&context, &access, id, tile).await?;
    let made = one_tile(&context, &access, id, |tile| tile["text"]["body"] == *text).await?;
    Ok((StatusCode::CREATED, made))
}

/// Changes the text tile `tile_id`: `body`, `layouts` and `color`, as far as given.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/update_text_tile/",
    operation_id = "updateDashboardText", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn update_text_tile(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let number = needed(&body, "tile_id")?;
    let before = one_tile(&context, &access, id, |tile| tile["id"] == number).await?;
    if before["text"].is_null() {
        return Err(ApiError::invalid("tile_id", "Tile is not a text tile."));
    }
    let mut tile = json!({"id": number});
    if let Some(text) = text_body(&body)? {
        tile["text"] = json!({"body": text});
    }
    look(&body, &mut tile);
    change_one(&context, &access, id, tile).await?;
    one_tile(&context, &access, id, |tile| tile["id"] == number).await
}

/// Takes the tile `tile_id` off the dashboard. Its insight stays.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/delete_tile/",
    operation_id = "deleteDashboardTile", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 204), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn delete_tile(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let tile = needed(&body, "tile_id")?;
    change_one(&context, &access, id, json!({"id": tile, "deleted": true})).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Places the tiles in `tile_order` one after the other, from the top left. `layout` can give
/// all the same size: `two_column`, `three_column` or `full_width`.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboards/{id}/reorder_tiles/",
    operation_id = "reorderDashboardTiles", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn reorder_tiles(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let order = body.ids("tile_order")?.filter(|order| !order.is_empty());
    let order = order.ok_or_else(|| ApiError::invalid("tile_order", "A list of ids is needed."))?;
    let size = match body.text("layout", 20)?.as_deref() {
        None | Some("" | "preserve") => None,
        Some("two_column") => Some((6, 5)),
        Some("three_column") => Some((4, 5)),
        Some("full_width") => Some((12, 5)),
        Some(_) => return Err(ApiError::invalid("layout", "Not a valid choice.")),
    };
    let dashboard = find(&context.postgres, access.owner, id).await?;
    let tiles = dashboard["tiles"].as_array().cloned().unwrap_or_default();
    let mut changes: Vec<Value> = Vec::new();
    let (mut x, mut y, mut row) = (0, 0, 0);
    let rest = tiles.iter().filter_map(|tile| tile["id"].as_i64());
    let rest = rest
        .filter(|tile| !order.contains(tile))
        .collect::<Vec<_>>();
    for (place, number) in order.iter().chain(&rest).enumerate() {
        if order[..place.min(order.len())].contains(number) {
            let detail = "tile_order must contain unique tile IDs";
            return Err(ApiError::invalid("tile_order", detail));
        }
        let tile = tiles.iter().find(|tile| tile["id"] == *number);
        let mut layouts = tile.ok_or(ApiError::NotFound)?["layouts"].clone();
        let old = |key: &str, max| layouts["sm"][key].as_i64().map(|size| size.clamp(1, max));
        let own = (old("w", 12).unwrap_or(6), old("h", 50).unwrap_or(5));
        // Those that are not in the list keep their size and come last.
        let (w, h) = size.filter(|_| place < order.len()).unwrap_or(own);
        if x + w > 12 {
            (x, y, row) = (0, y + row, 0);
        }
        layouts["sm"] = json!({"x": x, "y": y, "w": w, "h": h});
        changes.push(json!({"id": number, "layouts": layouts}));
        (x, row) = (x + w, row.max(h));
    }
    let body = Body(Map::from_iter([("tiles".to_owned(), changes.into())]));
    change(&context, &access, id, &body).await?;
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
        let copy = copy_row(&mut transaction, access.owner, tile, to, insight).await?;
        // Its place and group mean nothing on the other dashboard, so it goes to the end.
        sqlx::query("UPDATE dashboard_tiles SET layouts = '{}', group_key = NULL WHERE id = $1")
            .bind(copy)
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
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn one_history(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    QueryOf(query): QueryOf<HistoryQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    // Also of a deleted one.
    let exists = "SELECT EXISTS (SELECT FROM dashboards WHERE team_id = $1 AND id = $2)";
    let exists = sqlx::query_scalar(exists).bind(access.owner).bind(id);
    if !exists.fetch_one(&context.postgres).await? {
        return Err(ApiError::NotFound);
    }
    let page = history(&context.postgres, &access, SCOPE, Some(id), &query).await?;
    Ok(Json(page))
}
