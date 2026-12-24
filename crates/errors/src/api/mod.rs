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

use crate::rules::can_see;

const READ: Scope = Scope::read("error_tracking");
const WRITE: Scope = Scope::write("error_tracking");

pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .routes(routes!(queries::list))
        .routes(routes!(queries::numbers))
        .routes(routes!(queries::events))
        .routes(routes!(queries::breakdown))
        .routes(routes!(queries::test_rule))
        .routes(routes!(issues::get, issues::update))
        .routes(routes!(issues::assign))
        .routes(routes!(issues::merge))
        .routes(routes!(issues::split))
        .routes(routes!(issues::add_link))
        .routes(routes!(issues::remove_link))
        .routes(routes!(issues::bulk))
        .routes(routes!(issues::frames))
        .routes(routes!(issues::tags))
        .routes(routes!(rules::list, rules::create))
        .routes(routes!(rules::update, rules::delete))
        .routes(routes!(rules::reorder))
        .routes(routes!(rules::delete_many))
        .routes(routes!(spikes::get, spikes::update))
        .routes(routes!(spikes::events))
        .routes(routes!(releases::list, releases::create))
        .routes(routes!(releases::by_hash))
        .routes(routes!(symbols::list))
        .routes(routes!(symbols::delete_many))
        .routes(routes!(symbols::get, symbols::delete))
        .routes(routes!(symbols::check))
        .routes(routes!(symbols::start))
        .routes(routes!(symbols::finish))
        .routes(routes!(symbols::download))
        .layer(axum::middleware::from_fn(app_core::http::weigh_json))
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

/// Things to delete together.
#[derive(Debug, serde::Deserialize, utoipa::ToSchema)]
pub struct ErrorItemIds {
    /// Up to 1000. Those that are gone already do not matter.
    ids: Vec<uuid::Uuid>,
}

impl ErrorItemIds {
    fn read(body: Body<Self>) -> Result<Vec<uuid::Uuid>, ApiError> {
        let ids = read_body(body)?.ids;
        match ids.len() {
            1..=1000 => Ok(ids),
            _ => Err(ApiError::invalid("ids", "Pick 1 to 1000.")),
        }
    }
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
    let can_see = sqlx::query_scalar(concat!("SELECT ", can_see!("$2")));
    let can_see = can_see.bind(team).bind(user);
    match can_see.fetch_one(&context.postgres).await? {
        true => Ok(()),
        false => Err(ApiError::invalid(
            "assignee",
            "This person cannot see the project.",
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
