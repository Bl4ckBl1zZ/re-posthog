//! Tells destinations what happens to issues. The names and properties are PostHog's.

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::NewJob;
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

/// Handled by destinations. Only those that name the event get it.
const JOB: &str = "destinations.internal_event";

pub enum Change {
    /// The time is that of the exception.
    Created(DateTime<Utc>),
    /// Without a time if a person did it.
    Reopened(Option<DateTime<Utc>>),
    Spiking {
        baseline: f64,
        current: u64,
    },
}

/// What a message says about its issue.
#[derive(sqlx::FromRow)]
struct Issue {
    name: String,
    description: String,
    status: String,
    assignee_id: Option<i64>,
    first_seen: DateTime<Utc>,
    fingerprint: Option<String>,
}

fn text(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Belongs into the transaction that changes the issue, after the change.
pub async fn send(
    context: &Context,
    transaction: &mut PgConnection,
    team: TeamId,
    id: Uuid,
    change: Change,
) -> Result<(), ApiError> {
    let issue: Issue = sqlx::query_as(
        "SELECT name, description, status, assignee_id, first_seen, \
             (SELECT fingerprint FROM error_fingerprints f \
              WHERE f.team_id = i.team_id AND f.issue_id = i.id \
              ORDER BY f.first_seen, f.fingerprint LIMIT 1) AS fingerprint \
         FROM error_issues i WHERE team_id = $1 AND id = $2",
    )
    .bind(team)
    .bind(id)
    .fetch_one(&mut *transaction)
    .await?;
    let status = match issue.status.as_str() {
        "active" => "Active",
        "resolved" => "Resolved",
        _ => "Suppressed",
    };
    let mut properties = Map::new();
    let mut add = |key: &str, value: Value| properties.insert(key.to_owned(), value);
    add("name", json!(issue.name));
    add("description", json!(issue.description));
    add("issue_description", json!(issue.description));
    add("first_seen", json!(text(issue.first_seen)));
    add("status", json!(status));
    add("fingerprint", json!(issue.fingerprint.unwrap_or_default()));
    if let Some(assignee) = issue.assignee_id {
        add("assignee", json!(assignee.to_string()));
    }
    let now = Utc::now();
    let (event, exception) = match change {
        Change::Created(at) => ("$error_tracking_issue_created", Some(at)),
        Change::Reopened(at) => ("$error_tracking_issue_reopened", at),
        Change::Spiking { baseline, current } => {
            add("computed_baseline", json!(baseline));
            add("current_bucket_value", json!(current));
            ("$error_tracking_issue_spiking", Some(now))
        }
    };
    if let Some(at) = exception {
        add("exception_timestamp", json!(text(at)));
    }
    let payload = json!({
        "team_id": team,
        // The job is only there if the change is, so it says it once.
        "uuid": Uuid::now_v7(),
        "event": event,
        "timestamp": text(now),
        "distinct_id": id,
        "properties": properties,
    });
    let job = NewJob::new(JOB, payload);
    context.jobs.enqueue_in(transaction, job).await
}
