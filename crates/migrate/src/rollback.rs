//! `migrate rollback`: the way back to the old instance.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use sqlx::Row as _;

use crate::copy::{self, CopyError, paused};
use crate::cutover::STEP;
use crate::history::{OnlyHere, Sent, Stay};
use crate::progress::{Progress as _, TargetProgress, UnitId};

/// Names in one line. The rest is only counted.
const NAMES: usize = 20;

/// Tables with the time a row was made, in the order in which they matter for going back.
const NEW: &[(&str, &str, &str)] = &[
    ("users", "created_at", "users"),
    (
        "personal_api_keys",
        "created_at",
        "personal API keys, which stop working",
    ),
    (
        "team_secret_keys",
        "created_at",
        "secret keys of environments, which stop working",
    ),
    (
        "teams",
        "created_at",
        "environments, whose tokens the old instance does not know",
    ),
    ("feature_flags", "created_at", "flags"),
    ("cohorts", "created_at", "cohorts"),
    ("insights", "created_at", "insights"),
    ("dashboards", "created_at", "dashboards"),
    ("annotations", "created_at", "annotations"),
    ("experiments", "created_at", "experiments"),
    ("surveys", "created_at", "surveys"),
    ("alerts", "created_at", "alerts"),
    ("subscriptions", "created_at", "subscriptions"),
    ("destinations", "created_at", "destinations"),
    ("batch_exports", "created_at", "batch exports"),
    ("ai_prompts", "created_at", "versions of AI prompts"),
    (
        "logs_sampling_rules",
        "created_at",
        "rules that leave out logs",
    ),
    ("logs_views", "created_at", "saved views of logs and traces"),
    (
        "early_access_features",
        "created_at",
        "early access features",
    ),
    (
        "person_deletions",
        "requested_at",
        "deleted persons, who come back",
    ),
    (
        "event_deletions",
        "requested_at",
        "deleted events, which come back",
    ),
    (
        "recording_deletions",
        "requested_at",
        "deleted recordings, which come back",
    ),
];

/// How to name a row of it, as SQL. Never an e-mail address or a key.
fn label(table: &str) -> &'static str {
    match table {
        "users" | "annotations" | "subscriptions" => "t.id::text",
        "personal_api_keys" => "format('%s of user %s', t.label, t.user_id)",
        "team_secret_keys" => "format('%s of environment %s', t.label, t.team_id)",
        "feature_flags" => "t.key",
        "insights" => "coalesce(nullif(t.name, ''), t.short_id)",
        "person_deletions" => "t.person_uuid::text",
        "event_deletions" => "t.event_uuid::text",
        "recording_deletions" => "t.session_id",
        _ => "t.name",
    }
}

fn names(list: &[String], count: usize) -> String {
    let mut text = list
        .iter()
        .take(NAMES)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if count > NAMES {
        let _ = write!(text, " and {} more", count - NAMES);
    }
    text
}

/// What was changed here and the old instance does not know.
pub async fn changes(target: &TargetProgress) -> Result<String, CopyError> {
    let unit = target.unit(&UnitId::new(STEP, copy::RUN)).await?;
    let since = unit.and_then(|unit| unit.completed_at);
    let run = target.unit(&UnitId::new(copy::STEP, copy::RUN)).await?;
    let copied: Option<DateTime<Utc>> =
        run.and_then(|unit| unit.cursor?["started_at"].as_str()?.parse().ok());
    let mut out = String::new();
    // Before the cutover everything since the last copy counts.
    let Some(from) = since.or(copied) else {
        out.push_str(
            "Nothing was copied yet. The old instance was only read, so just keep using it.\n",
        );
        return Ok(out);
    };
    let _ = writeln!(
        out,
        "Changed only here since {} ({}):",
        from.format("%Y-%m-%d %H:%M UTC"),
        if since.is_some() {
            "the cutover"
        } else {
            "the last copy"
        }
    );
    let mut any = false;
    for (table, column, what) in NEW {
        // Rows of the copy have the time of the source, except deletions, which have none.
        let copied = "NOT EXISTS (SELECT 1 FROM migration_copied c WHERE c.source = $2 \
                      AND c.entity = $3 AND c.key::jsonb = jsonb_build_object('id', t.id))";
        let copied = if column == &"created_at" {
            copied
        } else {
            "$2 <> $3"
        };
        let sql = format!(
            "SELECT {} FROM {table} t WHERE t.{column} > $1 AND {copied} ORDER BY t.{column}",
            label(table)
        );
        let found: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(from)
            .bind(target.source())
            .bind(table)
            .fetch_all(target.pool())
            .await?;
        if !found.is_empty() {
            any = true;
            let _ = writeln!(
                out,
                "- {} new {what}: {}",
                found.len(),
                names(&found, found.len())
            );
        }
    }
    // Security first: whoever was locked out here is active again there.
    let rows = sqlx::query(
        "SELECT scope, action, item_id, coalesce(max(f.key), max(i.name), max(d.name)) AS name, \
         max(l.user_id) FILTER (WHERE scope = 'PersonalAPIKey') AS owner \
         FROM activity_log l \
         LEFT JOIN feature_flags f ON l.scope = 'FeatureFlag' AND f.id::text = l.item_id \
         LEFT JOIN insights i ON l.scope = 'Insight' AND i.id::text = l.item_id \
         LEFT JOIN dashboards d ON l.scope = 'Dashboard' AND d.id::text = l.item_id \
         WHERE l.created_at > $1 GROUP BY scope, action, item_id \
         ORDER BY lower(scope) NOT IN ('user', 'personalapikey', 'organizationmembership', \
         'organization_member', 'personal_api_key', 'team_secret_key'), scope, action, \
         max(l.created_at)",
    )
    .bind(from)
    .fetch_all(target.pool())
    .await?;
    let mut changes: Vec<((String, String), Vec<String>)> = Vec::new();
    for row in &rows {
        let item: Option<String> = row.try_get("item_id")?;
        let mut item = item.unwrap_or_default();
        if let Some(name) = row.try_get::<Option<String>, _>("name")? {
            item = format!("{item} ({name})");
        }
        if let Some(owner) = row.try_get::<Option<i64>, _>("owner")? {
            item = format!("{item} of user {owner}");
        }
        let kind = (row.try_get("scope")?, row.try_get("action")?);
        match changes.last_mut().filter(|(last, _)| *last == kind) {
            Some((_, items)) => items.push(item),
            None => changes.push((kind, vec![item])),
        }
    }
    for ((scope, action), items) in &changes {
        any = true;
        let _ = writeln!(out, "- {scope} {action}: {}", names(items, items.len()));
    }
    if !any {
        out.push_str("- nothing that this program knows of\n");
    }
    Ok(out)
}

