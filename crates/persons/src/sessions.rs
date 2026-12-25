//! Keeps the ClickHouse table `sessions` equal to the events that it is made from.
//!
//! New events add to it by themselves: see `migrations/clickhouse/0013_sessions.sql` and
//! `0015_session_counts.sql`, which has the view as it is now.
//! Whatever deletes stored events first [`mark`]s their sessions, and [`refresh`] makes
//! these again afterwards. Marks stay in a table until that is done, also over a crash.
//! Events that arrive in between do no harm: the same event can be added twice.

use std::time::{Duration, Instant};

use app_core::clickhouse::{ClickHouse, Statement};
use app_core::context::Context;
use app_core::jobs::{JobError, JobHandler};
use app_core::migration;
use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::events::{Alone, Retry, TIMEOUT};

const MIGRATION: &str = include_str!("../../../migrations/clickhouse/0015_session_counts.sql");

/// Days that the daily check compares. Later changes of older events are marked.
const CHECKED_DAYS: u32 = 3;

/// Events whose sessions are made in one query. Half a million took 180 MB, and five million
/// more than the 1 GB that a query may have. A million took 0.7 GB before there were counts, and
/// each session now has four more sets, so this leaves room.
const EVENTS_AT_ONCE: u64 = if cfg!(test) { 1_000 } else { 500_000 };

/// How many parts the events that meet `condition` need.
async fn parts<'a>(
    clickhouse: &'a ClickHouse,
    condition: &str,
    with: impl Fn(Statement<'a>) -> Statement<'a>,
) -> Result<u64, Retry> {
    #[derive(Deserialize)]
    struct Count {
        parts: u32,
    }
    let sql = format!(
        "SELECT toUInt32(greatest(1, intDiv(count() + {EVENTS_AT_ONCE} - 1, {EVENTS_AT_ONCE}))) AS parts
         FROM events AS e WHERE ({condition}) AND e.session_id != ''"
    );
    let counted = with(limited(clickhouse.statement(sql))).rows::<Count>();
    Ok(counted.await?.first().map_or(1, |row| row.parts.into()))
}

/// Adds the sessions of the events that meet `condition`, some of them at a time. `with` gives
/// the parameters of the condition.
async fn make<'a>(
    clickhouse: &'a ClickHouse,
    condition: &str,
    with: impl Fn(Statement<'a>) -> Statement<'a>,
) -> Result<(), Retry> {
    let parts = parts(clickhouse, condition, &with).await?;
    for part in 0..parts {
        let part = format!("({condition}) AND cityHash64(e.session_id) % {parts} = {part}");
        let add = format!("INSERT INTO sessions {}", made_from_events(&part));
        with(limited(clickhouse.statement(add))).execute().await?;
    }
    Ok(())
}

/// The view's query, for the events that meet `condition`.
fn made_from_events(condition: &str) -> String {
    let view = MIGRATION.split("MODIFY QUERY\n").nth(1).unwrap_or_default();
    let query = view.trim_end().trim_end_matches(';');
    // Without FINAL, an event that was replaced would count with its old values.
    let query = query.replace("FROM events AS e", "FROM events AS e FINAL");
    let condition = format!("WHERE ({condition}) AND e.session_id != ''");
    query.replace("WHERE e.session_id != ''", &condition)
}

/// Remembers the sessions of all events that meet `condition`. Run this before they are
/// changed, with the parameters of the condition.
pub(crate) fn mark<'a>(clickhouse: &'a ClickHouse, condition: &str) -> Statement<'a> {
    let sql = format!(
        "INSERT INTO sessions_changed (day, team_id, session_key)
         SELECT DISTINCT toDate(timestamp), team_id, cityHash64(session_id)
         FROM events WHERE ({condition}) AND session_id != ''"
    );
    clickhouse.statement(sql).timeout(TIMEOUT)
}

