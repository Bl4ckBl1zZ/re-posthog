//! The endpoints of error tracking. All are below `/api/projects/{team_id}`.

pub mod issues;
mod queries;
mod releases;
mod rules;
mod spikes;
mod symbols;

use app_core::activity::{self, Entry};
use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use serde_json::Value;
use sqlx::PgConnection;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

const READ: Scope = Scope::read("error_tracking");
const WRITE: Scope = Scope::write("error_tracking");

pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .routes(routes!(queries::list))
        .routes(routes!(queries::numbers))
        .routes(routes!(queries::events))
        .routes(routes!(issues::get, issues::update))
        .routes(routes!(issues::assign))
        .routes(routes!(issues::merge))
        .routes(routes!(issues::split))
        .routes(routes!(issues::bulk))
        .routes(routes!(issues::frames))
        .routes(routes!(issues::tags))
        .routes(routes!(rules::list, rules::create))
        .routes(routes!(rules::update, rules::delete))
        .routes(routes!(rules::reorder))
        .routes(routes!(spikes::get, spikes::update))
        .routes(routes!(releases::list, releases::create))
        .routes(routes!(releases::by_hash))
        .routes(routes!(symbols::list))
        .routes(routes!(symbols::get, symbols::delete))
        .routes(routes!(symbols::check))
        .routes(routes!(symbols::start))
        .routes(routes!(symbols::finish))
        .routes(routes!(symbols::download))
        .merge(symbols::files())
}

type Body<T> = Result<Json<T>, JsonRejection>;

fn read_body<T>(body: Body<T>) -> Result<T, ApiError> {
    let body = body.map_err(|error| ApiError::Invalid {
        code: "invalid_input",
        detail: error.body_text(),
        attr: None,
    })?;
    Ok(body.0)
}

/// For lists in pages.
fn page(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    (
        limit.unwrap_or(100).clamp(1, 1000),
        offset.unwrap_or(0).max(0),
    )
}

fn check_text(attr: &str, text: &str, most: usize) -> Result<(), ApiError> {
    if text.contains('\0') {
        return Err(ApiError::invalid(attr, "NUL is not allowed."));
    }
    if text.chars().count() > most {
        return Err(ApiError::invalid(
            attr,
            format!("At most {most} characters."),
        ));
    }
    Ok(())
}

/// People who can see the project.
async fn check_assignee(context: &Context, team: TeamId, user: i64) -> Result<(), ApiError> {
    let is_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM organization_members m \
             JOIN projects p ON p.organization_id = m.organization_id \
             JOIN teams t ON t.project_id = p.id WHERE t.id = $1 AND m.user_id = $2)",
    )
    .bind(team)
    .bind(user)
    .fetch_one(&context.postgres)
    .await?;
    match is_member {
        true => Ok(()),
        false => Err(ApiError::invalid(
            "assignee",
            "This person is not a member.",
        )),
    }
}

/// Adds to the activity log. `detail` has ids and names of fields, never values.
async fn record(
    transaction: &mut PgConnection,
    access: &TeamAccess,
    (scope, item): (&str, &str),
    action: &str,
    detail: Value,
) -> sqlx::Result<()> {
    let entry = Entry {
        organization: access.team.organization_id,
        team: Some(access.team.id),
        user: access.user_id,
        scope,
        item,
        action,
        detail,
    };
    activity::record(transaction, entry).await
}
