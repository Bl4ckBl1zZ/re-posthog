//! The job. See the module for its steps.

use std::time::Duration;

use app_core::clickhouse;
use app_core::context::Context;
use app_core::ids::TeamId;
use app_core::jobs::{JobError, JobHandler};
use app_core::log::{Consumer, LogError, Stream};
use app_core::migration;
use app_persons::EventsLock;
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::Value;
use sqlx::AssertSqlSafe;
use tokio_util::sync::CancellationToken;

use crate::request::{self, Deletion, State};

/// Rows per transaction, so that nobody waits long for a lock.
const ROWS: i64 = 5_000;
/// One statement on many events of a small machine takes long.
const TIMEOUT: Duration = Duration::from_secs(6 * 3600);
const FILES: usize = 1_000;
/// Other processes can take a team for known for so long after its row is gone, and store
/// what they get for it.
const UNSEEN: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 6 });

fn retry(error: impl std::fmt::Display) -> JobError {
    JobError::Retry(error.to_string())
}

pub(crate) struct DeleteDue;

#[async_trait]
impl JobHandler for DeleteDue {
    fn kind(&self) -> &'static str {
        "data.delete_due"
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
        stop: CancellationToken,
    ) -> Result<(), JobError> {
        let due: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM data_deletions
             WHERE state = 'running' OR state = 'waiting' AND due_at <= now() ORDER BY id",
        )
        .fetch_all(&context.postgres)
        .await
        .map_err(retry)?;
        // One that fails does not hold up the others.
        let mut failed = None;
        for id in due {
            match erase(context, id, &stop).await {
                Ok(()) => {}
                Err(_) if stop.is_cancelled() => return Err(retry("the server stops")),
                Err(error) => {
                    tracing::error!(id, %error, "cannot delete all data yet");
                    failed = Some(error);
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }
}

/// Also goes on with one that was stopped.
pub(crate) async fn erase(
    context: &Context,
    id: i64,
    stop: &CancellationToken,
) -> Result<(), JobError> {
    // No other job changes stored events meanwhile, and none starts to.
    let mut lock = EventsLock::wait(context, stop).await?;
    // The migration compares what it copied. It is asked again in five minutes.
    if migration::is_open(&context.postgres).await.map_err(retry)? {
        return Ok(());
    }
    let Some(deletion) = start(context, id).await.map_err(retry)? else {
        return Ok(());
    };
    let teams: Vec<TeamId> = deletion.team_ids.iter().copied().map(TeamId).collect();
    context.teams.forget(&teams).await;
    tokio::select! {
        () = stop.cancelled() => return Err(retry("the server stops")),
        () = tokio::time::sleep(UNSEEN) => {}
    }
    // From here on, what arrives is dropped, and this is the last of what was stored.
    for stream in [Stream::Events, Stream::Replay, Stream::Logs] {
        settled(context, stream, stop).await?;
    }
    nothing_set_aside(context).await?;
    lock.flush(context).await?;
    for team in &deletion.team_ids {
        app_replay::delete_team(context, stop, TeamId(*team)).await?;
    }
    for owned in postgres_tables(context, &deletion).await? {
        empty(context, &owned, stop).await?;
    }
    let teams: Vec<String> = deletion.team_ids.iter().map(i64::to_string).collect();
    for table in clickhouse_tables(context).await? {
        go_on(stop)?;
        let quoted = format!("`{table}`");
        let done = context.clickhouse.delete_rows(
            &quoted,
            "toString(team_id) IN {teams:Array(String)}",
            TIMEOUT,
            |delete| delete.param_array("teams", &teams),
        );
        done.await.map_err(retry)?;
        unmask(context, &table, &mut lock, stop).await?;
    }
    for team in &deletion.team_ids {
        files(context, &format!("media/{team}/"), stop).await?;
    }
    check(context, &deletion, &teams).await?;
    sqlx::query("UPDATE data_deletions SET state = 'done', finished_at = now() WHERE id = $1")
        .bind(id)
        .execute(&context.postgres)
        .await
        .map_err(retry)?;
    tracing::info!(id, "all data of a deletion is gone");
    Ok(())
}

fn go_on(stop: &CancellationToken) -> Result<(), JobError> {
    match stop.is_cancelled() {
        true => Err(retry("the server stops")),
        false => Ok(()),
    }
}

/// Deletes the rows of accounts, after which nothing can be written for its teams, and it
/// cannot be cancelled. `None` if there is nothing to do.
async fn start(context: &Context, id: i64) -> sqlx::Result<Option<Deletion>> {
    let mut transaction = context.postgres.begin().await?;
    let found: Option<Deletion> =
        sqlx::query_as("SELECT * FROM data_deletions WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *transaction)
            .await?;
    let Some(mut deletion) = found else {
        return Ok(None);
    };
    match deletion.state {
        State::Running => return Ok(Some(deletion)),
        State::Done | State::Cancelled => return Ok(None),
        State::Waiting => {}
    }
    // The request is refused already. This is for one that came another way.
    if deletion.kind == "team" && request::others_need(&mut transaction, &deletion.target).await? {
        tracing::warn!(
            id,
            "not deleting the first environment of a project that has others. Cancel it, \
             or delete the project"
        );
        return Ok(None);
    }
    let table = request::table(&deletion.kind);
    // Whoever cancels takes the mark away. A row that is gone went with another deletion.
    let is_live: Option<bool> = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT deletion_requested_at IS NULL FROM {table} WHERE id::text = $1 FOR UPDATE"
    )))
    .bind(&deletion.target)
    .fetch_optional(&mut *transaction)
    .await?;
    if is_live == Some(true) {
        sqlx::query(
            "UPDATE data_deletions SET state = 'cancelled', finished_at = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        return Ok(None);
    }
    let now = request::members(&mut transaction, &deletion.kind, &deletion.target).await?;
    for (known, now) in [
        (&mut deletion.project_ids, now.0),
        (&mut deletion.team_ids, now.1),
    ] {
        known.extend(now);
        known.sort_unstable();
        known.dedup();
    }
    let deletion = sqlx::query_as(
        "UPDATE data_deletions SET state = 'running', started_at = now(), project_ids = $2,
             team_ids = $3 WHERE id = $1 RETURNING *",
    )
    .bind(id)
    .bind(&deletion.project_ids)
    .bind(&deletion.team_ids)
    .fetch_one(&mut *transaction)
    .await?;
    let there = replaced(&mut transaction, None).await?;
    let Deletion { target, .. } = &deletion;
    sqlx::query(AssertSqlSafe(format!(
        "DELETE FROM {table} WHERE id::text = $1"
    )))
    .bind(target)
    .execute(&mut *transaction)
    .await?;
    let left = replaced(&mut transaction, Some(&there)).await?;
    sqlx::query("DELETE FROM migration_replaced WHERE id = ANY($1) AND id <> ALL($2)")
        .bind(&there)
        .bind(&left)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(Some(deletion))
}

