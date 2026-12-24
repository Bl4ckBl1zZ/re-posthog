//! Webhooks that get the messages of an alert. The paths are PostHog's. There, Slack is
//! an app that is connected to the project; here, it is the address of an incoming webhook.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::alerts::{TAG, find, lock};
use crate::messages::URL_PURPOSE;
use crate::shared::{Input, Params, access, log_change};

const MAX_DESTINATIONS: i64 = 20;
const TYPES: [&str; 4] = ["slack", "discord", "teams", "webhook"];

/// The address is a password for the channel, so it is not shown again.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct AlertDestination {
    id: Uuid,
    /// `slack`, `discord`, `teams` or `webhook`.
    r#type: String,
    enabled: bool,
    hears_firing: bool,
    message_customized: bool,
    hog_function_ids: Vec<Uuid>,
    /// Only the scheme and the host. Without an address, the channel at PostHog.
    webhook_url: String,
    /// It was moved from PostHog and gets nothing until somebody enters an address: add a new
    /// one that `replaces` it.
    needs_address: bool,
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct NewAlertDestination {
    /// `slack`, `discord`, `teams` or `webhook`.
    r#type: String,
    webhook_url: String,
    /// Another one of this alert, which goes away.
    #[serde(default)]
    replaces: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AlertDestinationId {
    id: Uuid,
    hog_function_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DeleteAlertDestinations {
    destination_ids: Vec<Uuid>,
}

/// Checks an address and returns it sealed, with its host.
pub fn seal(context: &Context, attr: &str, address: &str) -> Result<(String, String), ApiError> {
    let url = context.config.network().check(address);
    let url = url.map_err(|error| ApiError::invalid(attr, error))?;
    let host = url.host_str().unwrap_or_default().to_owned();
    Ok((context.secrets.seal_text(URL_PURPOSE, url.as_str()), host))
}

/// Adds one to an alert that nobody else changes meanwhile, or that is new.
pub async fn add(
    db: &mut PgConnection,
    context: &Context,
    access: &TeamAccess,
    alert: Uuid,
    new: &NewAlertDestination,
) -> Result<Uuid, ApiError> {
    if !TYPES.contains(&new.r#type.as_str()) {
        let detail = "Must be slack, discord, teams or webhook.";
        return Err(ApiError::invalid("type", detail));
    }
    let (sealed, host) = seal(context, "webhook_url", &new.webhook_url)?;
    if let Some(old) = new.replaces {
        let gone = sqlx::query("DELETE FROM alert_destinations WHERE alert_id = $1 AND id = $2")
            .bind(alert)
            .bind(old)
            .execute(&mut *db)
            .await?;
        if gone.rows_affected() == 0 {
            let detail = "This alert has no such destination.";
            return Err(ApiError::invalid("replaces", detail));
        }
    }
    let count = "SELECT count(*) FROM alert_destinations WHERE alert_id = $1";
    let count: i64 = sqlx::query_scalar(count)
        .bind(alert)
        .fetch_one(&mut *db)
        .await?;
    if count >= MAX_DESTINATIONS {
        let detail = format!("An alert has at most {MAX_DESTINATIONS} destinations.");
        return Err(ApiError::invalid("type", detail));
    }
    let id = sqlx::query_scalar(
        "INSERT INTO alert_destinations (alert_id, type, sealed_url, host, created_by)
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(alert)
    .bind(&new.r#type)
    .bind(sealed)
    .bind(host)
    .bind(access.user_id)
    .fetch_one(db)
    .await?;
    Ok(id)
}

#[utoipa::path(get, path = "/api/projects/{project_id}/alerts/{id}/destinations/", tag = TAG,
    operation_id = "listAlertDestinations",
    params(("project_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = Vec<AlertDestination>), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, Uuid)>,
) -> Result<Json<Vec<AlertDestination>>, ApiError> {
    let access = access(&context, &headers, team, Scope::read("alert")).await?;
    find(&context, &access.team, id).await?;
    let found = sqlx::query_as(
        "SELECT id, type, true AS enabled, true AS hears_firing, false AS message_customized,
             '{}'::uuid[] AS hog_function_ids, sealed_url IS NULL AS needs_address,
             CASE WHEN sealed_url IS NULL THEN host ELSE 'https://' || host END AS webhook_url
         FROM alert_destinations WHERE alert_id = $1 ORDER BY created_at, id",
    )
    .bind(id)
    .fetch_all(&context.postgres);
    Ok(Json(found.await?))
}

#[utoipa::path(post, path = "/api/projects/{project_id}/alerts/{id}/destinations/", tag = TAG,
    operation_id = "createAlertDestination",
    params(("project_id" = i64, Path), ("id" = Uuid, Path)), request_body = NewAlertDestination,
    responses((status = 201, body = AlertDestinationId), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn create(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, Uuid)>,
    Input(new): Input<NewAlertDestination>,
) -> Result<(StatusCode, Json<AlertDestinationId>), ApiError> {
    let access = access(&context, &headers, team, Scope::write("alert")).await?;
    let mut db = context.postgres.begin().await?;
    let alert = lock(&mut db, access.team.id, id).await?;
    let destination = add(&mut db, &context, &access, id, &new).await?;
    let (scope, item) = ("AlertConfiguration", id.to_string());
    log_change(&mut db, &access, scope, &item, "updated", &alert.name).await?;
    db.commit().await?;
    let created = AlertDestinationId {
        id: destination,
        hog_function_ids: vec![],
    };
    Ok((StatusCode::CREATED, Json(created)))
}

/// The same under PostHog's path for addresses.
#[utoipa::path(post, path = "/api/projects/{project_id}/alerts/{id}/destinations/webhook/",
    tag = TAG, operation_id = "createAlertWebhook",
    params(("project_id" = i64, Path), ("id" = Uuid, Path)), request_body = NewAlertDestination,
    responses((status = 201, body = AlertDestinationId), (status = 400, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn create_for_url(
    context: State<Context>,
    headers: HeaderMap,
    params: Params<(i64, Uuid)>,
    input: Input<NewAlertDestination>,
) -> Result<(StatusCode, Json<AlertDestinationId>), ApiError> {
    create(context, headers, params, input).await
}

#[utoipa::path(post, path = "/api/projects/{project_id}/alerts/{id}/destinations/delete/",
    tag = TAG, operation_id = "deleteAlertDestinations",
    params(("project_id" = i64, Path), ("id" = Uuid, Path)),
    request_body = DeleteAlertDestinations,
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    headers: HeaderMap,
    Params((team, id)): Params<(i64, Uuid)>,
    Input(body): Input<DeleteAlertDestinations>,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, Scope::write("alert")).await?;
    let mut db = context.postgres.begin().await?;
    let alert = lock(&mut db, access.team.id, id).await?;
    let deleted =
        sqlx::query("DELETE FROM alert_destinations WHERE alert_id = $1 AND id = ANY($2)")
            .bind(id)
            .bind(&body.destination_ids)
            .execute(&mut *db)
            .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let (scope, item) = ("AlertConfiguration", id.to_string());
    log_change(&mut db, &access, scope, &item, "updated", &alert.name).await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
