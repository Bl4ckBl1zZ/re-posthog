//! Finds the events that go to destinations.
//!
//! It follows ingestion through the log, with a position of its own, and never reads what
//! ingestion has not stored yet. So ingestion does not wait for it, and each event is
//! seen with its person as it was stored. The position moves only after the deliveries are
//! in Postgres. An event that is seen twice makes one delivery.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::event::LogRecord;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::log::{Consumer, Entry, LogError, Offset, Start, Stream};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::events::{self, EventRef, Loaded, Stored};
use crate::filters::{self, Filter, FilterError};
use crate::internal;
use crate::mask::{Candidate, Masking, let_through};
use crate::store::{deliver_job, switch_off};

/// Of one read of the log.
const BATCH_BYTES: usize = 8 << 20;
/// Between two reads, so that events come together.
const PAUSE: Duration = Duration::from_millis(500);
/// Filters also depend on actions and settings, which change without the destination.
const RECOMPILE: Duration = Duration::from_secs(10);
/// Failures in a row after which a batch is left to jobs, which can only be reached if
/// Postgres works. It must not fill the log.
const GIVE_UP: u32 = 20;
const LATE: &str = "destinations.late";
/// Events in one job.
const LATE_EVENTS: usize = 1000;

#[derive(Default)]
pub struct Counters {
    pub matched: AtomicU64,
    pub errors: AtomicU64,
}

pub static COUNTERS: std::sync::LazyLock<Counters> = std::sync::LazyLock::new(Counters::default);

/// The part of a [`CapturedEvent`](app_core::event::CapturedEvent) that is needed to see
/// whether anybody wants it.
#[derive(Serialize, Deserialize)]
struct Head {
    token: String,
    uuid: Uuid,
    event: String,
    timestamp: DateTime<Utc>,
    historical_migration: bool,
}

impl LogRecord for Head {}

pub struct Active {
    pub id: Uuid,
    pub filter: Filter,
    pub masking: Option<Masking>,
}

pub struct Reader {
    context: Context,
    active: HashMap<TeamId, Vec<Active>>,
    /// Which destinations `active` has, and since when.
    version: Vec<(Uuid, DateTime<Utc>)>,
    compiled: Option<Instant>,
}

fn reason(error: LogError) -> ApiError {
    ApiError::Unavailable(format!("the log: {error}"))
}

impl Reader {
    pub fn new(context: Context) -> Self {
        Self {
            context,
            active: HashMap::new(),
            version: vec![],
            compiled: None,
        }
    }

    /// Goes on for ever. Can be dropped at any time.
    pub async fn run(mut self) {
        let mut failures = 0;
        loop {
            match self.step(failures >= GIVE_UP).await {
                Ok(()) => failures = 0,
                Err(error) => {
                    failures += 1;
                    COUNTERS.errors.fetch_add(1, Relaxed);
                    tracing::warn!(%error, failures, "destinations cannot go on now");
                }
            }
            let pause = PAUSE * 2_u32.pow(failures.min(6));
            tokio::time::sleep(pause).await;
        }
    }

    /// Waits for stored events and works on one batch.
    pub async fn step(&mut self, give_up: bool) -> Result<(), ApiError> {
        let log = self.context.log.clone();
        let (stream, name) = (Stream::Events, Consumer::Destinations);
        let position = log.register(stream, name, Start::Oldest).await;
        let start = position.map_err(reason)?.committed;
        log.wait_for(stream, start).await.map_err(reason)?;
        let stored = match log.position(stream, Consumer::Ingest).await {
            Ok(position) => position.committed,
            // It has not started yet.
            Err(LogError::NotRegistered) => return Ok(()),
            Err(error) => return Err(reason(error)),
        };
        if stored <= start {
            return Ok(());
        }
        self.refresh().await?;
        let next = match self.active.is_empty() {
            true => stored,
            false => self.batch(start, stored, give_up).await?,
        };
        log.commit(stream, name, next).await.map_err(reason)
    }

    async fn refresh(&mut self) -> Result<(), ApiError> {
        let version: Vec<(Uuid, DateTime<Utc>)> = sqlx::query_as(
            "SELECT id, updated_at FROM destinations
             WHERE enabled AND deleted_at IS NULL
                 AND team_id IN (SELECT id FROM live_teams) ORDER BY id",
        )
        .fetch_all(&self.context.postgres)
        .await?;
        let is_fresh = self.compiled.is_some_and(|at| at.elapsed() < RECOMPILE);
        if version == self.version && is_fresh {
            return Ok(());
        }
        self.active = active(&self.context, None).await?;
        self.version = version;
        self.compiled = Some(Instant::now());
        Ok(())
    }