/// Old values of settings, from a copy, whose row is there now. They have no project, so
/// those that go are found by the rows that go with it. `among`: only these.
async fn replaced(db: &mut sqlx::PgConnection, among: Option<&[i64]>) -> sqlx::Result<Vec<i64>> {
    // The copy has names of its own for some tables.
    let tables: Vec<(String, String)> = sqlx::query_as(
        "SELECT entity, quote_ident(name) FROM (
             SELECT DISTINCT entity, CASE entity
                 WHEN 'old_dashboard_tiles' THEN 'dashboard_tiles'
                 WHEN 'team_secret_tokens' THEN 'team_secret_keys'
                 WHEN 'user_places' THEN 'users'
                 ELSE entity END AS name
             FROM migration_replaced) e
         WHERE to_regclass(quote_ident(name)) IS NOT NULL ORDER BY entity",
    )
    .fetch_all(&mut *db)
    .await?;
    let mut found = vec![];
    for (entity, table) in tables {
        let ids: Vec<i64> = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT id FROM migration_replaced r
             WHERE entity = $1 AND ($2::bigint[] IS NULL OR id = ANY($2))
                 AND EXISTS (SELECT FROM {table} t WHERE to_jsonb(t) @> r.key::jsonb)"
        )))
        .bind(entity)
        .bind(among)
        .fetch_all(&mut *db)
        .await?;
        found.extend(ids);
    }
    Ok(found)
}