/// Switches off what the cutover has started, and says what goes on.
pub async fn start(target: &TargetProgress) -> Result<String, CopyError> {
    let mut out = String::new();
    if let Some(stopped) = paused::stop(target.pool()).await? {
        let _ = writeln!(
            out,
            "Switched off here: {} alerts, {} subscriptions, {} destinations, {} batch exports. \
             The next cutover starts them again. The migration is open again.",
            stopped.alerts, stopped.subscriptions, stopped.destinations, stopped.batch_exports
        );
        let forgotten = app_core::migration::forgotten_deletes(target.pool()).await?;
        if forgotten > 0 {
            let _ = writeln!(
                out,
                "{forgotten} persons were deleted here with their events, and their distinct ids \
                 are forgotten by now. Repeat these deletes at the old instance: another \
                 `migrate copy --events` cannot leave out all of their events."
            );
        }
    } else if app_core::migration::returned_at(target.pool())
        .await?
        .is_some()
    {
        out.push_str("The way back has begun already. Nothing was switched off now.\n");
    } else {
        out.push_str("There was no cutover, so there is nothing to switch off.\n");
    }
    // Made here, or switched on here by somebody.
    for (table, what, is_on) in [
        ("alerts", "alerts", "enabled"),
        ("subscriptions", "subscriptions", "enabled AND NOT deleted"),
        (
            "destinations",
            "destinations",
            "enabled AND deleted_at IS NULL",
        ),
        (
            "batch_exports",
            "batch exports",
            "enabled AND deleted_at IS NULL",
        ),
    ] {
        let sql = format!(
            "SELECT {} FROM {table} t WHERE {is_on} ORDER BY id",
            label(table)
        );
        let on: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .fetch_all(target.pool())
            .await?;
        if !on.is_empty() {
            let _ = writeln!(
                out,
                "- {} {what} go on sending from here: {}. Switch off those that shall not",
                on.len(),
                names(&on, on.len())
            );
        }
    }
    Ok(out)
}

/// What came here directly and is not at the old instance.
pub fn missing(found: &[OnlyHere], is_forwarded: bool) -> String {
    let mut out = String::from("Events and recordings that are only here:\n");
    if found.is_empty() {
        out.push_str("- none: the old instance has everything that came here\n");
        return out;
    }
    for only in found {
        if let (Some(first), Some(last)) = (only.first, only.last) {
            let time = |at: DateTime<Utc>| at.format("%Y-%m-%d %H:%M:%S").to_string();
            let _ = writeln!(
                out,
                "- environment {}: {} events, from {} to {} UTC. The first ones: {}",
                only.team,
                only.events,
                time(first),
                time(last),
                names(
                    &only
                        .examples
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>(),
                    only.examples.len()
                )
            );
        }
        if !only.recordings.is_empty() {
            let _ = writeln!(
                out,
                "- environment {}: {} recordings, or parts of them: {}",
                only.team,
                only.recordings.len(),
                names(&only.recordings, only.recordings.len())
            );
        }
        if only.deleted > 0 {
            let _ = writeln!(
                out,
                "  {} more belong to persons or events that were deleted here. They are not sent",
                only.deleted
            );
        }
        if only.is_new {
            let _ = writeln!(
                out,
                "  The old instance does not have this environment, so it cannot take them"
            );
        }
    }
    out.push_str(if is_forwarded {
        "Events are forwarded to the old instance, which can take a minute. Look again until none \
         is left.\n"
    } else {
        "Forwarding is not set up. `migrate rollback --send-events` sends the events there. \
         Recordings stay here.\n"
    });
    out
}

