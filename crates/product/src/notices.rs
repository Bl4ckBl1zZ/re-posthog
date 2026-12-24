//! Mails to a person about a project: an error that was assigned to them, a destination that
//! fails, a summary of the week, and their own reminders.
//!
//! A job looks every few minutes at what has happened. It writes a row for each mail, whose
//! key names the reason, so nobody gets the same one twice.

use std::time::Duration;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{TeamId, UserId};
use app_core::jobs::{JobError, JobHandler, NewJob};
use app_core::outgoing::{Letter, Message, sender};
use app_core::query::QueryRequest;
use async_trait::async_trait;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::http::{Access, Body, Params, access, add};
use crate::search::{ENTITIES, Entity};

const TAG: &str = "reminders";
const SEND: &str = "notices.send";
const READ: Scope = Scope::read("project");
const WRITE: Scope = Scope::write("project");
const FREQUENCIES: [&str; 4] = ["once", "daily", "weekly", "monthly"];
const MOST_REMINDERS: i64 = 100;
/// Failed attempts in a row before a mail, if the person has not chosen a number.
const FAILURES: i32 = 5;

pub fn routes() -> OpenApiRouter<Context> {
    let router = add(OpenApiRouter::new(), routes!(list, create));
    add(router, routes!(update, delete))
}

/// Those who may open the project of the team `t` and have confirmed their address, as `u`,
/// without those who want no mails about it. The rules are those for signing in: an account that
/// is not switched off, and what the organisation asks of its members.
macro_rules! readers {
    () => {
        "JOIN projects p ON p.id = t.project_id AND t.id IN (SELECT id FROM live_teams)
         JOIN organizations org ON org.id = p.organization_id
         JOIN organization_members m ON m.organization_id = p.organization_id
         JOIN users u ON u.id = m.user_id AND u.email_verified_at IS NOT NULL AND u.is_active
             AND address_allowed(u.email, org.allowed_domains)
             AND (NOT (org.enforce_2fa OR u.second_factor_due) OR EXISTS (
                 SELECT FROM totp_devices d
                 WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL))
             AND (NOT p.is_private OR m.level >= 8 OR EXISTS (SELECT FROM project_members pm
                 WHERE pm.project_id = p.id AND pm.user_id = u.id))
             AND NOT coalesce(u.settings #> '{notifications,muted_teams}', '[]')
                 @> to_jsonb(t.id)"
    };
}

/// A mail that somebody should get.
#[derive(Debug, sqlx::FromRow)]
struct Notice {
    user_id: i64,
    team_id: i64,
    key: String,
    subject: String,
    content: String,
}

/// Looks for reasons to write to somebody.
pub struct Look;

fn retry(error: impl std::fmt::Display) -> JobError {
    JobError::Retry(error.to_string())
}

#[async_trait]
impl JobHandler for Look {
    fn kind(&self) -> &'static str {
        "notices.look"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(300))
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
        if context.config.email.is_none() {
            return Ok(());
        }
        look(context).await.map_err(retry)
    }
}

async fn look(context: &Context) -> Result<(), ApiError> {
    let postgres = &context.postgres;
    for notice in assigned(postgres).await? {
        write(context, notice).await?;
    }
    for notice in failing(postgres).await? {
        write(context, notice).await?;
    }
    remind(context).await?;
    weekly(context).await?;
    sqlx::query("DELETE FROM notices WHERE created_at < now() - interval '60 days'")
        .execute(postgres)
        .await?;
    Ok(())
}

/// Keeps the mail and the job that sends it, unless there was one for this reason.
async fn write(context: &Context, notice: Notice) -> Result<bool, ApiError> {
    let site = context.config.public_url.trim_end_matches('/');
    let team = notice.team_id;
    let content = format!(
        "{}\n\nYou choose which mails you get: {site}/project/{team}/settings/notifications\n",
        notice.content.replace("{site}", site)
    );
    let mut db = context.postgres.begin().await?;
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO notices (team_id, user_id, key, subject, content)
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING RETURNING id",
    )
    .bind(team)
    .bind(notice.user_id)
    .bind(&notice.key)
    // Names can have line breaks, which no subject has.
    .bind(notice.subject.replace(['\r', '\n'], " "))
    .bind(content)
    .fetch_optional(&mut *db)
    .await?;
    if let Some(id) = id {
        let mut job = NewJob::new(SEND, json!({"notice": id}));
        job.unique_key = Some(id.to_string());
        job.max_attempts = 5;
        context.jobs.enqueue_in(&mut db, job).await?;
    }
    db.commit().await?;
    Ok(id.is_some())
}