fn limited(statement: Statement<'_>) -> Statement<'_> {
    statement
        .timeout(TIMEOUT)
        .setting("max_threads", 2)
        .setting("max_bytes_before_external_group_by", 300_000_000)
        .setting("max_partitions_per_insert_block", 0)
}

#[derive(Deserialize)]
struct Marked {
    day: String,
    until: String,
    marks: u32,
}

/// Queries read the events while there are marks: `has_sessions` in
/// `crates/query/src/execute.rs`. They know that for sure after this time.
const QUERIES_ASK_AGAIN: Duration = Duration::from_secs(3);

/// Returns when no query reads the table any more, so that nobody sees it without the
/// sessions that are made again.
async fn no_reader(clickhouse: &ClickHouse, stop: &CancellationToken) -> Result<(), Retry> {
    let wait = async |time| {
        tokio::select! {
            () = stop.cancelled() => Err(Retry::from("stopped")),
            () = tokio::time::sleep(time) => Ok(()),
        }
    };
    wait(QUERIES_ASK_AGAIN).await?;
    // Queries end after 5 minutes at the latest, those of insights.
    for _ in 0..330 {
        let readers = clickhouse.statement(
            "SELECT 1 FROM system.processes WHERE current_database = currentDatabase()
                 AND position(query, 'FROM sessions WHERE team_id = ') > 0
                 AND query_id != queryID() LIMIT 1",
        );
        if readers.execute().await?.is_empty() {
            return Ok(());
        }
        wait(Duration::from_secs(1)).await?;
    }
    Err("queries read the sessions for too long".into())
}

/// Days whose sessions are made again in one round. ClickHouse looks at the whole table in each
/// round, so one for every day took minutes for a person with events on many days.
const DAYS_AT_ONCE: usize = 31;
/// Marks of a round, unless one day alone has more: ClickHouse has all of them in memory.
const MARKS_AT_ONCE: u64 = 500_000;

/// The days of each round.
fn rounds(mut marked: &[Marked]) -> impl Iterator<Item = &[Marked]> {
    std::iter::from_fn(move || {
        let mut marks = 0;
        let fits = marked.iter().take(DAYS_AT_ONCE).take_while(|one| {
            marks += u64::from(one.marks);
            marks <= MARKS_AT_ONCE
        });
        let days = fits.count().max(1).min(marked.len());
        let (round, rest) = marked.split_at(days);
        marked = rest;
        (!round.is_empty()).then_some(round)
    })
}

/// The marks of `days`. Not those that came after the days were read: each day has its own time.
const MARKED: &str = "day IN {days:Array(Date)} AND marked_at <= fromUnixTimestamp64Micro(
    toInt64OrZero(arrayElement({until:Array(String)}, indexOf({days:Array(Date)}, day))), 'UTC')";

fn with_days<'a>(statement: Statement<'a>, days: &[Marked]) -> Statement<'a> {
    let statement = statement.param_array("days", days.iter().map(|one| &one.day));
    statement.param_array("until", days.iter().map(|one| &one.until))
}

