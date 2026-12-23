//! If a migration from PostHog is under way: from the first `mirror` or `copy` until
//! the cutover is finished.

use sqlx::{PgConnection, PgExecutor};

/// In a transaction, nobody can open it until that ends.
pub async fn is_open(db: impl PgExecutor<'_>) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT open_since IS NOT NULL FROM migration_state FOR SHARE")
        .fetch_one(db)
        .await
}

/// Can be repeated. Waits while person overrides are being removed.
pub async fn open(db: impl PgExecutor<'_>) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE migration_state SET open_since = coalesce(open_since, now())")
        .execute(db)
        .await?;
    Ok(())
}

/// Needs a transaction. Empties `erased_distinct_ids`, which only a copy needs.
pub async fn close(db: &mut PgConnection) -> Result<(), sqlx::Error> {
    // Waits for deletions that saw it open, so the next statement sees their rows.
    sqlx::query("UPDATE migration_state SET open_since = NULL")
        .execute(&mut *db)
        .await?;
    sqlx::query("DELETE FROM erased_distinct_ids")
        .execute(db)
        .await?;
    Ok(())
}
