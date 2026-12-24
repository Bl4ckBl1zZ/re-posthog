mod data;
mod playlists;
mod recordings;
mod session;
mod sharing;
mod views;

use app_core::activity::{self, Entry};
use app_core::auth::{Scope, TeamAccess};
use app_core::clickhouse::{self, Statement};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::http::with_slash;
use app_core::ids::TeamId;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::PgConnection;
use tokio::sync::Semaphore;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::store::{self, Sessions};

pub use recordings::delete_recordings;
pub use views::forget as forget_views;

const READ: Scope = Scope::read("session_recording");
const WRITE: Scope = Scope::write("session_recording");
/// For what comments say about recordings.
const READ_COMMENT: Scope = Scope::read("comment");
const READ_PLAYLIST: Scope = Scope::read("session_recording_playlist");
const WRITE_PLAYLIST: Scope = Scope::write("session_recording_playlist");

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    let endpoints = [
        routes!(recordings::list),
        routes!(recordings::get, recordings::delete),
        routes!(recordings::bulk_delete),
        routes!(views::mark),
        routes!(views::exist),
        routes!(views::live),
        routes!(views::properties),
        routes!(data::blocks),
        routes!(data::snapshots),
        routes!(session::events),
        routes!(session::console),
        routes!(sharing::show, sharing::change),
        routes!(sharing::renew),
        routes!(sharing::shared),
        routes!(sharing::shared_blocks),
        routes!(sharing::shared_snapshots),
        routes!(playlists::list, playlists::create),
        routes!(playlists::get, playlists::update, playlists::delete),
        routes!(playlists::recordings),
        routes!(playlists::add, playlists::remove),
        routes!(playlists::add_many),
        routes!(playlists::remove_many),
        routes!(playlists::built_in),
        routes!(playlists::built_in_recordings),
    ];
    let router = endpoints.into_iter().fold(OpenApiRouter::new(), with_slash);
    router.layer(axum::middleware::from_fn(app_core::http::weigh_json))
}

/// The most that one answer of the database can have, since anybody can send long texts.
const MAX_ANSWER: u64 = 32 * 1024 * 1024;

const TOO_LARGE: &str = "too_large";

/// Queries that run at the same time, for all projects. Others wait.
static ROOM: Semaphore = Semaphore::const_new(4);

async fn rows<T: DeserializeOwned>(statement: Statement<'_>) -> Result<Vec<T>, ApiError> {
    let _turn = clickhouse::turn(&ROOM).await?;
    let statement = statement.max_answer(MAX_ANSWER);
    statement.rows().await.map_err(query_failed)
}

fn query_failed(error: clickhouse::Error) -> ApiError {
    match error {
        // The answer is longer than `MAX_ANSWER`.
        clickhouse::Error::Rejected { code: 396, .. } => ApiError::Invalid {
            code: TOO_LARGE,
            detail: "The texts are too long for one page. Ask for fewer.".into(),
            attr: None,
        },
        error if error.is_temporary() => {
            tracing::warn!(%error, "a query on recordings failed");
            ApiError::Unavailable("The query took too long or the database is busy.".into())
        }
        clickhouse::Error::TooLarge => ApiError::Invalid {
            code: "too_large",
            detail: "The filters have too many values.".into(),
            attr: None,
        },
        error => ApiError::internal(error),
    }
}

/// The rows of a deleted recording can stay for a moment.
async fn check_not_deleted(
    context: &Context,
    team: TeamId,
    session_id: &str,
) -> Result<(), ApiError> {
    check_id(session_id)?;
    let ids = [session_id.to_owned()].into();
    let deleted = store::deleted(context, &Sessions::from([(team, ids)])).await?;
    if deleted.is_empty() {
        Ok(())
    } else {
        Err(ApiError::NotFound)
    }
}

/// Nothing has NUL in its id, and Postgres would fail on it.
fn check_id(id: &str) -> Result<(), ApiError> {
    if id.contains('\0') {
        Err(ApiError::NotFound)
    } else {
        Ok(())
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
