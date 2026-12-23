//! What the server was working on when it ended. An exception that ends it would do that again
//! after each start, as the log on the disk still has it.

use std::collections::HashSet;

use app_core::ids::TeamId;
use sqlx::PgPool;
use uuid::Uuid;

/// Starts of the server with the same batch, after which its exceptions are worked on one
/// after the other to find the one to blame. Two can be an update or a power cut.
pub const MANY: i32 = 3;

/// How often this batch was begun, with this time.
pub async fn begin(postgres: &PgPool, team: TeamId, first: Uuid) -> sqlx::Result<i32> {
    sqlx::query_scalar(
        "INSERT INTO error_attempts (team_id, event, is_batch) VALUES ($1, $2, true) \
         ON CONFLICT (team_id, event, is_batch) DO UPDATE SET tries = error_attempts.tries + 1 \
         RETURNING tries",
    )
    .bind(team)
    .bind(first)
    .fetch_one(postgres)
    .await
}

pub async fn end(postgres: &PgPool, team: TeamId, event: Uuid, is_batch: bool) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM error_attempts WHERE team_id = $1 AND event = $2 AND is_batch = $3")
        .bind(team)
        .bind(event)
        .bind(is_batch)
        .execute(postgres)
        .await?;
    Ok(())
}

/// These are not worked on after a restart, unless [`end`] says that all went well.
pub async fn mark(postgres: &PgPool, team: TeamId, events: &[Uuid]) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO error_attempts (team_id, event, is_batch) \
         SELECT $1, event, false FROM unnest($2::uuid[]) AS event ON CONFLICT DO NOTHING",
    )
    .bind(team)
    .bind(events)
    .execute(postgres)
    .await?;
    Ok(())
}

pub async fn marked(
    postgres: &PgPool,
    team: TeamId,
    events: &[Uuid],
) -> sqlx::Result<HashSet<Uuid>> {
    let found: Vec<Uuid> = sqlx::query_scalar(
        "SELECT event FROM error_attempts \
         WHERE team_id = $1 AND event = ANY($2) AND NOT is_batch",
    )
    .bind(team)
    .bind(events)
    .fetch_all(postgres)
    .await?;
    Ok(found.into_iter().collect())
}