/// Events here that the comparison cannot see, by API token: the server has not stored them.
pub fn set_aside(found: Option<&BTreeMap<String, u64>>) -> String {
    let Some(found) = found else {
        return "Events that are set aside could not be counted: DATA_DIR is not the directory of \
                the server.\n"
            .into();
    };
    let count: u64 = found.values().sum();
    if count == 0 {
        return String::new();
    }
    format!(
        "{count} more events of {} projects are set aside here, because something about their \
         projects fails. They are not stored yet, so they are not counted above and cannot be \
         sent. The log of the server names the cause. Look again when it is solved.\n",
        found.len()
    )
}

/// Logs and spans that going back leaves behind.
pub fn missing_logs(found: &[Stay], is_forwarded: bool) -> String {
    let mut out = String::from("Logs and traces that are only here:\n");
    if found.is_empty() {
        out.push_str("- none\n");
        return out;
    }
    for stay in found {
        let time = |at: DateTime<Utc>| at.format("%Y-%m-%d %H:%M:%S").to_string();
        let _ = writeln!(
            out,
            "- environment {}: {} {}, from {} to {} UTC",
            stay.team,
            stay.rows,
            stay.what,
            time(stay.first),
            time(stay.last)
        );
    }
    out.push_str(if is_forwarded {
        "New ones are forwarded, which can take a minute. What is still here after some minutes \
         STAYS HERE if you go back: nothing sends it later, also not `--send-events`.\n"
    } else {
        "They STAY HERE if you go back: nothing sends them later, also not `--send-events`. With \
         MIRROR_URL and MIRROR_MARKER the next ones go to both.\n"
    });
    out
}

pub fn sent(sent: &Sent) -> String {
    let mut out = format!("{} events were sent to the old instance.\n", sent.events);
    if sent.not_stored > 0 {
        let _ = writeln!(
            out,
            "It took them, but {} of them cannot be found there after some minutes. Look with \
             `migrate rollback`, and run this again if they stay away",
            sent.not_stored
        );
    }
    if !sent.refused.is_empty() {
        let refused: Vec<String> = sent
            .refused
            .iter()
            .map(|(uuid, status)| format!("{uuid} (status {status})"))
            .collect();
        let _ = writeln!(
            out,
            "It refused {} for good, which stay only here: {}",
            refused.len(),
            names(&refused, refused.len())
        );
    }
    if sent.without_environment > 0 {
        let _ = writeln!(
            out,
            "{} events belong to environments that it does not have. They stay only here",
            sent.without_environment
        );
    }
    out
}

/// What stays after the cutover, and until when.
pub fn kept() -> String {
    format!(
        "For {} days this instance remembers which people are deleted here with their events, so \
         that going back and moving again does not bring them back. It keeps a hash of each \
         distinct id that only SECRET_KEY can make, not the id. If you will not go back, `migrate \
         close` removes them at once.\n",
        app_core::migration::RETURN_DAYS
    )
}

pub const STEPS: &str = "
How to go back

Nothing was deleted at the old instance, so it can take over again:

1. Do what the list says about people and keys at the old instance first: users who were
   turned off here and keys that were taken back here still work there.
2. Repeat deletes of persons, events and recordings there, or the data comes back. Repeat
   changes of flags. Until then users get the old flags.
3. `migrate rollback --start` switches off here the alerts, subscriptions, destinations and
   batch exports that were copied, so that nothing is sent twice. It also opens the migration
   again. It lists what was made here and goes on sending: switch that off by hand.
4. Point the clients to the old instance: DNS or the reverse proxy, without a pause in which
   neither answers. Keep this instance running, with forwarding on.
5. `migrate rollback` again, until no events are only here. Without forwarding,
   `migrate rollback --send-events` sends them. It sends no logs and traces: those that the
   list names stay here. Keep this instance as long as you need them.
6. Dashboards, insights and cohorts that were made or changed here must be made again there.

To come here again later, do not start from zero. Run `migrate copy`, `copy --events`,
`copy --recordings`, `copy --logs`, then `verify` alone and with the same three options, move
the clients, and then `cutover --finish`, as the first time. Only what is new is copied. Of a setting that
was changed on both sides the old instance's value counts, and yours is kept in the table
migration_replaced. What was made only here stays. Who was deleted or locked out here stays so.

There is no way back once the old instance is deleted, or its disks are reused. Keep it, off
but complete, for at least two weeks.
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_that_are_set_aside_are_counted_without_their_tokens() {
        assert_eq!(set_aside(Some(&BTreeMap::new())), "");
        assert!(set_aside(None).contains("could not be counted"));
        let found = BTreeMap::from([("phc_a".to_owned(), 3), ("phc_b".to_owned(), 1)]);
        let text = set_aside(Some(&found));
        assert!(text.starts_with("4 more events of 2 projects"), "{text}");
        assert!(!text.contains("phc_"), "{text}");
    }
}
