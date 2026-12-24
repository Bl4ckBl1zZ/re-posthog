//! Sends deliveries. One job per destination, so that a slow one holds up only itself.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::jobs::{JobError, JobHandler};
use app_core::outgoing::{Failure, Message, Outcome, sender};
use app_core::teams::Team;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures::StreamExt as _;
use serde_json::{Map, Value};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::events::{self, Event, EventRef, Stored};
use crate::filters::{self, Filter, FilterError, unavailable};
use crate::internal;
use crate::store::{COLUMNS, DELIVER, Destination, Mapping, deliver_job, mappings, switch_off};
use crate::template;
use crate::templates::{self, Template};

/// Seconds until the next attempt, so there are 7 in about 9 hours.
const RETRIES: [i64; 6] = [10, 60, 5 * 60, 30 * 60, 2 * 3600, 6 * 3600];
/// Then another job goes on, so that others get their turn.
const RUN: Duration = Duration::from_secs(45);
const CHUNK: i64 = 100;
/// Requests to one destination at the same time.
const CONNECTIONS: usize = 6;
/// It is switched off when so many attempts in a row have failed over so long a time.
pub const MOST_FAILURES: i32 = 50;
const FAILING: chrono::Duration = chrono::Duration::hours(1);
/// Failures in a row after which it is left alone for a while.
const PAUSED_AFTER: u32 = 10;
/// Finished deliveries are kept this long, and waiting ones of a destination that is off.
const KEPT_DAYS: i32 = 7;

#[derive(Default)]
pub struct Counters {
    pub sent: AtomicU64,
    pub failed: AtomicU64,
}

pub static COUNTERS: std::sync::LazyLock<Counters> = std::sync::LazyLock::new(Counters::default);

pub struct Deliver;

#[derive(sqlx::FromRow)]
struct Delivery {
    id: i64,
    event_uuid: Uuid,
    event: String,
    event_timestamp: DateTime<Utc>,
    /// Of an event of the server itself.
    event_data: Option<Value>,
    attempts: i32,
    /// An attempt was begun and never finished, for example because the server stopped. It
    /// may have arrived.
    is_interrupted: bool,
}

const INTERRUPTED: &str = "The server stopped while it was sent.";
const IN_DOUBT: &str = "It may have arrived, so it is not repeated by itself.";

/// What is the same for all events.
pub struct Plan {
    team: std::sync::Arc<Team>,
    id: Uuid,
    name: String,
    template: Template,
    inputs: Map<String, Value>,
    contents: Vec<Content>,
    uses_groups: bool,
}

/// A [`Mapping`] that can be used.
#[derive(Clone)]
pub struct Content {
    filter: Filter,
    inputs: Map<String, Value>,
}

/// Those of a destination, with compiled filters.
pub async fn contents(
    context: &Context,
    team: &Team,
    mappings: Vec<Mapping>,
) -> Result<Vec<Content>, FilterError> {
    let mut contents = vec![];
    for Mapping { filters, inputs } in mappings {
        let filter = filters::for_team(context, team, &filters.into()).await?;
        contents.push(Content { filter, inputs });
    }
    Ok(contents)
}

/// Why there is no message.
enum Unsent {
    /// The properties, those of the person or those of the groups.
    TooLarge,
    Failed(Failure),
}

const GONE: &str = "The event does not exist any more.";
const TOO_LARGE: &str = "Not sent: the properties of the event, its person or its groups have so \
    many values that they need too much memory. Filters by property were not checked.";

impl Plan {
    pub fn new(
        team: std::sync::Arc<Team>,
        id: Uuid,
        name: String,
        template: Template,
        inputs: Map<String, Value>,
        contents: Vec<Content>,
    ) -> Self {
        let own = contents.iter().flat_map(|content| content.inputs.values());
        let mut all = inputs.values().chain(own);
        let uses_groups = all.any(|input| template::uses(input, "groups"));
        Self {
            team,
            id,
            name,
            template,
            inputs,
            contents,
            uses_groups,
        }
    }