/// Errors that somebody else has assigned to a person in the last hour. Only for those who have
/// asked for these mails.
async fn assigned(postgres: &PgPool) -> Result<Vec<Notice>, ApiError> {
    const FIND: &str = concat!(
        "SELECT u.id AS user_id, t.id AS team_id, 'assigned:' || a.id AS key,
             'Assigned to you: ' || coalesce(nullif(i.name, ''), 'an error') AS subject,
             coalesce((SELECT nullif(author.name, '') FROM users author WHERE author.id = a.user_id),
                 'Somebody') || ' has assigned an error to you.' || E'\\n\\n'
                 || coalesce(nullif(i.name, ''), 'Untitled') || E'\\n' || left(i.description, 500)
                 || E'\\n\\n{site}/project/' || t.id || '/error_tracking/' || i.id AS content
         FROM activity_log a JOIN teams t ON t.id = a.team_id ",
        readers!(),
        " JOIN error_issues i ON i.team_id = t.id AND i.id::text = a.item_id
             AND i.assignee_id = u.id
         WHERE a.action = 'assigned' AND a.scope = 'ErrorTrackingIssue'
             AND a.created_at > now() - interval '1 hour'
             AND a.detail ->> 'assignee' = u.id::text AND a.user_id IS DISTINCT FROM u.id
             AND u.settings #>> '{notifications,issue_assigned}' = 'true'"
    );
    Ok(sqlx::query_as(FIND).fetch_all(postgres).await?)
}