/// Waits until what is in the log now is stored or dropped.
async fn settled(
    context: &Context,
    stream: Stream,
    stop: &CancellationToken,
) -> Result<(), JobError> {
    let unreadable = |_: LogError| retry("the log cannot be read");
    let end = context.log.bounds(stream).await.map_err(unreadable)?.end;
    for _ in 0..120 {
        match context.log.position(stream, Consumer::Ingest).await {
            Ok(position) if position.committed >= end => return Ok(()),
            Ok(_) => {}
            // Nobody has ever read this stream.
            Err(LogError::NotRegistered) => return Ok(()),
            Err(error) => return Err(unreadable(error)),
        }
        tokio::select! {
            () = stop.cancelled() => return Err(retry("the server stops")),
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
    Err(retry("data is waiting to be stored"))
}

/// Events can also wait in files outside the log. Those of teams that are gone are dropped
/// soon, but not while nothing can be stored, so this is asked again by the next run. The
/// tokens of what is deleted are gone too: any token without a team can be one of them.
async fn nothing_set_aside(context: &Context) -> Result<(), JobError> {
    let directory = context.config.data_dir.clone();
    let found = tokio::task::spawn_blocking(move || app_ingest::set_aside(&directory));
    let found = found.await.map_err(retry)?.map_err(retry)?;
    for token in found.unwrap_or_default().keys() {
        let team = context.teams.by_token_to_store(token).await;
        if team.map_err(retry)?.is_none() {
            return Err(retry("events that are set aside are still on the disk"));
        }
    }
    Ok(())
}

/// Rows of one table that belong to what is deleted.
pub(crate) struct Owned {
    table: String,
    condition: &'static str,
    ids: Vec<String>,
}

/// By the names of their columns, so that new tables are found too.
pub(crate) async fn postgres_tables(
    context: &Context,
    deletion: &Deletion,
) -> Result<Vec<Owned>, JobError> {
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT quote_ident(c.table_name), c.column_name::text
         FROM information_schema.columns c
         JOIN information_schema.tables t USING (table_schema, table_name)
         WHERE c.table_schema = current_schema() AND t.table_type = 'BASE TABLE'
             AND c.column_name IN ('team_id', 'project_id', 'organization_id')
         ORDER BY c.table_name, c.column_name",
    )
    .fetch_all(&context.postgres)
    .await
    .map_err(retry)?;
    let text = |ids: &[i64]| ids.iter().map(i64::to_string).collect::<Vec<_>>();
    let teams = text(&deletion.team_ids);
    let mut tables: Vec<Owned> = columns
        .into_iter()
        .map(|(table, column)| {
            let (condition, ids) = match column.as_str() {
                "team_id" => ("team_id = ANY($1::text[]::bigint[])", teams.clone()),
                "project_id" => (
                    "project_id = ANY($1::text[]::bigint[])",
                    text(&deletion.project_ids),
                ),
                _ if deletion.kind == "organization" => (
                    "organization_id = ANY($1::text[]::uuid[])",
                    vec![deletion.target.clone()],
                ),
                _ => ("organization_id = ANY($1::text[]::uuid[])", vec![]),
            };
            Owned {
                table,
                condition,
                ids,
            }
        })
        .collect();
    // What waits to be done for a team has it inside.
    let waiting = "(payload->>'team_id' = ANY($1) OR payload->>'team' = ANY($1))";
    for (table, condition) in [
        ("person_outbox", waiting),
        (
            "jobs",
            "state <> 'running'
             AND (payload->>'team_id' = ANY($1) OR payload->>'team' = ANY($1))",
        ),
    ] {
        tables.push(Owned {
            table: table.into(),
            condition,
            ids: teams.clone(),
        });
    }
    tables.retain(|owned| !owned.ids.is_empty());
    Ok(tables)
}

async fn empty(context: &Context, owned: &Owned, stop: &CancellationToken) -> Result<(), JobError> {
    let Owned {
        table, condition, ..
    } = owned;
    let delete = format!(
        "DELETE FROM {table} WHERE ctid = ANY(ARRAY(
             SELECT ctid FROM {table} WHERE {condition} LIMIT $2))"
    );
    loop {
        go_on(stop)?;
        let done = sqlx::query(AssertSqlSafe(delete.as_str()))
            .bind(&owned.ids)
            .bind(ROWS)
            .execute(&context.postgres)
            .await
            .map_err(|error| retry(format!("{table}: {error}")))?;
        if done.rows_affected() == 0 {
            return Ok(());
        }
    }
}