    /// The error says why nothing was sent, which is no failure of the other side.
    pub async fn send(&self, context: &Context, stored: &Stored) -> Result<Outcome, &'static str> {
        match self.message(context, stored).await {
            Ok(message) => Ok(sender().send(&context.config, &message).await),
            Err(Unsent::Failed(failure)) => Ok(failure.into()),
            Err(Unsent::TooLarge) => Err(TOO_LARGE),
        }
    }

    /// What would be sent.
    pub async fn preview(&self, context: &Context, stored: &Stored) -> Result<Message, String> {
        let message = self.message(context, stored).await;
        message.map_err(|unsent| match unsent {
            Unsent::TooLarge => TOO_LARGE.to_owned(),
            Unsent::Failed(failure) => failure.message,
        })
    }

    /// What the first content that is for this event has, or all others.
    async fn inputs_for(
        &self,
        context: &Context,
        event: &Event,
    ) -> Result<Cow<'_, Map<String, Value>>, ApiError> {
        let cohorts: HashSet<i64> = self
            .contents
            .iter()
            .flat_map(|content| content.filter.cohorts())
            .collect();
        let person = HashSet::from([event.person_id]);
        let members = filters::members(context, self.team.id, &cohorts, &person).await?;
        let mut contents = self.contents.iter();
        let content = contents.find(|content| content.filter.matches(event, &members));
        Ok(match content {
            None => Cow::Borrowed(&self.inputs),
            Some(content) => {
                let mut inputs = self.inputs.clone();
                inputs.extend(content.inputs.clone());
                Cow::Owned(inputs)
            }
        })
    }

    /// Nothing of the event is left as values after this.
    async fn message(&self, context: &Context, stored: &Stored) -> Result<Message, Unsent> {
        if stored.is_too_large() {
            return Err(Unsent::TooLarge);
        }
        let id = self.id.to_string();
        let source = (id.as_str(), self.name.as_str());
        let _turn = stored.turn(self.uses_groups).await;
        let groups = match self.uses_groups {
            true => events::groups(context, &self.team, &stored.event)
                .await
                .map_err(|_| Failure::temporary("The groups cannot be read now."))
                .map_err(Unsent::Failed)?
                .ok_or(Unsent::TooLarge)?,
            false => Map::new().into(),
        };
        let site = &context.config.public_url;
        let event = stored.read();
        let inputs = self.inputs_for(context, &event).await;
        let inputs = inputs
            .map_err(|_| Failure::temporary("The cohorts cannot be read now."))
            .map_err(Unsent::Failed)?;
        let globals = events::globals(site, &self.team, source, event, groups);
        // The same for each attempt, but another one for other destinations.
        let message_id = Uuid::new_v5(&self.id, stored.event.uuid.as_bytes()).to_string();
        let message = self.template.message(&inputs, &globals, &message_id);
        message.map_err(|error| Unsent::Failed(Failure::lasting(error)))
    }
}

/// What the result of one delivery means for the others.
enum Next {
    Go,
    /// The other side wants no requests until then.
    Wait(DateTime<Utc>),
    /// The destination is off.
    End,
}

fn retry(error: impl std::fmt::Display) -> JobError {
    JobError::Retry(error.to_string())
}

#[async_trait]
impl JobHandler for Deliver {
    fn kind(&self) -> &'static str {
        DELIVER
    }

    fn max_parallel(&self) -> usize {
        8
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let id = payload["destination"]
            .as_str()
            .and_then(|id| id.parse().ok());
        let id: Uuid = id.ok_or_else(|| JobError::Fatal("payload".into()))?;
        deliver(context, id, &stop).await.map_err(retry)
    }
}