/// Destinations and exports that fail, for those who have asked to hear of all of them or of
/// their own.
async fn failing(postgres: &PgPool) -> Result<Vec<Notice>, ApiError> {
    const FIND: &str = concat!(
        "SELECT u.id AS user_id, t.id AS team_id,
             CASE WHEN d.enabled THEN 'failing:' ELSE 'off:' END || d.id || ':'
                 || extract(epoch FROM d.since)::bigint AS key,
             CASE WHEN d.enabled THEN 'Failing: ' ELSE 'Switched off: ' END || d.name AS subject,
             CASE WHEN d.enabled THEN 'The last ' || d.failures || ' attempts of \"' || d.name
                     || '\" failed. It goes on trying.'
                 ELSE '\"' || d.name || '\" was switched off. ' || d.reason END
                 || E'\\n\\n{site}/project/' || t.id || '/' || d.page || d.id AS content
         FROM (
             SELECT id, team_id, name, created_by, enabled, failures, 'destinations/' AS page,
                 coalesce(disabled_reason, '') AS reason, coalesce(failing_since, updated_at) AS since
             FROM destinations WHERE deleted_at IS NULL AND (enabled AND failures > 0
                 OR NOT enabled AND disabled_reason IS NOT NULL
                     AND updated_at > now() - interval '1 day')
             UNION ALL
             SELECT id, team_id, name, created_by, enabled, 0, 'batch_exports/',
                 disabled_reason, updated_at
             FROM batch_exports WHERE deleted_at IS NULL AND NOT enabled
                 AND disabled_reason IS NOT NULL AND updated_at > now() - interval '1 day'
         ) d JOIN teams t ON t.id = d.team_id ",
        readers!(),
        " WHERE CASE u.settings #>> '{notifications,pipeline_failed}'
                 WHEN 'all' THEN true WHEN 'own' THEN u.id = d.created_by ELSE false END
             AND (NOT d.enabled OR d.failures >= CASE
                 WHEN u.settings #>> '{notifications,pipeline_failures}' ~ '^[0-9]{1,4}$'
                 THEN (u.settings #>> '{notifications,pipeline_failures}')::integer ELSE $1 END)"
    );
    let found = sqlx::query_as(FIND).bind(FAILURES);
    Ok(found.fetch_all(postgres).await?)
}

/// Reminders whose time has come. Those that were missed come once.
async fn remind(context: &Context) -> Result<(), ApiError> {
    // The same in both steps, or one that is due in between would be lost.
    let now = Utc::now();
    const FIND: &str = concat!(
        "SELECT u.id AS user_id, t.id AS team_id,
             'reminder:' || r.id || ':' || extract(epoch FROM r.next_at)::bigint AS key,
             'Reminder: ' || r.title AS subject,
             r.title || E'\\n\\n{site}/project/' || t.id || '/home' AS content
         FROM reminders r JOIN teams t ON t.id = r.team_id ",
        readers!(),
        " AND u.id = r.user_id WHERE r.next_at <= $1"
    );
    let due: Vec<Notice> = sqlx::query_as(FIND)
        .bind(now)
        .fetch_all(&context.postgres)
        .await?;
    for notice in due {
        write(context, notice).await?;
    }
    // After the mails: if this fails, their keys keep them from coming twice.
    let mut db = context.postgres.acquire().await?;
    advance(&mut db, now).await
}

/// Sets those that were due to their next time. It is counted from the time that was chosen and
/// not from the last one: the 31st is the 28th in February and the 31st again in March. The hour
/// stays the same in the time zone of the project.
async fn advance(db: &mut PgConnection, now: DateTime<Utc>) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE reminders r SET first_at = due.first_at,
             next_at = CASE WHEN r.frequency <> 'once' THEN (
                 SELECT min(moment) FROM generate_series(0, 3) more CROSS JOIN LATERAL (
                     SELECT (due.first_at AT TIME ZONE due.zone + (due.passed + more) * due.step)
                         AT TIME ZONE due.zone AS moment) one
                 WHERE moment > $1) END
         FROM (
             SELECT chosen.id, first_at, zone,
                 CASE frequency WHEN 'daily' THEN interval '1 day'
                     WHEN 'weekly' THEN interval '7 days' ELSE interval '1 month' END AS step,
                 -- One less than have passed, as months and the clock are not even.
                 greatest(0, CASE frequency
                     WHEN 'daily' THEN extract(epoch FROM $1 - first_at) / 86400
                     WHEN 'weekly' THEN extract(epoch FROM $1 - first_at) / 604800
                     ELSE 12 * (extract(year FROM $1) - extract(year FROM first_at))
                         + extract(month FROM $1) - extract(month FROM first_at)
                     END::integer - 1) AS passed
             FROM (
                 SELECT o.id, o.frequency, coalesce(o.first_at, o.next_at) AS first_at,
                     coalesce((SELECT name FROM pg_timezone_names
                         WHERE name = t.timezone LIMIT 1), 'UTC') AS zone
                 FROM reminders o JOIN teams t ON t.id = o.team_id WHERE o.next_at <= $1
             ) chosen
         ) due
         WHERE r.id = due.id",
    )
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Reader {
    user_id: i64,
    team_id: i64,
    owner: i64,
    project_id: i64,
    project: String,
    monday: String,
    digest: bool,
    errors: bool,
    web: bool,
}

/// On Monday morning, in the time zone of the project.
async fn weekly(context: &Context) -> Result<(), ApiError> {
    const FIND: &str = concat!(
        "SELECT * FROM (SELECT u.id AS user_id, t.id AS team_id, p.id AS project_id,
             (SELECT id FROM teams o WHERE o.project_id = p.id
                 ORDER BY o.id <> o.project_id, o.id LIMIT 1) AS owner,
             CASE WHEN t.name IN (p.name, 'Default') THEN p.name
                 ELSE p.name || ', ' || t.name END AS project,
             now() AT TIME ZONE coalesce((SELECT name FROM pg_timezone_names
                 WHERE name = t.timezone LIMIT 1), 'UTC') AS local,
             coalesce(u.settings #>> '{notifications,weekly_digest}', '') = 'true' AS digest,
             coalesce(u.settings #>> '{notifications,weekly_errors}', '') = 'true' AS errors,
             coalesce(u.settings #>> '{notifications,weekly_web}', '') = 'true' AS web
         FROM teams t ",
        readers!(),
        "    AND (u.settings #> '{notifications}')::text ~ '\"weekly_[a-z]+\": true'
         ) reader CROSS JOIN LATERAL (SELECT to_char(local, 'YYYY-MM-DD') AS monday) day
         WHERE extract(isodow FROM local) = 1 AND extract(hour FROM local) >= 8
             AND NOT EXISTS (SELECT FROM notices n WHERE n.user_id = reader.user_id
                 AND n.key = 'week:' || reader.team_id || ':' || monday)
         ORDER BY team_id"
    );
    let readers: Vec<Reader> = sqlx::query_as(FIND).fetch_all(&context.postgres).await?;
    for reader in readers {
        let mut parts = Vec::new();
        if reader.digest {
            parts.extend(made(context, &reader).await?);
        }
        if reader.errors {
            parts.extend(new_errors(context, &reader).await?);
        }
        if reader.web {
            parts.extend(visitors(context, &reader).await);
        }
        if parts.is_empty() {
            // A week without anything is worth no mail. Without this row it would be asked for
            // again all day.
            sqlx::query(
                "INSERT INTO notices (team_id, user_id, key, subject, content, sent_at)
                 VALUES ($1, $2, 'week:' || $1 || ':' || $3, '', '', now()) ON CONFLICT DO NOTHING",
            )
            .bind(reader.team_id)
            .bind(reader.user_id)
            .bind(&reader.monday)
            .execute(&context.postgres)
            .await?;
            continue;
        }
        let Reader {
            user_id,
            team_id,
            project,
            monday,
            ..
        } = reader;
        let notice = Notice {
            user_id,
            team_id,
            key: format!("week:{team_id}:{monday}"),
            subject: format!("Your week in {project}"),
            content: format!(
                "{project}, the last 7 days.\n\n{}\n\n{{site}}/project/{team_id}/home",
                parts.join("\n\n")
            ),
        };
        write(context, notice).await?;
    }
    Ok(())
}

/// A title and the first of a list, with how many more there are.
fn section(title: &str, count: i64, names: &[String]) -> Option<String> {
    if count == 0 {
        return None;
    }
    let mut lines = vec![format!("{title}: {count}")];
    lines.extend(names.iter().map(|name| format!("- {name}")));
    let more = count - names.len() as i64;
    if more > 0 {
        lines.push(format!("- and {more} more"));
    }
    Some(lines.join("\n"))
}

/// What was made in the week.
async fn made(context: &Context, reader: &Reader) -> Result<Vec<String>, ApiError> {
    let mut parts = Vec::new();
    for entity in ENTITIES
        .iter()
        .filter(|entity: &&Entity| entity.folder.is_some())
    {
        let sql = format!(
            "SELECT coalesce(nullif(item.title, ''), 'Untitled'), count(*) OVER ()
             FROM {} item WHERE item.made_at > now() - interval '7 days'
             ORDER BY item.made_at DESC LIMIT 5",
            entity.items()
        );
        let rows: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(reader.owner)
            .bind(reader.team_id)
            .bind(reader.project_id)
            .fetch_all(&context.postgres)
            .await?;
        let count = rows.first().map_or(0, |(_, count)| *count);
        let names: Vec<String> = rows.into_iter().map(|(name, _)| name).collect();
        let kind = entity
            .folder
            .unwrap_or_default()
            .trim_start_matches("Unfiled/");
        parts.extend(section(
            &format!("New {}", kind.to_lowercase()),
            count,
            &names,
        ));
    }
    Ok(parts)
}

async fn new_errors(context: &Context, reader: &Reader) -> Result<Option<String>, ApiError> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT coalesce(nullif(name, ''), 'Untitled'), count(*) OVER () FROM error_issues
         WHERE team_id = $1 AND first_seen > now() - interval '7 days'
         ORDER BY first_seen DESC LIMIT 5",
    )
    .bind(reader.team_id)
    .fetch_all(&context.postgres)
    .await?;
    let count = rows.first().map_or(0, |(_, count)| *count);
    let names: Vec<String> = rows.into_iter().map(|(name, _)| name).collect();
    Ok(section("New errors", count, &names))
}

/// Without it if the query fails: the rest of the mail is of use as well.
async fn visitors(context: &Context, reader: &Reader) -> Option<String> {
    let query = "SELECT uniqIf(person_id, timestamp > now() - INTERVAL 7 DAY),
            countIf(timestamp > now() - INTERVAL 7 DAY),
            uniqIf(person_id, timestamp <= now() - INTERVAL 7 DAY),
            countIf(timestamp <= now() - INTERVAL 7 DAY)
        FROM events WHERE event = '$pageview' AND timestamp > now() - INTERVAL 14 DAY";
    let request = QueryRequest {
        query: json!({"kind": "HogQLQuery", "query": query}),
        filters_override: None,
        variables_override: None,
        freshness: Default::default(),
    };
    let answer = context.query.run(TeamId(reader.team_id), request).await;
    let answer = answer.ok()?;
    let row = answer.results.get(0)?;
    // ClickHouse can write large numbers as text.
    let number = |index: usize| {
        let value = row.get(index)?;
        value.as_u64().or_else(|| value.as_str()?.parse().ok())
    };
    let [people, views, people_before, views_before] =
        [number(0)?, number(1)?, number(2)?, number(3)?];
    (views > 0 || views_before > 0).then(|| {
        format!(
            "Visitors: {people} (the week before: {people_before})\n\
             Page views: {views} (the week before: {views_before})"
        )
    })
}

/// Sends one mail.
pub struct Send;

#[async_trait]
impl JobHandler for Send {
    fn kind(&self) -> &'static str {
        SEND
    }

    fn max_parallel(&self) -> usize {
        2
    }

    async fn run(
        &self,
        context: &Context,
        payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let id = payload["notice"].as_i64();
        let id = id.ok_or_else(|| JobError::Fatal("no notice in the job".into()))?;
        let mail: Option<(String, String, String)> = sqlx::query_as(
            "SELECT u.email, n.subject, n.content FROM notices n JOIN users u ON u.id = n.user_id
             WHERE n.id = $1 AND n.sent_at IS NULL AND u.is_active",
        )
        .bind(id)
        .fetch_optional(&context.postgres)
        .await
        .map_err(retry)?;
        let Some((to, subject, text)) = mail else {
            return Ok(());
        };
        let letter = Letter {
            to: vec![to],
            subject,
            text,
            html: None,
        };
        let outcome = sender().send(&context.config, &Message::Mail(letter)).await;
        if let Some(error) = &outcome.error
            && error.is_temporary
            && !error.may_have_arrived
        {
            return Err(JobError::Retry(error.message.clone()));
        }
        sqlx::query("UPDATE notices SET sent_at = now() WHERE id = $1")
            .bind(id)
            .execute(&context.postgres)
            .await
            .map_err(retry)?;
        match outcome.error {
            Some(error) => Err(JobError::Fatal(error.message)),
            None => Ok(()),
        }
    }
}

