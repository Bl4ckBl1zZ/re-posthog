//! Sends the reports of subscriptions when they are due.

use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::teams::Team;
use async_trait::async_trait;
use chrono::Utc;
use serde_json::{Value, json};
use sqlx::PgConnection;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::messages::{self, About, Recipient};
use crate::notice::Notice;
use crate::report::{self, Overrides};
use crate::shared::{Insight, insight, insight_columns, link, retry};
use crate::subscriptions::{Record, addresses, columns};
use crate::unsubscribe;

const KIND: &str = "subscriptions.deliver";
const BATCH: i64 = 200;
const ATTEMPTS: i32 = 5;
/// Insights in one report, as in PostHog.
pub const MAX_INSIGHTS: usize = 6;

pub struct FindDue;

#[async_trait]
impl JobHandler for FindDue {
    fn kind(&self) -> &'static str {
        "subscriptions.find_due"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(60))
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        const FIND: &str = concat!(
            "SELECT ",
            columns!(),
            " FROM subscriptions WHERE enabled AND NOT deleted AND next_delivery_date <= now()
                 AND team_id IN (SELECT id FROM live_teams)
             ORDER BY next_delivery_date LIMIT $1 FOR UPDATE SKIP LOCKED"
        );
        let mut db = context.postgres.begin().await.map_err(retry)?;
        let due: Vec<Record> = sqlx::query_as(FIND)
            .bind(BATCH)
            .fetch_all(&mut *db)
            .await
            .map_err(retry)?;
        for subscription in due {
            // Dates that were missed are not made up for.
            let zone: String = sqlx::query_scalar("SELECT timezone FROM teams WHERE id = $1")
                .bind(subscription.team_id)
                .fetch_one(&mut *db)
                .await
                .map_err(retry)?;
            let next = subscription.rule(&zone).after(Utc::now());
            let moved = "UPDATE subscriptions SET next_delivery_date = $2 WHERE id = $1";
            let moved = sqlx::query(moved).bind(subscription.id).bind(next);
            moved.execute(&mut *db).await.map_err(retry)?;
            start(&mut db, context, &subscription, "scheduled")
                .await
                .map_err(retry)?;
        }
        db.commit().await.map_err(retry)
    }
}

/// Adds a delivery, unless there is one for this date.
pub async fn start(
    db: &mut PgConnection,
    context: &Context,
    subscription: &Record,
    trigger: &str,
) -> Result<(), ApiError> {
    let is_scheduled = trigger == "scheduled";
    let date = subscription.next_delivery_date.filter(|_| is_scheduled);
    let key = match date {
        Some(date) => format!("{trigger}:{}", date.to_rfc3339()),
        None => format!("{trigger}:{}", Uuid::new_v4()),
    };
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO subscription_deliveries
             (subscription_id, idempotency_key, trigger_type, scheduled_at, target_type, target_value)
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(subscription.id)
    .bind(key)
    .bind(trigger)
    .bind(date)
    .bind(&subscription.target_type)
    .bind(&subscription.target_value)
    .fetch_optional(&mut *db)
    .await?;
    if let Some(id) = id {
        let mut job = NewJob::new(KIND, json!({"delivery": id}));
        job.unique_key = Some(id.to_string());
        job.max_attempts = ATTEMPTS as u32;
        context.jobs.enqueue_in(db, job).await?;
    }
    Ok(())
}

pub struct Deliver;

#[async_trait]
impl JobHandler for Deliver {
    fn kind(&self) -> &'static str {
        KIND
    }

    fn max_parallel(&self) -> usize {
        1
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let id = payload["delivery"].as_str().and_then(|id| id.parse().ok());
        deliver(
            context,
            id.ok_or(JobError::Fatal("no delivery in the job".into()))?,
        )
        .await
    }
}

/// What a subscription shows.
struct Content {
    kind: &'static str,
    name: String,
    path: String,
    insights: Vec<i64>,
    total: usize,
    overrides: Overrides,
}