async fn deliver(context: &Context, id: Uuid, stop: &CancellationToken) -> Result<(), ApiError> {
    let postgres = &context.postgres;
    let find = format!(
        "SELECT {COLUMNS} FROM destinations WHERE id = $1 AND enabled AND deleted_at IS NULL"
    );
    let destination: Option<Destination> = sqlx::query_as(sqlx::AssertSqlSafe(find))
        .bind(id)
        .fetch_optional(postgres)
        .await?;
    let Some(destination) = destination else {
        return Ok(());
    };
    if let Some(until) = destination.paused_until.filter(|until| *until > Utc::now()) {
        context.jobs.enqueue(deliver_job(id, Some(until))).await?;
        return Ok(());
    }
    let Some(team) = context.teams.by_id(destination.team_id).await? else {
        return Ok(());
    };
    let Some(template) = templates::find(&destination.template_id) else {
        return switch_off(
            postgres,
            id,
            "This kind of destination does not exist any more.",
        )
        .await;
    };
    let inputs = match destination.all_inputs(&context.secrets) {
        Ok(inputs) => inputs,
        Err(why) => return switch_off(postgres, id, &why).await,
    };
    let mappings = match mappings(&destination.mappings) {
        Ok(mappings) => mappings,
        Err(why) => return switch_off(postgres, id, &why).await,
    };
    let contents = match contents(context, &team, mappings).await {
        Ok(contents) => contents,
        Err(FilterError::Wrong(why)) => {
            let why = format!("The filters of a content do not work any more. {why}");
            return switch_off(postgres, id, &why).await;
        }
        Err(FilterError::Database(error)) => return Err(error),
    };
    let plan = Plan::new(
        team,
        id,
        destination.name.clone(),
        template,
        inputs,
        contents,
    );

    let started = Instant::now();
    let mut in_a_row = 0;
    let mut paused: Option<DateTime<Utc>> = None;
    while started.elapsed() < RUN
        && !stop.is_cancelled()
        && in_a_row < PAUSED_AFTER
        && paused.is_none()
    {
        let mut due: Vec<Delivery> = sqlx::query_as(
            "SELECT id, event_uuid, event, event_timestamp, event_data, attempts,
                 attempts > 0 AND error IS NULL AS is_interrupted
             FROM destination_deliveries
             WHERE destination_id = $1 AND status = 'pending' AND next_at <= now()
             ORDER BY next_at, id LIMIT $2",
        )
        .bind(id)
        .bind(CHUNK)
        .fetch_all(postgres)
        .await?;
        if due.is_empty() {
            break;
        }
        let refs: Vec<EventRef> = due
            .iter()
            .filter(|delivery| delivery.event_data.is_none())
            .map(|delivery| EventRef {
                uuid: delivery.event_uuid,
                event: delivery.event.clone(),
                timestamp: delivery.event_timestamp,
            })
            .collect();
        let events = events::load(&context.clickhouse, destination.team_id, &refs).await;
        let events::Loaded { mut events, left } = events.map_err(unavailable)?;
        // Large ones come in the next round, when these are done.
        due.retain(|delivery| !left.contains(&delivery.event_uuid));
        for delivery in &due {
            let Some(data) = delivery.event_data.clone() else {
                continue;
            };
            let (uuid, time) = (delivery.event_uuid, delivery.event_timestamp);
            let event = internal::stored(uuid, &delivery.event, time, data);
            events.extend(event.map(|event| (uuid, event)));
        }
        let (plan, events) = (&plan, &events);
        // What was begun is always finished: nobody knows what became of a request that is
        // dropped.
        let is_over = AtomicBool::new(false);
        let begin = due.into_iter().take_while(|_| !is_over.load(Relaxed));
        let sends = begin.map(|delivery| async move {
            let started = Instant::now();
            let outcome = match events.get(&delivery.event_uuid) {
                Some(event) => attempt(context, plan, &delivery, event).await?,
                None => Err(GONE),
            };
            Ok::<_, ApiError>((delivery, outcome, started.elapsed()))
        });
        let mut sends = futures::stream::iter(sends).buffer_unordered(CONNECTIONS);
        let mut is_off = false;
        while let Some(sent) = sends.next().await {
            let (delivery, outcome, took) = sent?;
            let is_failure = outcome.as_ref().is_ok_and(|it| it.error.is_some());
            in_a_row = if is_failure { in_a_row + 1 } else { 0 };
            match finish(context, plan, &delivery, outcome, took).await? {
                Next::Go => {}
                Next::Wait(until) => paused = paused.max(Some(until)),
                Next::End => is_off = true,
            }
            // The rest is sent later, in the order in which it came.
            let is_stopped = stop.is_cancelled() || paused.is_some();
            if is_off || in_a_row >= PAUSED_AFTER || is_stopped {
                is_over.store(true, Relaxed);
            }
        }
        if is_off {
            return Ok(());
        }
    }
    let next: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT min(next_at) FROM destination_deliveries
         WHERE destination_id = $1 AND status = 'pending'",
    )
    .bind(id)
    .fetch_one(postgres)
    .await?;
    if let Some(next) = next {
        let earliest = match in_a_row >= PAUSED_AFTER {
            true => Utc::now() + chrono::Duration::seconds(60),
            false => Utc::now(),
        };
        let earliest = paused.unwrap_or(earliest);
        let job = deliver_job(id, Some(next.max(earliest)));
        context.jobs.enqueue(job).await?;
    }
    Ok(())
}

