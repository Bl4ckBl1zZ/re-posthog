//! What sends messages by itself waits until the cutover. Until then the old instance
//! sends them, and nobody shall get one twice.

use serde_json::json;
use sqlx::PgPool;

use super::CopyError;
use super::tables::one;
use super::write::{PLAIN, Row, Target};

/// Shown at everything that waits.
pub const REASON: &str = "It waits for the end of the migration, since the old instance still \
                          sends the same. `migrate cutover --finish` starts it.";
/// For the notes.
pub const NOTE: &str = "are switched off until the end of the migration, since the old instance \
                        still sends them. `migrate cutover --finish` starts them";

/// The entity that remembers what is on at the source.
pub const fn target(entity: &'static str) -> Target {
    Target {
        entity,
        table: "migration_paused",
        key: &["what", "id"],
        ..PLAIN
    }
}

pub fn row(what: &str, id: &str) -> Vec<Row> {
    one(json!({"what": what, "id": id}))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Started {
    pub alerts: usize,
    pub subscriptions: usize,
    pub destinations: usize,
}

/// Ends the migration and starts what waited for it, both or neither. Can be repeated.
pub async fn start(pool: &PgPool) -> Result<Started, CopyError> {
    let mut db = pool.begin().await?;
    let waiting: Vec<(String, String)> = sqlx::query_as(
        "UPDATE migration_paused SET started_at = now() WHERE started_at IS NULL \
         RETURNING what, id",
    )
    .fetch_all(&mut *db)
    .await?;
    let of = |table: &str| {
        let ids = waiting.iter().filter(|(what, _)| what == table);
        ids.map(|(_, id)| id.clone()).collect::<Vec<_>>()
    };
    let alerts = app_alerts::start_alerts(&mut db, &of("alerts")).await?;
    let subscriptions = app_alerts::start_subscriptions(&mut db, &of("subscriptions")).await?;
    // With another note somebody has to finish it first. Without any, somebody has already decided about it here.
    let destinations = sqlx::query(
        "UPDATE destinations SET enabled = true, moved_note = NULL, updated_at = now() \
         WHERE id = ANY($1::text[]::uuid[]) AND NOT enabled AND deleted_at IS NULL \
         AND moved_note = $2",
    )
    .bind(of("destinations"))
    .bind(REASON)
    .execute(&mut *db)
    .await?;
    app_core::migration::close(&mut db).await?;
    db.commit().await?;
    Ok(Started {
        alerts,
        subscriptions,
        destinations: usize::try_from(destinations.rows_affected()).unwrap_or(0),
    })
}

/// `C0123|#general` as `#general`: how PostHog keeps a channel in Slack.
pub fn channel(text: &str) -> &str {
    let name = text.split_once('|').map_or(text, |(_, name)| name).trim();
    if name.is_empty() { "a channel" } else { name }
}

/// Rows that wait and are on already: somebody has switched them on here.
pub async fn early(pool: &PgPool) -> Result<Vec<(String, String)>, CopyError> {
    let rows = sqlx::query_as(
        "SELECT p.what, p.id FROM migration_paused p WHERE p.started_at IS NULL AND ( \
         EXISTS (SELECT 1 FROM alerts t WHERE p.what = 'alerts' AND t.id::text = p.id AND t.enabled) \
         OR EXISTS (SELECT 1 FROM subscriptions t WHERE p.what = 'subscriptions' \
             AND t.id::text = p.id AND t.enabled AND NOT t.deleted) \
         OR EXISTS (SELECT 1 FROM destinations t WHERE p.what = 'destinations' \
             AND t.id::text = p.id AND t.enabled AND t.deleted_at IS NULL)) ORDER BY 1, 2",
    );
    Ok(rows.fetch_all(pool).await?)
}
