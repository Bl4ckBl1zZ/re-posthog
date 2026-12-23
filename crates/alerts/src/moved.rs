//! For the move from PostHog: starts what was copied and has waited.

use chrono::Utc;
use serde_json::Value;
use sqlx::PgConnection;

use crate::detector::Detector;
use crate::subscriptions::{Record, columns};

/// Whether alerts can find unusual values with this `detector_config`.
pub fn knows_detector(config: &Value) -> bool {
    Detector::read(config).is_ok()
}

/// Switches alerts on, which are checked at once. Returns how many.
pub async fn start_alerts(db: &mut PgConnection, ids: &[String]) -> Result<usize, sqlx::Error> {
    let started = sqlx::query(
        "UPDATE alerts SET enabled = true, next_check_at = now(), version = version + 1,
             moved_note = NULL
         WHERE id = ANY($1::text[]::uuid[]) AND NOT enabled",
    );
    let started = started.bind(ids).execute(db).await?;
    Ok(usize::try_from(started.rows_affected()).unwrap_or(0))
}

/// Switches subscriptions on, from their next date in the future: PostHog has sent those
/// before it. Returns how many.
pub async fn start_subscriptions(
    db: &mut PgConnection,
    ids: &[String],
) -> Result<usize, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Waiting {
        #[sqlx(flatten)]
        record: Record,
        timezone: String,
    }
    const FIND: &str = concat!(
        "SELECT ",
        columns!(),
        ", (SELECT timezone FROM teams t WHERE t.id = team_id) AS timezone FROM subscriptions
         WHERE id = ANY($1::text[]::bigint[]) AND NOT enabled AND NOT deleted
             AND (target_type <> 'slack' OR sealed_url IS NOT NULL) FOR UPDATE"
    );
    let waiting: Vec<Waiting> = sqlx::query_as(FIND).bind(ids).fetch_all(&mut *db).await?;
    for Waiting { record, timezone } in &waiting {
        let next = record.rule(timezone).after(Utc::now());
        sqlx::query(
            "UPDATE subscriptions SET enabled = true, next_delivery_date = $2, moved_note = NULL
             WHERE id = $1",
        )
        .bind(record.id)
        .bind(next)
        .execute(&mut *db)
        .await?;
    }
    Ok(waiting.len())
}

/// Switches alerts off, for the way back to PostHog, with a note for the page. Returns those that were on.
pub async fn stop_alerts(
    db: &mut PgConnection,
    ids: &[String],
    note: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE alerts SET enabled = false, version = version + 1, moved_note = $2
         WHERE id = ANY($1::text[]::uuid[]) AND enabled RETURNING id::text",
    )
    .bind(ids)
    .bind(note)
    .fetch_all(db)
    .await
}

/// The same for subscriptions.
pub async fn stop_subscriptions(
    db: &mut PgConnection,
    ids: &[String],
    note: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE subscriptions SET enabled = false, moved_note = $2
         WHERE id = ANY($1::text[]::bigint[]) AND enabled AND NOT deleted RETURNING id::text",
    )
    .bind(ids)
    .bind(note)
    .fetch_all(db)
    .await
}
