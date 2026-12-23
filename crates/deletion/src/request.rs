//! Asking for a deletion, and taking it back.

use app_core::error::ApiError;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

/// Until the data goes.
const GRACE: &str = "24 hours";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Organization(Uuid),
    Project(i64),
    Team(i64),
}

impl What {
    fn kind(self) -> &'static str {
        match self {
            Self::Organization(_) => "organization",
            Self::Project(_) => "project",
            Self::Team(_) => "team",
        }
    }

    fn target(self) -> String {
        match self {
            Self::Organization(id) => id.to_string(),
            Self::Project(id) | Self::Team(id) => id.to_string(),
        }
    }
}

/// The table of `kind`. The only way a name gets into a statement here.
pub(crate) fn table(kind: &str) -> &'static str {
    match kind {
        "organization" => "organizations",
        "project" => "projects",
        _ => "teams",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DataDeletionState)]
pub enum State {
    /// Can be cancelled.
    Waiting,
    Running,
    /// Nothing is left. Files of recordings follow within 7 days.
    Done,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
#[schema(as = DataDeletion)]
pub struct Deletion {
    pub id: i64,
    /// `organization`, `project` or `team`, which is an environment.
    pub kind: String,
    /// The id of what is deleted.
    pub target: String,
    pub name: String,
    pub project_ids: Vec<i64>,
    pub team_ids: Vec<i64>,
    /// Id of the user who asked.
    pub requested_by: Option<i64>,
    pub requested_at: DateTime<Utc>,
    /// When the data goes, or a little later.
    pub due_at: DateTime<Utc>,
    pub state: State,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// Marks it as deleted. Call it in the transaction that checked the access, and with a
/// lock on the row. Asking again changes nothing. `NotFound` if it does not exist, and
/// `Conflict` for the first environment of a project that has others.
pub async fn request(
    db: &mut PgConnection,
    what: What,
    user: Option<i64>,
) -> Result<Deletion, ApiError> {
    let (kind, target) = (what.kind(), what.target());
    if kind == "team" && others_need(db, &target).await? {
        let detail = "The dashboards, insights and other things of the whole project are kept \
            with its first environment, so this one cannot be deleted alone. Delete the whole \
            project instead.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let mark = format!(
        "UPDATE {} SET deletion_requested_at = coalesce(deletion_requested_at, now())
         WHERE id::text = $1 RETURNING name",
        table(kind)
    );
    let mark = match what {
        // By the index.
        What::Organization(_) => mark.replace("id::text = $1", "id = $1::uuid"),
        _ => mark.replace("id::text = $1", "id = $1::bigint"),
    };
    let name: Option<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(mark))
        .bind(&target)
        .fetch_optional(&mut *db)
        .await?;
    let name = name.ok_or(ApiError::NotFound)?;
    let (projects, teams) = members(db, kind, &target).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO data_deletions
             (kind, target, name, project_ids, team_ids, requested_by, due_at)
         VALUES ($1, $2, $3, $4, $5, $6, now() + interval '{GRACE}')
         ON CONFLICT (kind, target) WHERE state IN ('waiting', 'running') DO NOTHING"
    )))
    .bind(kind)
    .bind(&target)
    .bind(name)
    .bind(projects)
    .bind(teams)
    .bind(user)
    .execute(&mut *db)
    .await?;
    let found = sqlx::query_as(
        "SELECT * FROM data_deletions
         WHERE kind = $1 AND target = $2 AND state IN ('waiting', 'running')",
    );
    let found = found.bind(kind).bind(target).fetch_one(&mut *db).await?;
    Ok(found)
}

/// If it is the first environment of a project that still has others. Dashboards and
/// insights of all of them have its id: see `access` in `crates/product/src/http.rs`,
/// which must find the same one. The project cannot get another one until the
/// transaction ends.
pub(crate) async fn others_need(db: &mut PgConnection, team: &str) -> sqlx::Result<bool> {
    let project: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM projects
         WHERE id = (SELECT project_id FROM teams WHERE id::text = $1) FOR UPDATE",
    )
    .bind(team)
    .fetch_optional(&mut *db)
    .await?;
    let teams: Vec<String> = sqlx::query_scalar(
        "SELECT id::text FROM teams WHERE project_id = $1 ORDER BY id <> project_id, id",
    )
    .bind(project)
    .fetch_all(db)
    .await?;
    Ok(teams.len() > 1 && teams[0] == team)
}

/// Its projects and teams now. None if it is gone. For a team, the project stays.
pub(crate) async fn members(
    db: &mut PgConnection,
    kind: &str,
    target: &str,
) -> sqlx::Result<(Vec<i64>, Vec<i64>)> {
    let projects: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM projects
         WHERE $1 = 'organization' AND organization_id::text = $2
             OR $1 = 'project' AND id::text = $2 ORDER BY id",
    )
    .bind(kind)
    .bind(target)
    .fetch_all(&mut *db)
    .await?;
    let teams: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM teams
         WHERE project_id = ANY($3) OR $1 = 'team' AND id::text = $2 ORDER BY id",
    )
    .bind(kind)
    .bind(target)
    .bind(&projects)
    .fetch_all(&mut *db)
    .await?;
    Ok((projects, teams))
}

/// Brings everything back, unless the data is being deleted already.
pub(crate) async fn cancel(db: &mut PgConnection, id: i64) -> Result<Deletion, ApiError> {
    let found: Option<Deletion> =
        sqlx::query_as("SELECT * FROM data_deletions WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *db)
            .await?;
    let found = found.ok_or(ApiError::NotFound)?;
    match found.state {
        State::Waiting => {}
        State::Cancelled => return Ok(found),
        State::Running | State::Done => {
            let detail = "The data is already being deleted.";
            return Err(ApiError::Conflict(detail.into()));
        }
    }
    let unmark = format!(
        "UPDATE {} SET deletion_requested_at = NULL WHERE id::text = $1",
        table(&found.kind)
    );
    sqlx::query(sqlx::AssertSqlSafe(unmark))
        .bind(&found.target)
        .execute(&mut *db)
        .await?;
    let cancelled = sqlx::query_as(
        "UPDATE data_deletions SET state = 'cancelled', finished_at = now()
         WHERE id = $1 RETURNING *",
    );
    Ok(cancelled.bind(id).fetch_one(&mut *db).await?)
}
