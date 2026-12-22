//! Who changed what, for the activity log.

use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::ids::{TeamId, UserId};

#[derive(Debug, Clone)]
pub struct Entry<'a> {
    pub organization: Uuid,
    /// The environment. `None`: only organisation admins see the entry, and it is not
    /// in the project's log.
    pub team: Option<TeamId>,
    /// `None`: the system, for example a scheduled change.
    pub user: Option<UserId>,
    /// PostHog's name of the kind of object, such as `FeatureFlag`.
    pub scope: &'a str,
    pub item: &'a str,
    /// Such as `created`, `updated`, `deleted`.
    pub action: &'a str,
    /// Ids and names of changed fields. Never values, which can hold secrets or
    /// addresses: members of the project can read this.
    pub detail: Value,
}

/// Call this in the transaction that makes the change. Fails if the team belongs to
/// another organisation. A team that was just deleted is fine.
pub async fn record(db: &mut PgConnection, entry: Entry<'_>) -> Result<(), sqlx::Error> {
    let result = sqlx::query(
        "INSERT INTO activity_log
            (organization_id, team_id, user_id, scope, item_id, action, detail)
         SELECT $1, $2, $3, $4, $5, $6, $7
         WHERE NOT EXISTS (
            SELECT FROM teams t JOIN projects p ON p.id = t.project_id
            WHERE t.id = $2 AND p.organization_id <> $1)",
    )
    .bind(entry.organization)
    .bind(entry.team)
    .bind(entry.user)
    .bind(entry.scope)
    .bind(entry.item)
    .bind(entry.action)
    .bind(entry.detail)
    .execute(db)
    .await?;
    if result.rows_affected() == 0 {
        let message = "activity entry for a team of another organisation";
        return Err(sqlx::Error::Protocol(message.into()));
    }
    Ok(())
}