/// `None` if the insight or dashboard is gone.
async fn content(
    context: &Context,
    team: &Team,
    subscription: &Record,
) -> Result<Option<Content>, ApiError> {
    let pool = &context.postgres;
    let Some(dashboard) = subscription.dashboard_id else {
        let id = subscription.insight_id.unwrap_or_default();
        let found = insight(pool, team, id).await?;
        return Ok(found.map(|insight| Content {
            kind: "Insight",
            name: insight.title().to_owned(),
            path: format!("insights/{}", insight.short_id),
            insights: vec![insight.id],
            total: 1,
            overrides: Overrides::default(),
        }));
    };
    let found: Option<(String, Value, Value)> = sqlx::query_as(
        "SELECT name, filters, variables FROM dashboards
         WHERE id = $1 AND team_id IN ($2, $3) AND deleted_at IS NULL",
    )
    .bind(dashboard)
    .bind(team.id)
    .bind(team.project_id.0)
    .fetch_optional(pool)
    .await?;
    let Some((name, filters, variables)) = found else {
        return Ok(None);
    };
    // Only the ids: a dashboard can have hundreds of insights, and each query can be large.
    let mut insights: Vec<i64> = sqlx::query_scalar(
        "SELECT i.id FROM dashboard_tiles t
         JOIN insights i ON i.id = t.insight_id AND i.deleted_at IS NULL
         WHERE t.dashboard_id = $1 AND (cardinality($2::bigint[]) = 0 OR i.id = ANY($2))
         ORDER BY t.id",
    )
    .bind(dashboard)
    .bind(&subscription.dashboard_export_insights)
    .fetch_all(pool)
    .await?;
    let total = insights.len();
    insights.truncate(MAX_INSIGHTS);
    let some = |value: Value| {
        let is_empty = value.as_object().is_none_or(serde_json::Map::is_empty);
        (!is_empty).then_some(value)
    };
    let name = match name.as_str() {
        "" => "Untitled dashboard".to_owned(),
        _ => name,
    };
    Ok(Some(Content {
        kind: "Dashboard",
        name,
        path: format!("dashboard/{dashboard}"),
        insights,
        total,
        overrides: Overrides {
            filters: some(filters),
            variables: some(variables),
        },
    }))
}

