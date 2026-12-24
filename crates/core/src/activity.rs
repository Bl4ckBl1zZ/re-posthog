//! Who changed what, for the activity log.

use serde_json::{Value, json};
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
    /// `name`: what people call the thing. `changes`: from [`changes`] or [`change`], or only
    /// names of fields where the values may hold secrets or addresses. Members of the project
    /// can read this.
    pub detail: Value,
}

/// As JSON text, for each of the old and the new value. A longer one is named, not shown.
const MAX_VALUE: usize = 16 * 1024;

/// One changed field, `{field, before, after}`. `None` if both are the same.
pub fn change(field: &str, before: &Value, after: &Value) -> Option<Value> {
    if before == after {
        return None;
    }
    let is_long = |value: &Value| value.to_string().len() > MAX_VALUE;
    if is_long(before) || is_long(after) {
        return Some(only_name(field));
    }
    Some(json!({ "field": field, "before": before, "after": after }))
}

/// For a field whose values nobody may read here.
pub fn only_name(field: &str) -> Value {
    json!({ "field": field })
}

/// The fields of two objects that differ, in the order of `fields`. Name only those whose
/// values every member of the project may see. A missing field is the same as null.
pub fn changes(before: &Value, after: &Value, fields: &[&str]) -> Vec<Value> {
    let fields = fields.iter();
    let changed = fields.filter_map(|field| change(field, &before[*field], &after[*field]));
    changed.collect()
}

/// Call this in the transaction that makes the change. Fails if the team belongs to
/// another organisation. A team that was just deleted is fine.
pub async fn record(db: &mut PgConnection, entry: Entry<'_>) -> Result<(), sqlx::Error> {
    let item = [entry.item.to_owned()];
    record_all(db, entry, &item).await
}

/// The same change of many objects, in one statement. `entry.item` is not used.
pub async fn record_all(
    db: &mut PgConnection,
    entry: Entry<'_>,
    items: &[String],
) -> Result<(), sqlx::Error> {
    if items.is_empty() {
        return Ok(());
    }
    let result = sqlx::query(
        "INSERT INTO activity_log
            (organization_id, team_id, user_id, scope, item_id, action, detail)
         SELECT $1, $2, $3, $4, item, $6, $7 FROM unnest($5::text[]) AS item
         WHERE NOT EXISTS (
            SELECT FROM teams t JOIN projects p ON p.id = t.project_id
            WHERE t.id = $2 AND p.organization_id <> $1)",
    )
    .bind(entry.organization)
    .bind(entry.team)
    .bind(entry.user)
    .bind(entry.scope)
    .bind(items)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_have_the_old_and_the_new_value() {
        let before = json!({ "name": "A", "tags": ["x"], "token": "1", "same": 1 });
        let after = json!({ "name": "B", "tags": ["x"], "token": "2", "same": 1, "new": true });
        let expected = [
            json!({ "field": "name", "before": "A", "after": "B" }),
            json!({ "field": "new", "before": null, "after": true }),
        ];
        assert_eq!(
            changes(&before, &after, &["name", "tags", "same", "new"]),
            expected
        );
        let long = json!("x".repeat(MAX_VALUE));
        assert_eq!(
            change("query", &long, &json!("")),
            Some(json!({ "field": "query" }))
        );
        // Not an object: nothing is there.
        assert!(changes(&Value::Null, &Value::Null, &["name"]).is_empty());
    }
}
