//! Events of the server itself, such as a new error. Other modules send them with a job.
//!
//! They are not in ClickHouse, so their data stays with the delivery. Only destinations
//! whose filters name such an event get it.

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler};
use app_core::persons::Properties;
use app_core::teams::Team;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::sync::atomic::Ordering::Relaxed;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::events::{Event, Stored, encoded};
use crate::filters::Members;
use crate::mask::{Candidate, let_through};
use crate::reader::{COUNTERS, active};
use crate::store::deliver_job;

pub const KIND: &str = "destinations.internal_event";

const NAMES: [&str; 3] = [
    "$error_tracking_issue_created",
    "$error_tracking_issue_reopened",
    "$error_tracking_issue_spiking",
];

/// Anybody can send events with these names from outside, which must not count.
pub fn is_internal(name: &str) -> bool {
    NAMES.contains(&name)
}

/// The payload of the job.
#[derive(Deserialize)]
struct Payload {
    team_id: TeamId,
    /// The same if the job runs again, so that nothing is sent twice.
    uuid: Uuid,
    event: String,
    timestamp: DateTime<Utc>,
    /// Of the issue.
    distinct_id: String,
    #[serde(default)]
    properties: Properties,
}

/// What a delivery keeps of the event.
#[derive(Deserialize)]
struct Data {
    distinct_id: String,
    properties: Properties,
}

fn event(uuid: Uuid, name: String, timestamp: DateTime<Utc>, data: Data) -> Event {
    Event {
        uuid,
        event: name,
        distinct_id: data.distinct_id,
        timestamp,
        properties: data.properties,
        elements_chain: String::new(),
        person_id: Uuid::nil(),
        person_created_at: DateTime::default(),
        person_properties: Map::new(),
        groups: Default::default(),
    }
}

/// The event of a delivery that keeps its data.
pub fn stored(uuid: Uuid, name: &str, timestamp: DateTime<Utc>, data: Value) -> Option<Stored> {
    let data = serde_json::from_value(data).ok()?;
    Some(event(uuid, name.to_owned(), timestamp, data).into())
}

/// For tests of a destination.
pub fn example(name: &str) -> Event {
    let now = Utc::now();
    let mut properties = json!({"name": "TypeError",
        "description": "Cannot read properties of undefined (reading 'id')",
        "issue_description": "Cannot read properties of undefined (reading 'id')",
        "status": "Active", "first_seen": now, "fingerprint": "example", "assignee": null,
        "exception_timestamp": now});
    if name == "$error_tracking_issue_spiking" {
        properties["computed_baseline"] = 4.into();
        properties["current_bucket_value"] = 120.into();
    }
    let data = Data {
        distinct_id: Uuid::nil().to_string(),
        properties: properties.as_object().cloned().unwrap_or_default(),
    };
    event(Uuid::new_v4(), name.to_owned(), now, data)
}

/// The page of the issue.
pub fn url(project: &str, event: &Event) -> String {
    let page = format!("{project}/error_tracking/{}", encoded(&event.distinct_id));
    match event.properties.get("fingerprint").and_then(Value::as_str) {
        Some(fingerprint) => format!("{page}?fingerprint={}", encoded(fingerprint)),
        None => page,
    }
}

pub struct InternalEvent;

#[async_trait]
impl JobHandler for InternalEvent {
    fn kind(&self) -> &'static str {
        KIND
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let payload: Payload =
            serde_json::from_value(payload).map_err(|_| JobError::Fatal("payload".into()))?;
        if !is_internal(&payload.event) {
            return Err(JobError::Fatal("There is no such internal event.".into()));
        }
        let Some(team) = context
            .teams
            .by_id(payload.team_id)
            .await
            .map_err(|error| JobError::Retry(error.to_string()))?
        else {
            return Ok(());
        };
        let sent = send(context, &team, payload).await;
        sent.map_err(|error| JobError::Retry(error.to_string()))
    }
}

async fn send(context: &Context, team: &Team, payload: Payload) -> Result<(), ApiError> {
    let data = Data {
        distinct_id: payload.distinct_id,
        properties: payload.properties,
    };
    let event = event(payload.uuid, payload.event, payload.timestamp, data);
    let active = active(context, Some(team.id)).await?.remove(&team.id);
    // Without a person, nobody is a member of a cohort.
    let members = Members::new();
    let wanted = active.into_iter().flatten().filter(|destination| {
        let filter = &destination.filter;
        filter.is_named(&event.event) && filter.matches(&event, &members)
    });
    let candidates: Vec<Candidate> = wanted
        .map(|destination| Candidate {
            destination: destination.id,
            masking: destination.masking,
            key: destination
                .masking
                .map(|masking| masking.key(&event))
                .unwrap_or_default(),
        })
        .collect();
    if candidates.is_empty() {
        return Ok(());
    }
    let data = json!({"distinct_id": event.distinct_id, "properties": event.properties});
    let mut transaction = context.postgres.begin().await?;
    let goes = let_through(&mut transaction, &candidates, Utc::now()).await?;
    let ids: Vec<Uuid> = candidates
        .iter()
        .zip(goes)
        .filter_map(|(one, goes)| goes.then_some(one.destination))
        .collect();
    let added = sqlx::query(
        "INSERT INTO destination_deliveries
             (destination_id, event_uuid, event, event_timestamp, event_data)
         SELECT id, $2, $3, $4, $5 FROM destinations WHERE id = ANY($1)
         ON CONFLICT DO NOTHING",
    )
    .bind(&ids)
    .bind(event.uuid)
    .bind(&event.event)
    .bind(event.timestamp)
    .bind(data)
    .execute(&mut *transaction)
    .await?;
    for id in ids {
        let job = deliver_job(id, None);
        context.jobs.enqueue_in(&mut transaction, job).await?;
    }
    transaction.commit().await?;
    COUNTERS.matched.fetch_add(added.rows_affected(), Relaxed);
    Ok(())
}