fn person(access: &Access) -> Result<UserId, ApiError> {
    access.user.ok_or(ApiError::Forbidden)
}

macro_rules! reminder_json {
    () => {
        "jsonb_build_object('id', id, 'title', title, 'frequency', frequency, 'next_at', next_at,
             'created_at', created_at)"
    };
}

/// The caller's own reminders in this project.
#[utoipa::path(get, path = "/api/projects/{team_id}/reminders/", operation_id = "listReminders",
    tag = TAG, params(("team_id" = i64, Path)),
    responses((status = 200, body = Object), (status = 401, body = ErrorBody)))]
async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, READ).await?;
    let all: Vec<Value> = sqlx::query_scalar(concat!(
        "SELECT ",
        reminder_json!(),
        " FROM reminders WHERE team_id = $1 AND user_id = $2 ORDER BY next_at NULLS LAST, id"
    ))
    .bind(access.team.id)
    .bind(person(&access)?)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(
        json!({"count": all.len(), "next": null, "previous": null, "results": all}),
    ))
}

struct Fields {
    title: Option<String>,
    frequency: Option<String>,
    next_at: Option<DateTime<Utc>>,
}

fn read(body: &Body) -> Result<Fields, ApiError> {
    let title = body
        .text("title", 400)?
        .map(|title| title.trim().to_owned());
    if title.as_deref() == Some("") {
        return Err(ApiError::invalid("title", "This field may not be blank."));
    }
    let frequency = body.text("frequency", 20)?;
    if let Some(frequency) = &frequency
        && !FREQUENCIES.contains(&frequency.as_str())
    {
        let detail = "Use once, daily, weekly or monthly.";
        return Err(ApiError::invalid("frequency", detail));
    }
    let next_at = match body.text("next_at", 50)? {
        None => None,
        Some(text) => {
            let time = DateTime::parse_from_rfc3339(&text).ok();
            let time = time.map(|time| time.with_timezone(&Utc));
            // Of the next ten years, so that a wrong year is noticed.
            let limit = Utc::now() + chrono::Duration::days(3660);
            let time = time.filter(|time| *time > Utc::now() && *time < limit);
            let detail = "A time in the future is needed.";
            Some(time.ok_or_else(|| ApiError::invalid("next_at", detail))?)
        }
    };
    Ok(Fields {
        title,
        frequency,
        next_at,
    })
}