/// Those that hold rows of teams.
pub(crate) async fn clickhouse_tables(context: &Context) -> Result<Vec<String>, JobError> {
    #[derive(Deserialize)]
    struct Table {
        name: String,
    }
    let tables = context.clickhouse.statement(
        "SELECT DISTINCT t.name AS name FROM system.tables t
         JOIN system.columns c ON c.database = t.database AND c.table = t.name
         WHERE t.database = currentDatabase() AND c.name = 'team_id'
             AND t.engine LIKE '%MergeTree' ORDER BY name",
    );
    let tables: Vec<Table> = tables.rows().await.map_err(retry)?;
    Ok(tables.into_iter().map(|table| table.name).collect())
}

/// Deleted rows are only marked at first. This takes them off the disk.
async fn unmask(
    context: &Context,
    table: &str,
    lock: &mut EventsLock,
    stop: &CancellationToken,
) -> Result<(), JobError> {
    let marked = context.clickhouse.statement(
        "SELECT name FROM system.parts WHERE database = currentDatabase()
             AND table = {table:String} AND active AND has_lightweight_delete LIMIT 1",
    );
    let marked = marked.param("table", table).execute().await;
    if marked.map_err(retry)?.is_empty() {
        return Ok(());
    }
    let apply = format!("ALTER TABLE `{table}` APPLY DELETED MASK");
    lock.change(context.clickhouse.statement(apply), stop).await
}

async fn files(context: &Context, prefix: &str, stop: &CancellationToken) -> Result<(), JobError> {
    loop {
        go_on(stop)?;
        let keys = context.blobs.list(prefix, prefix, FILES).await;
        let keys = keys.map_err(retry)?;
        if keys.is_empty() {
            return Ok(());
        }
        for key in keys {
            context.blobs.delete(&key).await.map_err(retry)?;
        }
    }
}

/// An error names the first table that still has something.
pub(crate) async fn check(
    context: &Context,
    deletion: &Deletion,
    teams: &[String],
) -> Result<(), JobError> {
    for Owned {
        table,
        condition,
        ids,
    } in postgres_tables(context, deletion).await?
    {
        let count = format!("SELECT count(*) FROM {table} WHERE {condition}");
        let count: i64 = sqlx::query_scalar(AssertSqlSafe(count))
            .bind(&ids)
            .fetch_one(&context.postgres)
            .await
            .map_err(retry)?;
        if count > 0 {
            return Err(retry(format!("{count} rows are left in {table}")));
        }
    }
    for table in clickhouse_tables(context).await? {
        let left: Result<_, clickhouse::Error> = context
            .clickhouse
            .statement(format!(
                "SELECT team_id FROM `{table}`
                 WHERE toString(team_id) IN {{teams:Array(String)}} LIMIT 1"
            ))
            .param_array("teams", teams)
            .setting("use_query_condition_cache", 0)
            .timeout(TIMEOUT)
            .execute()
            .await;
        if !left.map_err(retry)?.is_empty() {
            return Err(retry(format!("rows are left in {table} of ClickHouse")));
        }
    }
    Ok(())
}
