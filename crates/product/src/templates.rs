//! Templates of dashboards: a few of our own, and those that a project keeps.

use std::sync::LazyLock;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::http::{Access, Body, Params, access, add, user_json};

const TAG: &str = "dashboards";
const READ: Scope = Scope::read("dashboard_template");
const WRITE: Scope = Scope::write("dashboard_template");

pub fn routes() -> OpenApiRouter<Context> {
    let router = add(OpenApiRouter::new(), routes!(list, create));
    add(add(router, routes!(update, delete)), routes!(copy))
}

fn series(event: &str, math: &str) -> Value {
    json!([{"kind": "EventsNode", "event": event, "math": math}])
}

fn tile(name: &str, description: &str, place: [u8; 4], source: Value) -> Value {
    let [x, y, w, h] = place;
    json!({"type": "INSIGHT", "name": name, "description": description,
        "query": {"kind": "InsightVizNode", "source": source},
        "layouts": {"sm": {"x": x, "y": y, "w": w, "h": h}}})
}

static OWN: LazyLock<Vec<Value>> = LazyLock::new(|| {
    let pageview = "$pageview";
    let trends = |math: &str, interval: &str, from: &str, filter: Value| {
        json!({"kind": "TrendsQuery", "version": 4, "series": series(pageview, math),
            "interval": interval, "dateRange": {"date_from": from}, "trendsFilter": filter})
    };
    let by = |property: &str, kind: &str| {
        let mut query = trends("dau", "day", "-7d", json!({"display": "ActionsBarValue"}));
        query["breakdownFilter"] = json!({"breakdown": property, "breakdown_type": kind});
        query
    };
    let retention = json!({"kind": "RetentionQuery", "version": 2, "retentionFilter": {
        "period": "Week", "totalIntervals": 8, "retentionType": "retention_first_time",
        "targetEntity": {"id": "$pageview", "name": "$pageview", "type": "events"},
        "returningEntity": {"id": "$pageview", "name": "$pageview", "type": "events"}}});
    let lifecycle = json!({"kind": "LifecycleQuery", "version": 2, "interval": "week",
        "dateRange": {"date_from": "-30d"}, "series": series(pageview, "total")});
    let mut signup = trends("dau", "day", "-30d", json!({}));
    signup["series"] = json!(["{SIGN_UP}"]);
    let funnel = json!({"kind": "FunnelsQuery", "version": 2,
        "series": ["{SIGN_UP}", "{KEY_ACTION}"], "dateRange": {"date_from": "-30d"},
        "funnelsFilter": {"funnelVizType": "steps"}});
    let entry = |id: &str, name: &str, default: &str, description: &str| {
        json!({"id": id, "name": name, "type": "event", "required": true,
            "description": description,
            "default": {"kind": "EventsNode", "event": default, "math": "dau"}})
    };
    let template = |name: &str, description: &str, variables: Value, tiles: Vec<Value>| {
        json!({"id": Uuid::new_v5(&Uuid::NAMESPACE_OID, name.as_bytes()), "template_name": name,
            "dashboard_description": description, "dashboard_filters": {}, "tags": [],
            "variables": variables, "tiles": tiles, "scope": "global", "created_by": null,
            "is_own": false})
    };
    vec![
        template(
            "Product overview",
            "How many people use your product, and whether they come back.",
            json!([]),
            vec![
                tile(
                    "Daily active users",
                    "People who opened a page, by day.",
                    [0, 0, 6, 5],
                    trends("dau", "day", "-30d", json!({})),
                ),
                tile(
                    "Weekly active users",
                    "People who opened a page, by week.",
                    [6, 0, 6, 5],
                    trends("dau", "week", "-90d", json!({})),
                ),
                tile(
                    "Retention",
                    "People who came back in the weeks after their first visit.",
                    [0, 5, 6, 5],
                    retention,
                ),
                tile(
                    "Growth",
                    "New, returning, resurrected and dormant people.",
                    [6, 5, 6, 5],
                    lifecycle,
                ),
            ],
        ),
        template(
            "Website traffic",
            "Visitors, page views, and where they come from.",
            json!([]),
            vec![
                tile(
                    "Visitors",
                    "",
                    [0, 0, 3, 3],
                    trends("dau", "day", "-7d", json!({"display": "BoldNumber"})),
                ),
                tile(
                    "Page views",
                    "",
                    [3, 0, 9, 3],
                    trends("total", "day", "-30d", json!({})),
                ),
                tile("Top pages", "", [0, 3, 6, 5], by("$pathname", "event")),
                tile(
                    "Referrers",
                    "",
                    [6, 3, 6, 5],
                    by("$referring_domain", "event"),
                ),
                tile(
                    "Countries",
                    "",
                    [0, 8, 6, 5],
                    by("$geoip_country_name", "event"),
                ),
                tile("Devices", "", [6, 8, 6, 5], by("$device_type", "event")),
            ],
        ),
        template(
            "Activation",
            "How many people sign up, and how many get to what matters.",
            json!([
                entry(
                    "SIGN_UP",
                    "Sign-up",
                    "$pageview",
                    "The event of a new account."
                ),
                entry(
                    "KEY_ACTION",
                    "Key action",
                    "$autocapture",
                    "What people do once they get value from the product."
                ),
            ]),
            vec![
                tile("Sign-ups", "", [0, 0, 6, 5], signup),
                tile("From sign-up to the key action", "", [6, 0, 6, 5], funnel),
            ],
        ),
    ]
});