/// Makes all marked sessions again. Every job that takes the lock does this first, for
/// marks that a crash has left.
pub(crate) async fn refresh(
    context: &Context,
    alone: &mut Alone,
    stop: &CancellationToken,
) -> Result<(), Retry> {
    let clickhouse = &context.clickhouse;
    let marks = format!("SELECT day, team_id, session_key FROM sessions_changed WHERE {MARKED}");
    // Parts of sessions may be there twice while this goes on, which does no harm.
    let marked = clickhouse.statement(
        "SELECT toString(day) AS day, toString(toUnixTimestamp64Micro(max(marked_at))) AS until,
             toUInt32(least(count(), 1000000000)) AS marks
         FROM sessions_changed GROUP BY day ORDER BY day DESC",
    );
    let marked = marked.rows::<Marked>().await?;
    if marked.is_empty() {
        return Ok(());
    }
    // Events that arrive from now on add rows that are right, also to these sessions.
    let now = Utc::now().timestamp_micros();
    no_reader(clickhouse, stop).await?;
    for days in rounds(&marked) {
        let remove =
            format!("day IN {{days:Array(Date)}} AND (day, team_id, session_key) IN ({marks})");
        // A session that somebody uses at this moment always has new rows. Older ones that
        // are left mean that the delete was lost.
        let gone =
            format!("{remove} AND started_at <= fromUnixTimestamp64Micro({{now:Int64}}, 'UTC')");
        clickhouse
            .delete_rows_until("sessions", &remove, &gone, TIMEOUT, |statement| {
                with_days(statement, days).param("now", now)
            })
            .await?;
        let condition = format!(
            "toDate(timestamp) IN {{days:Array(Date)}}
             AND (toDate(timestamp), team_id, cityHash64(e.session_id)) IN ({marks})"
        );
        make(clickhouse, &condition, |statement| {
            with_days(statement, days)
        })
        .await?;
        let done = format!("ALTER TABLE sessions_changed DELETE WHERE {MARKED}");
        let done = with_days(limited(clickhouse.statement(done)), days);
        alone.change(done, stop).await?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Different {
    day: String,
    team_id: String,
    session_key: String,
}

/// A query for sessions that differ from their events. `events` and `sessions` are
/// conditions for the same part of both.
fn differing(events: &str, sessions: &str) -> String {
    let row =
        "cityHash64(distinct_id, person_id, started_at, ended_at, arraySort(pages), is_clicked,
        ifNull(least_page, 0), ifNull(greatest_page, 0),
        arraySort(views), arraySort(clicks), arraySort(screens), arraySort(urls),
        first_event, entry_url, end_url, click_url)";
    let from_events = made_from_events(events);
    format!(
        "SELECT toString(day) AS day, team_id, session_key FROM (
             SELECT day, team_id, session_key, 1 AS side, {row} AS value FROM ({from_events})
             UNION ALL
             SELECT day, team_id, session_key, 2 AS side, {row} AS value
             FROM (SELECT * FROM sessions FINAL WHERE {sessions})
         ) GROUP BY day, team_id, session_key
         HAVING groupBitXorIf(value, side = 1) != groupBitXorIf(value, side = 2)
             OR countIf(side = 1) != countIf(side = 2)"
    )
}

/// Marks sessions of the last days that differ from their events. Returns how many.
async fn compare(clickhouse: &ClickHouse, days: u32) -> Result<usize, Retry> {
    let mut marked = 0;
    for ago in 0..days {
        let of_day = format!("toDate(timestamp) = toDate(now('UTC')) - {ago}");
        let parts = parts(clickhouse, &of_day, |statement| statement).await?;
        let mut found = vec![];
        for part in 0..parts {
            // Events that are arriving now can be in one of both only.
            let sql = format!(
                "SELECT day, toString(team_id) AS team_id, toString(session_key) AS session_key
                 FROM ({}) WHERE (team_id, session_key) NOT IN (
                     SELECT team_id, cityHash64(session_id) FROM events
                     WHERE {of_day} AND created_at >= now() - INTERVAL 1 HOUR AND session_id != '')
                 LIMIT 100000",
                differing(
                    &format!("{of_day} AND cityHash64(e.session_id) % {parts} = {part}"),
                    &format!("day = toDate(now('UTC')) - {ago} AND session_key % {parts} = {part}"),
                )
            );
            found.extend(
                limited(clickhouse.statement(sql))
                    .rows::<Different>()
                    .await?,
            );
        }
        for part in found.chunks(2_000) {
            let rows = part.iter().map(|one| {
                let Different {
                    day,
                    team_id,
                    session_key,
                } = one;
                format!("('{day}', {team_id}, {session_key})")
            });
            let rows = rows.collect::<Vec<_>>().join(", ");
            let sql =
                format!("INSERT INTO sessions_changed (day, team_id, session_key) VALUES {rows}");
            clickhouse.statement(sql).execute().await?;
        }
        marked += found.len();
    }
    Ok(marked)
}

/// How many sessions of a team are not what its events say.
#[cfg(test)]
pub(crate) async fn wrong(clickhouse: &ClickHouse, team: app_core::ids::TeamId) -> String {
    let own = format!("team_id = {team}");
    let sql = format!("SELECT count() FROM ({})", differing(&own, &own));
    let found = clickhouse.statement(sql).execute().await.unwrap();
    String::from_utf8_lossy(&found).trim().to_owned()
}

