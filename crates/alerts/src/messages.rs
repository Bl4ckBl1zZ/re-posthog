//! Sends messages, each at most once.
//!
//! A message is a row that is written together with what it is about. Before it goes out,
//! the row is marked as `sending`. If the process ends there, the row says so to the next
//! attempt, which gives the message up as `unknown` instead of sending it again. It is only
//! sent again when it surely did not arrive.

use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::event::without_nul;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::mail::Fate;
use app_core::outgoing::{Letter, Message as Out, Request, sender};
use async_trait::async_trait;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgExecutor, PgPool};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::notice::Notice;
use crate::shared::{members, retry};

const KIND: &str = "alerts.send";
const ATTEMPTS: i32 = 6;
/// Of checks, reports and messages, as in PostHog.
const KEEP_DAYS: i32 = 14;
/// For [`Secrets`](app_core::secrets::Secrets).
pub const URL_PURPOSE: &str = "alert_url";

/// What a message is about.
#[derive(Debug, Clone, Copy)]
pub enum About {
    Check { alert: Uuid, check: Uuid },
    Test { alert: Uuid },
    Delivery(Uuid),
}

#[derive(Debug, Clone)]
pub struct Recipient {
    pub channel: String,
    /// An address, or the host of a webhook.
    pub name: String,
    /// Loses the message when they may no longer see the project.
    pub user: Option<i64>,
    pub destination: Option<Uuid>,
    pub sealed_url: Option<String>,
}

/// Adds a message and the job that sends it.
pub async fn put(
    db: &mut PgConnection,
    context: &Context,
    team: TeamId,
    about: About,
    to: &Recipient,
    notice: &Notice,
) -> Result<(), ApiError> {
    let (alert, check, delivery) = match about {
        About::Check { alert, check } => (Some(alert), Some(check), None),
        About::Test { alert } => (Some(alert), None, None),
        About::Delivery(delivery) => (None, None, Some(delivery)),
    };
    // Shown in the history instead of being lost without a word.
    let has_way = to.channel != "email" || context.config.email.is_some();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO outgoing_messages (team_id, alert_id, check_id, delivery_id, channel,
             recipient, user_id, destination_id, sealed_url, subject, body, state, error,
             finished_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11,
             CASE WHEN $12 THEN 'waiting' ELSE 'failed' END,
             CASE WHEN NOT $12 THEN 'This server cannot send e-mail.' END,
             CASE WHEN NOT $12 THEN now() END)
         RETURNING id",
    )
    .bind(team)
    .bind(alert)
    .bind(check)
    .bind(delivery)
    .bind(&to.channel)
    .bind(&to.name)
    .bind(to.user)
    .bind(to.destination)
    .bind(&to.sealed_url)
    // Labels come from events, which can have what Postgres refuses.
    .bind(notice.subject.replace('\0', "\u{fffd}"))
    .bind(if has_way {
        without_nul(notice.body(&to.channel))
    } else {
        json!({})
    })
    .bind(has_way)
    .fetch_one(&mut *db)
    .await?;
    if has_way {
        let mut job = NewJob::new(KIND, json!({"message": id}));
        job.unique_key = Some(id.to_string());
        job.max_attempts = ATTEMPTS as u32;
        context.jobs.enqueue_in(db, job).await?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Message {
    id: Uuid,
    team_id: i64,
    delivery_id: Option<Uuid>,
    channel: String,
    recipient: String,
    user_id: Option<i64>,
    sealed_url: Option<String>,
    subject: String,
    body: Value,
    attempts: i32,
}

pub struct Send;

#[async_trait]
impl JobHandler for Send {
    fn kind(&self) -> &'static str {
        KIND
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let id = payload["message"].as_str().and_then(|id| id.parse().ok());
        let id: Uuid = id.ok_or(JobError::Fatal("no message in the job".into()))?;
        let pool = &context.postgres;
        let taken: Option<Message> = sqlx::query_as(
            "UPDATE outgoing_messages SET state = 'sending', attempts = attempts + 1
             WHERE id = $1 AND state = 'waiting'
             RETURNING id, team_id, delivery_id, channel, recipient, user_id, sealed_url,
                 subject, body, attempts",
        )
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(retry)?;
        let Some(message) = taken else {
            // This job has it alone, so the attempt that marked it has ended without a word.
            let done = sqlx::query(
                "UPDATE outgoing_messages SET state = 'unknown', finished_at = now(), body = '{}',
                     error = 'The server stopped while sending. It may have arrived.'
                 WHERE id = $1 AND state = 'sending'",
            );
            done.bind(id).execute(pool).await.map_err(retry)?;
            let delivery = "SELECT delivery_id FROM outgoing_messages WHERE id = $1";
            let delivery: Option<Option<Uuid>> = sqlx::query_scalar(delivery)
                .bind(id)
                .fetch_optional(pool)
                .await
                .map_err(retry)?;
            if let Some(Some(delivery)) = delivery {
                settle(pool, delivery).await.map_err(retry)?;
            }
            return Ok(());
        };
        let result = send(context, &message).await;
        let (state, error, again) = match result {
            Ok(()) => ("sent", None, false),
            Err((Fate::NotSent, error)) if message.attempts < ATTEMPTS => {
                ("waiting", Some(error), true)
            }
            Err((Fate::NotSent | Fate::Refused, error)) => ("failed", Some(error), false),
            Err((Fate::Unknown, error)) => ("unknown", Some(error), false),
        };
        let state = match error.as_deref() {
            Some(NO_ACCESS) => "skipped",
            _ => state,
        };
        sqlx::query(
            "UPDATE outgoing_messages SET state = $2, error = $3,
                 body = CASE WHEN $4 THEN body ELSE '{}' END,
                 finished_at = CASE WHEN NOT $4 THEN now() END
             WHERE id = $1",
        )
        .bind(message.id)
        .bind(state)
        .bind(&error)
        .bind(again)
        .execute(pool)
        .await
        .map_err(retry)?;
        if again {
            return Err(JobError::Retry(error.unwrap_or_default()));
        }
        if let Some(delivery) = message.delivery_id {
            settle(pool, delivery).await.map_err(retry)?;
        }
        Ok(())
    }
}