const STORED: &str = concat!(
    "SELECT jsonb_build_object('id', t.id, 'template_name', t.name, ",
    "'dashboard_description', t.description, 'dashboard_filters', t.filters, 'tags', t.tags, ",
    "'variables', t.variables, 'tiles', t.tiles, 'scope', t.scope, ",
    // Only its own project can change it.
    "'is_own', t.team_id = $1, 'customization', t.customization, 'created_at', t.created_at, ",
    "'created_by', ",
    user_json!("t.created_by"),
    ") FROM dashboard_templates t WHERE (t.team_id = $1 OR t.scope = 'organization' ",
    // Not those of a project that was deleted.
    "AND t.team_id IN (SELECT other.id FROM live_teams other JOIN live_teams this ",
    "ON this.organization_id = other.organization_id WHERE this.id = $1)) ",
    "AND ($2::text IS NULL OR t.name = $2 OR t.id::text = $2) ",
    "ORDER BY t.id::text <> $2, t.team_id <> $1, lower(t.name), t.id"
);

/// A name that is not empty.
fn name_of(body: &Body) -> Result<Option<String>, ApiError> {
    let name = body.text("template_name", 400)?;
    match name.map(|name| name.trim().to_owned()) {
        Some(name) if name.is_empty() => Err(ApiError::invalid(
            "template_name",
            "This field may not be blank.",
        )),
        name => Ok(name),
    }
}

fn scope_of(body: &Body) -> Result<Option<String>, ApiError> {
    let scope = body.text("scope", 20)?;
    match scope.as_deref() {
        None | Some("team" | "organization") => Ok(scope),
        Some(_) => Err(ApiError::invalid("scope", "Not a valid choice.")),
    }
}

/// By name or id. Those of the project come first.
pub async fn find(postgres: &PgPool, access: &Access, name: &str) -> Result<Value, ApiError> {
    let own: Option<Value> = sqlx::query_scalar(STORED)
        .bind(access.owner)
        .bind(name)
        .fetch_optional(postgres)
        .await?;
    let ours = || {
        OWN.iter()
            .find(|t| t["template_name"] == name || t["id"] == name)
    };
    own.or_else(|| ours().cloned())
        .ok_or_else(|| ApiError::invalid("use_template", "There is no such template."))
}

/// The tiles with an event in each place such as `"{SIGN_UP}"`: the chosen one, or the
/// default of the variable.
pub fn fill(template: &Value, chosen: &Value) -> Vec<Value> {
    fn replace(value: &mut Value, variables: &[(String, Value)]) {
        match value {
            Value::String(text) => {
                if let Some((_, new)) = variables.iter().find(|(name, _)| name == text) {
                    *value = new.clone();
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| replace(item, variables)),
            Value::Object(map) => map.values_mut().for_each(|item| replace(item, variables)),
            _ => {}
        }
    }
    let variables: Vec<_> = template["variables"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|variable| {
            let id = variable["id"].as_str()?;
            let own = chosen.get(id).filter(|own| own.is_object());
            let value = own.unwrap_or(&variable["default"]).clone();
            Some((format!("{{{id}}}"), value))
        })
        .collect();
    let mut tiles = template["tiles"].as_array().cloned().unwrap_or_default();
    tiles.iter_mut().for_each(|tile| replace(tile, &variables));
    tiles
}

/// All templates that this project can use.
#[utoipa::path(get, path = "/api/projects/{team_id}/dashboard_templates/",
    operation_id = "listDashboardTemplates", tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let stored: Vec<Value> = sqlx::query_scalar(STORED)
        .bind(access.owner)
        .bind(None::<String>)
        .fetch_all(&context.postgres)
        .await?;
    let all: Vec<_> = stored.into_iter().chain(OWN.iter().cloned()).collect();
    Ok(Json(
        json!({"count": all.len(), "next": null, "previous": null, "results": all}),
    ))
}