    /// Returns where the next batch begins.
    async fn batch(&self, start: Offset, end: Offset, give_up: bool) -> Result<Offset, ApiError> {
        let read = self
            .context
            .log
            .read(Stream::Events, start, Some(end), BATCH_BYTES);
        let batch = read.await.map_err(reason)?;
        let mut teams: HashMap<String, Option<TeamId>> = HashMap::new();
        let mut wanted: HashMap<TeamId, Vec<EventRef>> = HashMap::new();
        for entry in &batch.entries {
            // Ingestion reports what is lost or unreadable.
            let Entry::Record(record) = entry else {
                continue;
            };
            let Ok(head) = Head::decode(&record.payload) else {
                continue;
            };
            // Copies of old events, for which nobody waits, and forged events of the server.
            if head.historical_migration || internal::is_internal(&head.event) {
                continue;
            }
            let team = match teams.get(&head.token) {
                Some(team) => *team,
                None => {
                    let team = self.context.teams.by_token(&head.token).await?;
                    let team = team.map(|team| team.id);
                    teams.insert(head.token.clone(), team);
                    team
                }
            };
            let Some((team, active)) = team.and_then(|id| Some((id, self.active.get(&id)?))) else {
                continue;
            };
            if active.iter().any(|it| it.filter.wants(&head.event)) {
                wanted.entry(team).or_default().push(EventRef {
                    uuid: head.uuid,
                    event: head.event,
                    timestamp: head.timestamp,
                });
            }
        }
        for (team, refs) in wanted {
            let missing = match give_up {
                true => refs,
                false => {
                    let active = self.active.get(&team).map(Vec::as_slice);
                    // Before looking for them.
                    let may_come = app_ingest::may_be_set_aside();
                    let missing =
                        enqueue(&self.context, team, active.unwrap_or_default(), refs).await?;
                    // Otherwise ingestion dropped them on purpose.
                    match may_come {
                        true => missing,
                        false => vec![],
                    }
                }
            };
            for refs in missing.chunks(LATE_EVENTS) {
                let job = NewJob {
                    max_attempts: 15,
                    ..NewJob::new(LATE, json!({"team": team, "events": refs}))
                };
                self.context.jobs.enqueue(job).await?;
            }
        }
        Ok(batch.next)
    }
}

/// With compiled filters, by team. One whose filters do not work any more is switched
/// off, so that somebody sees it.
pub async fn active(
    context: &Context,
    team: Option<TeamId>,
) -> Result<HashMap<TeamId, Vec<Active>>, ApiError> {
    let rows: Vec<(Uuid, TeamId, Value, Option<Value>)> = sqlx::query_as(
        "SELECT id, team_id, filters, masking FROM destinations
         WHERE enabled AND deleted_at IS NULL AND ($1::bigint IS NULL OR team_id = $1)
             AND team_id IN (SELECT id FROM live_teams)",
    )
    .bind(team)
    .fetch_all(&context.postgres)
    .await?;
    let mut found: HashMap<TeamId, Vec<Active>> = HashMap::new();
    for (id, team, filters, masking) in rows {
        let masking = masking.and_then(|masking| serde_json::from_value(masking).ok());
        let Some(team) = context.teams.by_id(team).await? else {
            continue;
        };
        match filters::for_team(context, &team, &filters).await {
            Ok(filter) => found
                .entry(team.id)
                .or_default()
                .push(Active {
                    id,
                    filter,
                    masking,
                }),
            Err(FilterError::Wrong(why)) => {
                let why = format!("The filters do not work any more. {why}");
                switch_off(&context.postgres, id, &why).await?;
            }
            Err(FilterError::Database(error)) => return Err(error),
        }
    }
    Ok(found)
}

/// Makes the deliveries of these events. Returns the events that are not stored.
async fn enqueue(
    context: &Context,
    team: TeamId,
    active: &[Active],
    refs: Vec<EventRef>,
) -> Result<Vec<EventRef>, ApiError> {
    let mut seen = HashSet::new();
    let mut missing = vec![];
    let mut waiting = refs;
    while !waiting.is_empty() {
        let rest = waiting.split_off(waiting.len().min(events::AT_ONCE));
        let loaded = events::load(&context.clickhouse, team, &waiting).await;
        let Loaded { events, left } = loaded.map_err(filters::unavailable)?;
        add(context, team, active, &waiting, &events, &mut seen).await?;
        waiting.retain(|event| !events.contains_key(&event.uuid));
        let (large, gone): (Vec<_>, Vec<_>) = waiting
            .into_iter()
            .partition(|event| left.contains(&event.uuid));
        missing.extend(gone);
        waiting = large;
        waiting.extend(rest);
    }
    Ok(missing)
}