/// Whether the sessions from before migration 0015 have their counts too.
async fn has_counts(clickhouse: &ClickHouse) -> Result<bool, Retry> {
    let rows = clickhouse.statement("SELECT 1 FROM sessions_ready WHERE has_counts LIMIT 1");
    Ok(!rows.execute().await?.is_empty())
}

async fn is_empty(clickhouse: &ClickHouse, table: &str) -> Result<bool, Retry> {
    let rows = clickhouse.statement(format!("SELECT 1 FROM {table} LIMIT 1"));
    Ok(rows.execute().await?.is_empty())
}

/// Makes the sessions of all days from their events, and then says that the table can be
/// used. After a stop it begins again.
async fn fill(clickhouse: &ClickHouse, stop: &CancellationToken) -> Result<(), Retry> {
    // What is there can have values of events that were replaced since. Events that arrive
    // from now on add their sessions, and it does no harm if they are read below as well.
    let empty = clickhouse.statement("TRUNCATE TABLE sessions");
    empty.timeout(TIMEOUT).execute().await?;
    add_all(clickhouse, stop).await
}

/// Inserts into `events` that began before a migration add sessions without what it brought.
/// Returns when there are none left.
async fn no_old_insert(clickhouse: &ClickHouse, stop: &CancellationToken) -> Result<(), Retry> {
    let began = Instant::now();
    // An insert ends after some minutes at the latest.
    while began.elapsed() < Duration::from_secs(900) {
        let old = clickhouse.statement(
            "SELECT 1 FROM system.processes WHERE current_database = currentDatabase()
                 AND startsWith(query, 'INSERT INTO events ') AND elapsed >= {since:Float64}
             LIMIT 1",
        );
        let old = old.param("since", began.elapsed().as_secs_f64());
        if old.execute().await?.is_empty() {
            return Ok(());
        }
        tokio::select! {
            () = stop.cancelled() => return Err("stopped".into()),
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
    Err("an insert of events takes too long".into())
}

/// Adds what the events of all days say, and then says that all of the table can be used. The
/// sessions that are there already are right, and stay readable: the same event can be added
/// twice. A part of a session that is not merged yet only has more rows.
async fn add_all(clickhouse: &ClickHouse, stop: &CancellationToken) -> Result<(), Retry> {
    #[derive(Deserialize)]
    struct Day {
        day: String,
    }
    no_old_insert(clickhouse, stop).await?;
    let days = clickhouse.statement(
        "SELECT DISTINCT toString(toDate(timestamp)) AS day FROM events
         WHERE session_id != '' ORDER BY day DESC",
    );
    for Day { day } in days.timeout(TIMEOUT).rows::<Day>().await? {
        let make = make(clickhouse, "toDate(timestamp) = {day:Date}", |statement| {
            statement.param("day", &day)
        });
        tokio::select! {
            () = stop.cancelled() => return Err("stopped".into()),
            done = make => { done?; }
        }
    }
    merge(clickhouse, stop).await?;
    let ready = "INSERT INTO sessions_ready (ready_at, has_counts) VALUES (now64(6, 'UTC'), true)";
    clickhouse.statement(ready).execute().await?;
    Ok(())
}

/// Makes one row of each session again, one month after the other. Without it, ClickHouse leaves
/// the rows that were there and those that were added in parts of their own for good, since no
/// new ones come to months that are over, and each list of sessions has to put them together.
async fn merge(clickhouse: &ClickHouse, stop: &CancellationToken) -> Result<(), Retry> {
    #[derive(Deserialize)]
    struct Month {
        id: String,
    }
    let months = clickhouse.statement(
        "SELECT partition_id AS id FROM system.parts
         WHERE active AND database = currentDatabase() AND table = 'sessions'
         GROUP BY partition_id HAVING count() > 1 ORDER BY id DESC",
    );
    for Month { id } in months.rows::<Month>().await? {
        // Without memory or disk for it, lists are slower, and have the same numbers.
        let sql = format!("OPTIMIZE TABLE sessions PARTITION ID '{id}' FINAL");
        let merged = clickhouse.statement(sql).timeout(TIMEOUT);
        tokio::select! {
            () = stop.cancelled() => return Err("stopped".into()),
            merged = merged.execute() => if let Err(error) = merged {
                tracing::warn!(month = id, %error, "the sessions of a month were not merged");
            }
        }
    }
    Ok(())
}

/// Lets queries read the events, until the next run of [`KeepSessions`] has made all
/// sessions again.
pub async fn forget(clickhouse: &ClickHouse) -> Result<(), app_core::clickhouse::Error> {
    let ready = clickhouse.statement("TRUNCATE TABLE sessions_ready");
    ready.execute().await.map(drop)
}

/// Fills the table, and makes again what is marked.
pub(crate) struct KeepSessions;

#[async_trait]
impl JobHandler for KeepSessions {
    fn kind(&self) -> &'static str {
        "persons.keep_sessions"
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
        keep(context, &stop).await.map_err(|error| error.0)
    }
}

pub(crate) async fn keep(context: &Context, stop: &CancellationToken) -> Result<(), Retry> {
    let clickhouse = &context.clickhouse;
    let is_ready = !is_empty(clickhouse, "sessions_ready").await?;
    // A migration writes events again, with other values. All sessions are made again
    // when it is over, and queries do not read them before that.
    if migration::is_open(&context.postgres).await? {
        if is_ready {
            forget(clickhouse).await?;
        }
        return Ok(());
    }
    let has_counts = has_counts(clickhouse).await?;
    if is_ready && has_counts && is_empty(clickhouse, "sessions_changed").await? {
        return Ok(());
    }
    let mut alone = Alone::wait(context, stop).await?;
    if !is_ready {
        fill(clickhouse, stop).await?;
    } else if !has_counts {
        // First, because queries do not read the table while something is marked.
        refresh(context, &mut alone, stop).await?;
        tracing::info!("the counts of all sessions are being made from their events");
        add_all(clickhouse, stop).await?;
        tracing::info!("all sessions have their counts");
    }
    refresh(context, &mut alone, stop).await
}

/// Compares the last days with the events, once a day.
pub(crate) struct CheckSessions;

#[async_trait]
impl JobHandler for CheckSessions {
    fn kind(&self) -> &'static str {
        "persons.check_sessions"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(86_400))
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
        let checked = check(context, &stop).await;
        checked.map(drop).map_err(|error| error.0)
    }
}