/// Keeps a template for this project.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboard_templates/",
    operation_id = "createDashboardTemplate", tag = TAG, params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let name = name_of(&body)?;
    let name =
        name.ok_or_else(|| ApiError::invalid("template_name", "This field is required."))?;
    let list = |key: &str| match body.0.get(key) {
        None | Some(Value::Null) => Ok(json!([])),
        Some(list @ Value::Array(items)) if items.len() <= 300 => Ok(list.clone()),
        Some(_) => Err(ApiError::invalid(key, "A list is needed.")),
    };
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO dashboard_templates
            (team_id, name, description, tags, filters, variables, tiles, created_by,
             customization, scope)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, coalesce($10, 'team')) RETURNING id",
    )
    .bind(access.owner)
    .bind(name)
    .bind(
        body.text("dashboard_description", 10_000)?
            .unwrap_or_default(),
    )
    .bind(body.tags()?.unwrap_or_default())
    .bind(body.object("dashboard_filters")?.unwrap_or(json!({})))
    .bind(list("variables")?)
    .bind(list("tiles")?)
    .bind(access.user)
    .bind(body.object("customization")?.unwrap_or(json!({})))
    .bind(scope_of(&body)?)
    .fetch_one(&context.postgres)
    .await?;
    let template = find(&context.postgres, &access, &id.to_string()).await?;
    Ok((StatusCode::CREATED, Json(template)))
}

/// Changes the name, the description, the tags, the variables or who can use it: `scope` is
/// `team` or `organization`. Only from the project that has the template.
#[utoipa::path(patch, path = "/api/projects/{team_id}/dashboard_templates/{id}/",
    operation_id = "updateDashboardTemplate", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let variables = match body.0.get("variables") {
        None | Some(Value::Null) => None,
        Some(list @ Value::Array(items)) if items.len() <= 300 => Some(list.clone()),
        Some(_) => return Err(ApiError::invalid("variables", "A list is needed.")),
    };
    let done = sqlx::query(
        "UPDATE dashboard_templates SET name = coalesce($3, name),
            description = coalesce($4, description), tags = coalesce($5, tags),
            scope = coalesce($6, scope), variables = coalesce($7, variables)
         WHERE team_id = $1 AND id = $2",
    )
    .bind(access.owner)
    .bind(id)
    .bind(name_of(&body)?)
    .bind(body.text("dashboard_description", 10_000)?)
    .bind(body.tags()?)
    .bind(scope_of(&body)?)
    .bind(variables)
    .execute(&context.postgres)
    .await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(Json(
            find(&context.postgres, &access, &id.to_string()).await?,
        )),
    }
}

/// Puts a copy into the project `to_project`, the id of an environment. The caller needs the
/// right to write there too.
#[utoipa::path(post, path = "/api/projects/{team_id}/dashboard_templates/{id}/copy/",
    operation_id = "copyDashboardTemplate", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)), request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
async fn copy(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let from = access(&context, &headers, team, WRITE).await?;
    let to = body.0.get("to_project").and_then(Value::as_i64);
    let is_there: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM dashboard_templates WHERE team_id = $1 AND id = $2)",
    )
    .bind(from.owner)
    .bind(id)
    .fetch_one(&context.postgres)
    .await?;
    if !is_there {
        return Err(ApiError::NotFound);
    }
    let to = to.ok_or_else(|| ApiError::invalid("to_project", "A project is needed."))?;
    let to = access(&context, &headers, to, WRITE).await?;
    let made: Uuid = sqlx::query_scalar(
        "INSERT INTO dashboard_templates
            (team_id, name, description, tags, filters, variables, tiles, customization,
             created_by)
         SELECT $2, name, description, tags, filters, variables, tiles, customization, $3
         FROM dashboard_templates WHERE id = $1 RETURNING id",
    )
    .bind(id)
    .bind(to.owner)
    .bind(to.user)
    .fetch_one(&context.postgres)
    .await?;
    let made = find(&context.postgres, &to, &made.to_string()).await?;
    Ok((StatusCode::CREATED, Json(made)))
}

/// Deletes a template of this project. Dashboards made from it stay.
#[utoipa::path(delete, path = "/api/projects/{team_id}/dashboard_templates/{id}/",
    operation_id = "deleteDashboardTemplate", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let done = sqlx::query("DELETE FROM dashboard_templates WHERE team_id = $1 AND id = $2")
        .bind(access.owner)
        .bind(id)
        .execute(&context.postgres)
        .await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}