/// Makes the deliveries of the events that are loaded.
async fn add(
    context: &Context,
    team: TeamId,
    active: &[Active],
    refs: &[EventRef],
    stored: &HashMap<Uuid, Stored>,
    seen: &mut HashSet<Uuid>,
) -> Result<(), ApiError> {
    let mut cohorts = HashSet::new();
    active
        .iter()
        .for_each(|it| cohorts.extend(it.filter.cohorts()));
    let persons = stored.values().map(|one| one.event.person_id).collect();
    let members = filters::members(context, team, &cohorts, &persons).await?;

    let mut candidates = vec![];
    let (mut uuids, mut names, mut times, mut people) = (vec![], vec![], vec![], vec![]);
    for one in refs.iter().filter_map(|it| stored.get(&it.uuid)) {
        let event = &one.event;
        if !seen.insert(event.uuid) {
            continue;
        }
        let wanted: Vec<&Active> = if one.is_too_large() {
            // Nobody can say whether it fits, so its delivery says that it is not sent.
            let may_fit = |it: &&Active| it.filter.wants(&event.event);
            active.iter().filter(may_fit).collect()
        } else {
            let _turn = one.turn(false).await;
            let whole = one.read();
            let fits = |it: &&Active| it.filter.matches(&whole, &members);
            active.iter().filter(fits).collect()
        };
        for active in wanted {
            candidates.push(Candidate {
                destination: active.id,
                masking: active.masking,
                key: active
                    .masking
                    .map(|masking| masking.key(event))
                    .unwrap_or_default(),
            });
            uuids.push(event.uuid);
            people.push(event.distinct_id.replace('\0', "\u{fffd}"));
            // Postgres text has no NUL.
            names.push(event.event.replace('\0', "\u{fffd}"));
            times.push(event.timestamp);
        }
        tokio::task::yield_now().await;
    }
    if !candidates.is_empty() {
        let mut transaction = context.postgres.begin().await?;
        let goes = let_through(&mut transaction, &candidates, Utc::now()).await?;
        let destinations: Vec<Uuid> = candidates.iter().map(|one| one.destination).collect();
        let woken: BTreeSet<Uuid> = destinations
            .iter()
            .zip(&goes)
            .filter_map(|(id, goes)| goes.then_some(*id))
            .collect();
        // One that was deleted a moment ago is left out.
        let added = sqlx::query(
            "INSERT INTO destination_deliveries
                 (destination_id, event_uuid, event, event_timestamp, distinct_id)
             SELECT n.destination, n.uuid, n.event, n.time, n.person
             FROM unnest($1::uuid[], $2::uuid[], $3::text[], $4::timestamptz[], $5::text[],
                     $6::boolean[])
                 AS n (destination, uuid, event, time, person, goes)
             WHERE n.goes AND EXISTS (SELECT FROM destinations d WHERE d.id = n.destination)
             ON CONFLICT DO NOTHING",
        )
        .bind(&destinations)
        .bind(&uuids)
        .bind(&names)
        .bind(&times)
        .bind(&people)
        .bind(&goes)
        .execute(&mut *transaction)
        .await?;
        for id in woken {
            let job = deliver_job(id, None);
            context.jobs.enqueue_in(&mut transaction, job).await?;
        }
        transaction.commit().await?;
        COUNTERS.matched.fetch_add(added.rows_affected(), Relaxed);
    }
    Ok(())
}

/// Events that ingestion had set aside, or that the reader could not work on.
pub struct Late;

#[derive(Deserialize)]
struct LatePayload {
    team: TeamId,
    events: Vec<EventRef>,
}

#[async_trait]
impl JobHandler for Late {
    fn kind(&self) -> &'static str {
        LATE
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let payload: LatePayload =
            serde_json::from_value(payload).map_err(|_| JobError::Fatal("payload".into()))?;
        let work = async {
            let mut active = active(context, Some(payload.team)).await?;
            let Some(active) = active.remove(&payload.team) else {
                return Ok(vec![]);
            };
            enqueue(context, payload.team, &active, payload.events).await
        };
        match work.await {
            Ok(missing) if missing.is_empty() => Ok(()),
            Ok(missing) => Err(JobError::Retry(format!(
                "{} events are not stored",
                missing.len()
            ))),
            Err(error) => Err(JobError::Retry(error.to_string())),
        }
    }
}
