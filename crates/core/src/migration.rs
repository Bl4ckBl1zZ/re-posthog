//! If a migration from PostHog is under way: from the first `mirror` or `copy` until
//! the cutover is finished.

use chrono::{DateTime, Utc};
use sqlx::{AssertSqlSafe, PgConnection, PgExecutor, PgPool};

/// In a transaction, nobody can open it until that ends.
pub async fn is_open(db: impl PgExecutor<'_>) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT open_since IS NOT NULL FROM migration_state FOR SHARE")
        .fetch_one(db)
        .await
}

/// SQL: too much time has passed since the cutover, so deletes are not remembered any more.
const LATE: &str = "CASE WHEN open_since IS NULL AND return_until <= now() \
                    THEN coalesce(forgotten_at, now()) ELSE forgotten_at END";

/// Can be repeated. Waits while person overrides are being removed.
pub async fn open(db: impl PgExecutor<'_>) -> Result<(), sqlx::Error> {
    let sql = format!(
        "UPDATE migration_state SET open_since = coalesce(open_since, now()), forgotten_at = {LATE}"
    );
    sqlx::query(AssertSqlSafe(sql)).execute(db).await?;
    Ok(())
}

/// Days after the cutover in which a way back is prepared for.
pub const RETURN_DAYS: i32 = 30;

/// Can be repeated.
pub async fn close(db: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE migration_state SET open_since = NULL, returned_at = NULL, closed_at = now(), \
         return_until = now() + make_interval(days => $1) \
         WHERE open_since IS NOT NULL",
    )
    .bind(RETURN_DAYS)
    .execute(db)
    .await?;
    Ok(())
}

/// If the distinct ids of what is deleted here must be remembered in `erased_distinct_ids`:
/// while a copy can bring it back, also one after a rollback. In a transaction, nobody can
/// open or close the migration until that ends.
pub async fn remembers_deletes(db: impl PgExecutor<'_>) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT open_since IS NOT NULL OR coalesce(return_until > now(), false) \
         FROM migration_state FOR SHARE",
    )
    .fetch_one(db)
    .await
}

/// Empties `erased_distinct_ids` once no way back is prepared for any more. `now`: the operator
/// gives up the way back, and with it the values that the copy has replaced here. Without that
/// they stay, since nothing else knows them. Returns how many there were, or None if a migration is open or it is
/// too early.
pub async fn forget_deletes(db: &PgPool, now: bool) -> Result<Option<u64>, sqlx::Error> {
    let mut transaction = db.begin().await?;
    // Waits for deletions that still write there.
    let is_over: Option<bool> = sqlx::query_scalar(
        "UPDATE migration_state SET forgotten_at = coalesce(forgotten_at, now()), \
         return_until = least(return_until, now()) \
         WHERE open_since IS NULL AND (return_until <= now() OR $1 AND closed_at IS NOT NULL) \
         RETURNING true",
    )
    .bind(now)
    .fetch_optional(&mut *transaction)
    .await?;
    if is_over.is_none() {
        return Ok(None);
    }
    sqlx::query("DELETE FROM migration_sent_back")
        .execute(&mut *transaction)
        .await?;
    if now {
        sqlx::query("DELETE FROM migration_replaced")
            .execute(&mut *transaction)
            .await?;
    }
    let gone = sqlx::query("DELETE FROM erased_distinct_ids")
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(Some(gone.rows_affected()))
}

/// Persons that were deleted here with their events, if their distinct ids are forgotten: a copy
/// of events could bring some of these back. 0 if there is no such danger.
pub async fn forgotten_deletes(db: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT count(*) FROM person_deletions, migration_state \
         WHERE delete_events AND requested_at <= forgotten_at",
    )
    .fetch_one(db)
    .await
}

/// The operator knows that events of [`forgotten_deletes`] can come back.
pub async fn accept_forgotten(db: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE migration_state SET forgotten_at = NULL")
        .execute(db)
        .await?;
    Ok(())
}

/// The clients go back to the old instance. False if there was no cutover, or the way back has
/// begun already.
pub async fn reopen(db: impl PgExecutor<'_>) -> Result<bool, sqlx::Error> {
    let sql = format!(
        "UPDATE migration_state SET open_since = coalesce(open_since, now()), \
         returned_at = now(), forgotten_at = {LATE} \
         WHERE closed_at IS NOT NULL AND returned_at IS NULL"
    );
    let done = sqlx::query(AssertSqlSafe(sql)).execute(db).await?;
    Ok(done.rows_affected() > 0)
}

/// Since when the clients are back at the old instance, until the next cutover.
pub async fn returned_at(db: impl PgExecutor<'_>) -> Result<Option<DateTime<Utc>>, sqlx::Error> {
    sqlx::query_scalar("SELECT returned_at FROM migration_state")
        .fetch_one(db)
        .await
}