/// Notes that it begins, and then sends it.
async fn attempt(
    context: &Context,
    plan: &Plan,
    delivery: &Delivery,
    event: &Stored,
) -> Result<Result<Outcome, &'static str>, ApiError> {
    if delivery.is_interrupted && !plan.template.has_message_id() {
        let failure = Failure {
            may_have_arrived: true,
            ..Failure::temporary(INTERRUPTED)
        };
        return Ok(Ok(failure.into()));
    }
    sqlx::query(
        "UPDATE destination_deliveries SET attempts = attempts + 1, error = NULL WHERE id = $1",
    )
    .bind(delivery.id)
    .execute(&context.postgres)
    .await?;
    Ok(plan.send(context, event).await)
}

/// Stores the result, or why nothing was sent.
async fn finish(
    context: &Context,
    plan: &Plan,
    delivery: &Delivery,
    outcome: Result<Outcome, &'static str>,
    took: Duration,
) -> Result<Next, ApiError> {
    let (postgres, id) = (&context.postgres, plan.id);
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(why) => {
            sqlx::query(
                "UPDATE destination_deliveries SET status = 'skipped', finished_at = now(),
                     error = $2 WHERE id = $1",
            )
            .bind(delivery.id)
            .bind(why)
            .execute(postgres)
            .await?;
            return Ok(Next::Go);
        }
    };
    // It says when to come back, so this is no attempt. It is about all requests: more of
    // them would only make the wait longer.
    let asked = outcome.error.as_ref().and_then(|error| error.retry_after);
    let wait = asked.filter(|_| outcome.status_code == Some(429));
    let wait = wait.map(|wait| wait.max(Duration::from_secs(1)).as_secs_f64());
    // A second message that nobody can tell from the first is worse than one that is
    // missing and shown as failed.
    let in_doubt = outcome
        .error
        .as_ref()
        .is_some_and(|it| it.may_have_arrived && !plan.template.has_message_id());
    let again = outcome.error.as_ref();
    let again = again.filter(|it| it.is_temporary && !in_doubt);
    let delay = again.and_then(|error| {
        let seconds = RETRIES.get(usize::try_from(delivery.attempts).ok()?)?;
        let asked = error.retry_after.map_or(0, |after| after.as_secs() as i64);
        Some(*seconds.max(&asked))
    });
    let status = match (&outcome.error, delay) {
        (None, _) => "sent",
        (Some(_), _) if wait.is_some() => "pending",
        (Some(_), Some(_)) => "pending",
        (Some(_), None) => "failed",
    };
    let error = outcome.error.as_ref().map(|error| {
        let mut text = error.message.clone();
        if in_doubt {
            text = format!("{text} {IN_DOUBT}");
        }
        match outcome.body.trim() {
            "" => text,
            body => format!("{text} Answer: {body}"),
        }
    });
    sqlx::query(
        "UPDATE destination_deliveries SET status = $2,
             next_at = now() + make_interval(secs => $3), status_code = $4, error = $5,
             duration_ms = $6, attempts = coalesce($7, attempts), finished_at = CASE WHEN $2 <> 'pending' THEN now() END
         WHERE id = $1",
    )
    .bind(delivery.id)
    .bind(status)
    .bind(wait.unwrap_or(delay.unwrap_or(0) as f64))
    .bind(outcome.status_code.map(i32::from))
    .bind(error)
    .bind(took.as_millis() as i32)
    .bind(wait.map(|_| delivery.attempts))
    .execute(postgres)
    .await?;
    if outcome.error.is_none() {
        COUNTERS.sent.fetch_add(1, Relaxed);
        sqlx::query(
            "UPDATE destinations SET failures = 0, failing_since = NULL
             WHERE id = $1 AND failures > 0",
        )
        .bind(id)
        .execute(postgres)
        .await?;
        return Ok(Next::Go);
    }
    COUNTERS.failed.fetch_add(1, Relaxed);
    if outcome.status_code == Some(410) {
        let reason = "The other side says that this address is not used any more (status 410).";
        switch_off(postgres, id, reason).await?;
        return Ok(Next::End);
    }
    type Row = (i32, DateTime<Utc>, Option<DateTime<Utc>>);
    let (failures, since, paused): Row = sqlx::query_as(
        "UPDATE destinations SET failures = failures + 1,
             failing_since = coalesce(failing_since, now()),
             paused_until = greatest(paused_until, now() + make_interval(secs => $2))
         WHERE id = $1 RETURNING failures, failing_since, paused_until",
    )
    .bind(id)
    .bind(wait)
    .fetch_one(postgres)
    .await?;
    if failures < MOST_FAILURES || Utc::now() - since < FAILING {
        return Ok(match (wait, paused) {
            (Some(_), Some(until)) => Next::Wait(until),
            _ => Next::Go,
        });
    }
    let reason = format!("The last {failures} attempts failed.");
    switch_off(postgres, id, &reason).await?;
    Ok(Next::End)
}

