//! If a migration from PostHog is under way: from the first `mirror` or `copy` until
//! the cutover is finished.

use sqlx::PgExecutor;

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

pub async fn close(db: impl PgExecutor<'_>) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE migration_state SET open_since = NULL")
        .execute(db)
        .await?;
    Ok(())
}