/// Makes a reminder: `title`, `next_at` and `frequency`.
#[utoipa::path(post, path = "/api/projects/{team_id}/reminders/", operation_id = "createReminder",
    tag = TAG, params(("team_id" = i64, Path)), request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    body: Body,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let fields = read(&body)?;
    let missing = |attr: &'static str| move || ApiError::invalid(attr, "This field is required.");
    let made: Option<Value> = sqlx::query_scalar(concat!(
        "INSERT INTO reminders (team_id, user_id, title, frequency, next_at)
         SELECT $1, $2, $3, $4, $5 WHERE (SELECT count(*) FROM reminders
             WHERE team_id = $1 AND user_id = $2) < $6
         RETURNING ",
        reminder_json!()
    ))
    .bind(access.team.id)
    .bind(person(&access)?)
    .bind(fields.title.ok_or_else(missing("title"))?)
    .bind(fields.frequency.unwrap_or_else(|| "once".into()))
    .bind(fields.next_at.ok_or_else(missing("next_at"))?)
    .bind(MOST_REMINDERS)
    .fetch_optional(&context.postgres)
    .await?;
    let made = made.ok_or_else(|| {
        let detail = format!("No more than {MOST_REMINDERS} reminders are possible.");
        ApiError::invalid("title", detail)
    })?;
    Ok((StatusCode::CREATED, Json(made)))
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/reminders/{id}/",
    operation_id = "updateReminder", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)), request_body = Object,
    responses((status = 200, body = Object), (status = 404, body = ErrorBody)))]