/// Returns how many were wrong.
pub(crate) async fn check(context: &Context, stop: &CancellationToken) -> Result<usize, Retry> {
    // Without the counts, all sessions would differ.
    if !has_counts(&context.clickhouse).await? {
        return Ok(0);
    }
    let mut alone = Alone::wait(context, stop).await?;
    refresh(context, &mut alone, stop).await?;
    let wrong = compare(&context.clickhouse, CHECKED_DAYS).await?;
    if wrong > 0 {
        tracing::warn!(
            sessions = wrong,
            "sessions differed from their events and are made again"
        );
        refresh(context, &mut alone, stop).await?;
    }
    Ok(wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_has_few_days_and_marks() {
        let sizes = |marks: &[u32]| -> Vec<usize> {
            let marked: Vec<_> = marks
                .iter()
                .map(|marks| Marked {
                    day: String::new(),
                    until: String::new(),
                    marks: *marks,
                })
                .collect();
            rounds(&marked).map(<[Marked]>::len).collect()
        };
        assert!(sizes(&[]).is_empty());
        assert_eq!(sizes(&[1; 70]), [31, 31, 8]);
        assert_eq!(sizes(&[200_000; 5]), [2, 2, 1]);
        // A day with too many has its own round, and holds up none.
        assert_eq!(sizes(&[1, 900_000, 900_000, 1, 1]), [1, 1, 1, 2]);
    }
}