async fn deliver(context: &Context, id: Uuid) -> Result<(), JobError> {
    let pool = &context.postgres;
    // The messages are written once, together with the content.
    let attempts: Option<(i64, i32)> = sqlx::query_as(
        "UPDATE subscription_deliveries SET attempts = attempts + 1, last_updated_at = now()
         WHERE id = $1 AND status = 'starting' AND content_snapshot = '{}'
         RETURNING subscription_id, attempts",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(retry)?;
    let Some((subscription, attempts)) = attempts else {
        return Ok(());
    };
    const FIND: &str = concat!("SELECT ", columns!(), " FROM subscriptions WHERE id = $1");
    let subscription: Record = sqlx::query_as(FIND)
        .bind(subscription)
        .fetch_one(pool)
        .await
        .map_err(retry)?;
    let team = TeamId(subscription.team_id);
    let team = context.teams.by_id(team).await.map_err(retry)?;
    let is_on = subscription.enabled && !subscription.deleted;
    let content = match team.as_ref().filter(|_| is_on) {
        Some(team) => content(context, team, &subscription).await.map_err(retry)?,
        None => None,
    };
    let Some(content) = content else {
        return end(context, id, "skipped", "There is nothing to send.").await;
    };

    let team = TeamId(subscription.team_id);
    let mut sections = vec![];
    let mut snapshot = vec![];
    for insight_id in &content.insights {
        const ONE: &str = concat!(
            "SELECT ",
            insight_columns!(),
            " FROM insights i WHERE i.id = $1 AND i.deleted_at IS NULL"
        );
        let insight = sqlx::query_as(ONE)
            .bind(insight_id)
            .fetch_optional(pool)
            .await;
        let insight: Option<Insight> = insight.map_err(retry)?;
        // Somebody has just deleted it.
        let Some(insight) = insight else {
            continue;
        };
        let section = report::section(context, team, &insight, &content.overrides).await;
        let (section, ok) = match section {
            Ok(section) => section,
            Err(error) if attempts < ATTEMPTS => return Err(retry(error)),
            Err(_) => {
                return end(context, id, "failed", "The database was too busy.").await;
            }
        };
        let (short_id, name) = (&insight.short_id, insight.title());
        let mut entry = json!({"id": insight.id, "short_id": short_id, "name": name});
        if let Some(loss) = &insight.import_loss {
            entry["import_loss"] = loss.clone();
        }
        if !ok {
            entry["query_error"] = json!({"message": section.note});
        }
        snapshot.push(entry);
        sections.push(section);
    }
    let title = subscription
        .title
        .as_deref()
        .filter(|title| !title.is_empty());
    let mut lines = vec![];
    if let Some(message) = &subscription.message {
        lines.push(message.clone());
    }
    if title.is_some() {
        lines.push(format!("{}: {}", content.kind, content.name));
    }
    if content.total > content.insights.len() {
        let (shown, total) = (content.insights.len(), content.total);
        lines.push(format!("Showing {shown} of {total} insights."));
    }
    if content.insights.is_empty() {
        lines.push("The dashboard has no insights.".into());
    }
    let url = link(context, team, &content.path);
    let mut notice = Notice {
        subject: format!("Report: {}", title.unwrap_or(&content.name)),
        lines,
        sections,
        link: (format!("Open the {}", content.kind.to_lowercase()), url),
        ..Notice::default()
    };

    let mut db = pool.begin().await.map_err(retry)?;
    let taken = sqlx::query(
        "UPDATE subscription_deliveries SET content_snapshot = $2, last_updated_at = now()
         WHERE id = $1 AND status = 'starting' AND content_snapshot = '{}'",
    )
    .bind(id)
    .bind(json!({"total_insight_count": content.total, "insights": snapshot}))
    .execute(&mut *db)
    .await
    .map_err(retry)?;
    if taken.rows_affected() == 0 {
        return Ok(());
    }
    // Somebody may have unsubscribed or deleted their account since the report was begun.
    let target: String =
        sqlx::query_scalar("SELECT target_value FROM subscriptions WHERE id = $1 FOR SHARE")
            .bind(subscription.id)
            .fetch_one(&mut *db)
            .await
            .map_err(retry)?;
    let recipients: Vec<Recipient> = match &subscription.sealed_url {
        Some(url) => vec![Recipient {
            channel: subscription.target_type.clone(),
            name: subscription.target_value.clone(),
            user: None,
            destination: None,
            sealed_url: Some(url.clone()),
        }],
        None => addresses(&target)
            .map(|address| Recipient {
                channel: "email".into(),
                name: address.to_owned(),
                user: None,
                destination: None,
                sealed_url: None,
            })
            .collect(),
    };
    for to in &recipients {
        let address = unsubscribe::link(context, subscription.id, &to.name);
        notice.footer = Some(("Unsubscribe".into(), address));
        let put = messages::put(&mut db, context, team, About::Delivery(id), to, &notice);
        put.await.map_err(retry)?;
    }
    db.commit().await.map_err(retry)?;
    // If no message can be sent at all, none will end it.
    messages::settle(pool, id).await.map_err(retry)
}

async fn end(context: &Context, id: Uuid, status: &str, why: &str) -> Result<(), JobError> {
    let done = sqlx::query(
        "UPDATE subscription_deliveries SET status = $2, error = $3, finished_at = now(),
             last_updated_at = now() WHERE id = $1 AND status = 'starting'",
    )
    .bind(id)
    .bind(status)
    .bind(json!({"message": why}))
    .execute(&context.postgres)
    .await;
    done.map_err(retry)?;
    Ok(())
}