async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let fields = read(&body)?;
    let changed: Option<Value> = sqlx::query_scalar(concat!(
        "UPDATE reminders SET title = coalesce($4, title), frequency = coalesce($5, frequency),
             next_at = coalesce($6, next_at),
             first_at = CASE WHEN coalesce($5, frequency) = frequency
                 AND coalesce($6, next_at) IS NOT DISTINCT FROM next_at THEN first_at END
         WHERE id = $1 AND team_id = $2 AND user_id = $3 RETURNING ",
        reminder_json!()
    ))
    .bind(id)
    .bind(access.team.id)
    .bind(person(&access)?)
    .bind(fields.title)
    .bind(fields.frequency)
    .bind(fields.next_at)
    .fetch_optional(&context.postgres)
    .await?;
    Ok(Json(changed.ok_or(ApiError::NotFound)?))
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/reminders/{id}/",
    operation_id = "deleteReminder", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    responses((status = 204), (status = 404, body = ErrorBody)))]
async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = access(&context, &headers, team, WRITE).await?;
    let done = sqlx::query("DELETE FROM reminders WHERE id = $1 AND team_id = $2 AND user_id = $3")
        .bind(id)
        .bind(access.team.id)
        .bind(person(&access)?)
        .execute(&context.postgres)
        .await?;
    match done.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lists_are_cut() {
        assert_eq!(section("New insights", 0, &[]), None);
        let names = ["a".to_owned(), "b".to_owned()];
        assert_eq!(
            section("New insights", 7, &names).unwrap(),
            "New insights: 7\n- a\n- b\n- and 5 more"
        );
        assert_eq!(
            section("New errors", 2, &names).unwrap(),
            "New errors: 2\n- a\n- b"
        );
    }

    /// Somebody with a confirmed address in the organisation of the tests.
    async fn reader(context: &Context, settings: Value) -> i64 {
        let user: i64 = sqlx::query_scalar(
            "INSERT INTO users (email, name, email_verified_at, settings)
             VALUES (gen_random_uuid() || '@example.com', 'Robin', now(), $1) RETURNING id",
        )
        .bind(json!({ "notifications": settings }))
        .fetch_one(&context.postgres)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO organization_members (organization_id, user_id, level)
             VALUES ('00000000-0000-0000-0000-000000000001', $1, 1)",
        )
        .bind(user)
        .execute(&context.postgres)
        .await
        .unwrap();
        user
    }

    /// Of one project: other tests make some in the same organization.
    async fn subjects(context: &Context, team: &app_core::teams::Team, user: i64) -> Vec<String> {
        let find =
            "SELECT subject FROM notices WHERE team_id = $1 AND user_id = $2 ORDER BY subject";
        sqlx::query_scalar(find)
            .bind(team.id)
            .bind(user)
            .fetch_all(&context.postgres)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn each_reason_makes_one_mail() {
        let context = app_core::testing::context();
        app_core::testing::seed(&context).await;
        let team = app_core::testing::new_team(&context).await;
        let wants = json!({ "issue_assigned": true, "pipeline_failed": "own" });
        let ann = reader(&context, wants).await;
        // Who has chosen nothing gets nothing but their own reminders, also as the maker.
        let quiet = reader(&context, json!({})).await;
        let all = reader(&context, json!({ "pipeline_failed": "all" })).await;
        let wants = json!({
            "issue_assigned": true, "pipeline_failed": "all", "muted_teams": [team.id],
        });
        let muted = reader(&context, wants).await;
        // These cannot open the project any more, so nothing of it goes to them.
        let wants = json!({ "issue_assigned": true, "pipeline_failed": "all" });
        let gone = reader(&context, wants.clone()).await;
        let locked = reader(&context, wants).await;
        for (change, user) in [
            ("UPDATE users SET is_active = false WHERE id = $1", gone),
            (
                "UPDATE users SET second_factor_due = true WHERE id = $1",
                locked,
            ),
        ] {
            let change = sqlx::query(change).bind(user);
            change.execute(&context.postgres).await.unwrap();
        }
        for user in [ann, quiet, all, muted, gone, locked] {
            sqlx::query(
                "WITH issue AS (INSERT INTO error_issues (id, team_id, name, assignee_id)
                     VALUES (gen_random_uuid(), $1, 'TypeError', $2) RETURNING id)
                 INSERT INTO activity_log
                     (organization_id, team_id, user_id, scope, item_id, action, detail)
                 SELECT $3, $1, 1, 'ErrorTrackingIssue', id, 'assigned',
                     jsonb_build_object('assignee', $2) FROM issue",
            )
            .bind(team.id)
            .bind(user)
            .bind(team.organization_id)
            .execute(&context.postgres)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO reminders (team_id, user_id, title, frequency, next_at)
                 VALUES ($1, $2, 'Look at churn', 'weekly', now() - interval '1 minute')",
            )
            .bind(team.id)
            .bind(user)
            .execute(&context.postgres)
            .await
            .unwrap();
        }
        for (name, maker) in [("Hook", ann), ("Other", quiet)] {
            sqlx::query(
                "INSERT INTO destinations
                     (team_id, name, template_id, created_by, failures, failing_since)
                 VALUES ($1, $2, 'webhook', $3, 9, now())",
            )
            .bind(team.id)
            .bind(name)
            .bind(maker)
            .execute(&context.postgres)
            .await
            .unwrap();
        }
        look(&context).await.unwrap();
        look(&context).await.unwrap();
        assert_eq!(
            subjects(&context, &team, ann).await,
            [
                "Assigned to you: TypeError",
                "Failing: Hook",
                "Reminder: Look at churn"
            ]
        );
        assert_eq!(
            subjects(&context, &team, quiet).await,
            ["Reminder: Look at churn"]
        );
        assert_eq!(
            subjects(&context, &team, all).await,
            ["Failing: Hook", "Failing: Other", "Reminder: Look at churn"]
        );
        for user in [muted, gone, locked] {
            assert_eq!(subjects(&context, &team, user).await, [""; 0]);
        }
        let next: DateTime<Utc> =
            sqlx::query_scalar("SELECT next_at FROM reminders WHERE user_id = $1")
                .bind(ann)
                .fetch_one(&context.postgres)
                .await
                .unwrap();
        assert!(next > Utc::now() + chrono::Duration::days(6));
    }

    #[tokio::test]
    async fn a_monthly_reminder_keeps_its_day_and_its_hour() {
        let context = app_core::testing::context();
        app_core::testing::seed(&context).await;
        let team = app_core::testing::new_team(&context).await;
        let user = reader(&context, json!({})).await;
        // Never committed, so that the job of another test leaves it alone.
        let mut db = context.postgres.begin().await.unwrap();
        sqlx::query("UPDATE teams SET timezone = 'Europe/Berlin' WHERE id = $1")
            .bind(team.id)
            .execute(&mut *db)
            .await
            .unwrap();
        let time = |text: &str| -> DateTime<Utc> { text.parse().unwrap() };
        for (frequency, first, later) in [
            (
                "monthly",
                "2023-01-31T08:00:00Z",
                // In April the clock is one hour ahead.
                [
                    "2023-02-28T08:00:00Z",
                    "2023-03-31T07:00:00Z",
                    "2023-04-30T07:00:00Z",
                ],
            ),
            (
                "weekly",
                "2023-03-16T08:00:00Z",
                [
                    "2023-03-23T08:00:00Z",
                    "2023-03-30T07:00:00Z",
                    "2023-04-06T07:00:00Z",
                ],
            ),
            (
                "daily",
                "2023-03-24T08:00:00Z",
                [
                    "2023-03-25T08:00:00Z",
                    "2023-03-26T07:00:00Z",
                    "2023-03-27T07:00:00Z",
                ],
            ),
        ] {
            let id: i64 = sqlx::query_scalar(
                "INSERT INTO reminders (team_id, user_id, title, frequency, next_at)
                 VALUES ($1, $2, 'Look', $3, $4) RETURNING id",
            )
            .bind(team.id)
            .bind(user)
            .bind(frequency)
            .bind(time(first))
            .fetch_one(&mut *db)
            .await
            .unwrap();
            let mut now = time(first);
            for expected in later {
                advance(&mut db, now).await.unwrap();
                now = sqlx::query_scalar("SELECT next_at FROM reminders WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *db)
                    .await
                    .unwrap();
                assert_eq!(now, time(expected), "{frequency}");
            }
            // One that was missed for long comes once, on its next day.
            advance(&mut db, time("2024-02-10T00:00:00Z"))
                .await
                .unwrap();
            let next: DateTime<Utc> =
                sqlx::query_scalar("SELECT next_at FROM reminders WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *db)
                    .await
                    .unwrap();
            let next_day = match frequency {
                "monthly" => "2024-02-29T08:00:00Z",
                "weekly" => "2024-02-15T08:00:00Z",
                _ => "2024-02-10T08:00:00Z",
            };
            assert_eq!(next, time(next_day), "{frequency}");
        }
    }
}