pub struct CleanUp;

#[async_trait]
impl JobHandler for CleanUp {
    fn kind(&self) -> &'static str {
        "destinations.clean_up"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(3600))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        // In parts, so that no statement takes long.
        while !stop.is_cancelled() {
            // Their numbers stay. One that has waited so long was never sent.
            let deleted: i64 = sqlx::query_scalar(
                "WITH gone AS (
                     DELETE FROM destination_deliveries WHERE id IN (
                         SELECT id FROM destination_deliveries
                         WHERE created_at < now() - make_interval(days => $1) LIMIT 10000)
                     RETURNING destination_id, created_at, status
                 ), counted AS (
                     INSERT INTO destination_hours (destination_id, hour, status, count)
                     SELECT destination_id, date_trunc('hour', created_at, 'UTC'),
                         CASE status WHEN 'pending' THEN 'skipped' ELSE status END, count(*)
                     FROM gone GROUP BY 1, 2, 3
                     ON CONFLICT (destination_id, hour, status)
                         DO UPDATE SET count = destination_hours.count + excluded.count
                 )
                 SELECT count(*) FROM gone",
            )
            .bind(KEPT_DAYS)
            .fetch_one(&context.postgres)
            .await
            .map_err(retry)?;
            if deleted == 0 {
                break;
            }
        }
        for old in [
            "DELETE FROM destination_hours WHERE hour < now() - interval '400 days'",
            "DELETE FROM destination_masks WHERE until < now()",
            // Until then somebody can bring them back, see `UNDO`.
            "UPDATE destinations SET secret_inputs = NULL, enabled = false
             WHERE deleted_at < now() - interval '1 hour' AND secret_inputs IS NOT NULL",
            "UPDATE batch_exports SET credentials = '', enabled = false
             WHERE deleted_at < now() - interval '1 hour' AND credentials <> ''",
        ] {
            sqlx::query(old)
                .execute(&context.postgres)
                .await
                .map_err(retry)?;
        }
        // Deliveries whose job was lost, for example because it failed too often.
        let waiting: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM destinations d WHERE enabled AND deleted_at IS NULL
                 AND team_id IN (SELECT id FROM live_teams) AND EXISTS (
                 SELECT FROM destination_deliveries
                 WHERE destination_id = d.id AND status = 'pending'
                     AND next_at < now() - interval '10 minutes')",
        )
        .fetch_all(&context.postgres)
        .await
        .map_err(retry)?;
        for id in waiting {
            context
                .jobs
                .enqueue(deliver_job(id, None))
                .await
                .map_err(retry)?;
        }
        Ok(())
    }
}