const NO_ACCESS: &str = "This person can no longer see the project.";

async fn send(context: &Context, message: &Message) -> Result<(), (Fate, String)> {
    let refused = |text: &str| (Fate::Refused, text.to_owned());
    if let Some(user) = message.user_id {
        let found = members(&context.postgres, TeamId(message.team_id), &[user]).await;
        let found = found.map_err(|_| (Fate::NotSent, "The database is busy.".to_owned()))?;
        if found.is_empty() {
            return Err(refused(NO_ACCESS));
        }
    }
    let out = if message.channel == "email" {
        let text = |name: &str| message.body[name].as_str().map(str::to_owned);
        Out::Mail(Letter {
            to: vec![message.recipient.clone()],
            subject: message.subject.clone(),
            text: text("text").unwrap_or_default(),
            html: text("html"),
        })
    } else {
        let sealed = message.sealed_url.as_deref().unwrap_or_default();
        let url = context.secrets.open_text(URL_PURPOSE, sealed);
        let url = url.map_err(|_| refused("The address cannot be read. Enter it again."))?;
        Out::Http(Request::json(url, &message.body))
    };
    match sender().send(&context.config, &out).await.error {
        None => Ok(()),
        Some(failure) if failure.may_have_arrived => Err((Fate::Unknown, failure.message)),
        Some(failure) if failure.is_temporary => Err((Fate::NotSent, failure.message)),
        Some(failure) => Err((Fate::Refused, failure.message)),
    }
}

/// A delivery is over when all of its messages are.
pub async fn settle(pool: &PgPool, delivery: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE subscription_deliveries d
         SET status = CASE WHEN m.sent > 0 THEN 'completed' ELSE 'failed' END,
             finished_at = now(), last_updated_at = now()
         FROM (SELECT count(*) FILTER (WHERE state IN ('waiting', 'sending')) AS open,
                   count(*) FILTER (WHERE state = 'sent') AS sent
               FROM outgoing_messages WHERE delivery_id = $1) m
         WHERE d.id = $1 AND d.status = 'starting' AND m.open = 0",
    )
    .bind(delivery)
    .execute(pool)
    .await?;
    Ok(())
}

/// How many messages were asked for by hand in the last hour, over all of a project.
pub async fn check_tests(db: impl PgExecutor<'_>, team: TeamId) -> Result<(), ApiError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outgoing_messages m
         LEFT JOIN subscription_deliveries d ON d.id = m.delivery_id
         WHERE m.team_id = $1 AND m.created_at > now() - interval '1 hour'
             AND (m.alert_id IS NOT NULL AND m.check_id IS NULL
                 OR d.trigger_type IN ('manual', 'subscription_update'))",
    )
    .bind(team)
    .fetch_one(db)
    .await?;
    if count >= 100 {
        return Err(ApiError::TooManyRequests);
    }
    Ok(())
}

pub struct CleanUp;

#[async_trait]
impl JobHandler for CleanUp {
    fn kind(&self) -> &'static str {
        "alerts.clean_up"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60 * 60))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        for statement in [
            // The others go with their delivery.
            "DELETE FROM outgoing_messages WHERE delivery_id IS NULL
                 AND created_at < now() - make_interval(days => $1)",
            // The last one says what the value is now.
            "DELETE FROM alert_checks c WHERE created_at < now() - make_interval(days => $1)
                 AND EXISTS (SELECT FROM alert_checks n
                     WHERE n.alert_id = c.alert_id AND n.created_at > c.created_at)",
            "DELETE FROM subscription_deliveries
             WHERE created_at < now() - make_interval(days => $1 * 6)",
        ] {
            let done = sqlx::query(statement).bind(KEEP_DAYS);
            done.execute(&context.postgres).await.map_err(retry)?;
        }
        Ok(())
    }
}
