//! `migrate cutover`: the end of the migration.

use chrono::{DateTime, Utc};

use crate::copy::paused::{self, Started};
use crate::copy::{self, CopyError};
use crate::progress::{Progress as _, TargetProgress, Unit, UnitId, obstacles};
use crate::verify;

pub const STEP: &str = "cutover";
/// Entities in `migration_units` of the copies of events and recordings. They must be
/// done, unless the operator leaves the history behind.
pub const HISTORY: [&str; 2] = ["events", "recordings"];

/// What still stands in the way.
pub async fn open(
    target: &TargetProgress,
    without_history: bool,
) -> Result<Vec<String>, CopyError> {
    let mut entities = vec![copy::STEP.to_owned()];
    entities.extend(copy::entities());
    entities.push(verify::STEP.to_owned());
    if !without_history {
        entities.extend(HISTORY.map(str::to_owned));
    }
    let names: Vec<&str> = entities.iter().map(String::as_str).collect();
    let mut open = obstacles(target, &names).await?;
    if let Some(returned) = app_core::migration::returned_at(target.pool()).await? {
        open.extend(outdated(target, returned, without_history).await?);
    }
    Ok(open)
}

/// Steps whose last end was before the clients went back to the old instance. It has got
/// more since then.
async fn outdated(
    target: &TargetProgress,
    returned: DateTime<Utc>,
    without_history: bool,
) -> Result<Vec<String>, CopyError> {
    const STEPS: [(&str, &str, &str); 6] = [
        (copy::STEP, copy::RUN, "copy"),
        ("events", "pass", "copy --events"),
        ("recordings", "run", "copy --recordings"),
        (verify::STEP, copy::RUN, "verify"),
        ("events", "compared", "verify --events"),
        ("recordings", "compared", "verify --recordings"),
    ];
    let mut out = Vec::new();
    for (entity, name, command) in STEPS {
        if without_history && HISTORY.contains(&entity) {
            continue;
        }
        let unit = target.unit(&UnitId::new(entity, name)).await?;
        // One that is not there or not done is told by `obstacles`.
        let done = unit.and_then(|unit| unit.completed_at);
        if done.is_some_and(|done| done < returned) {
            out.push(format!(
                "`migrate {command}` has not run since the clients went back to the old instance"
            ));
        }
    }
    Ok(out)
}

/// From now on nothing more is expected from the old instance.
/// Alerts, subscriptions and destinations that were copied start now.
pub async fn finish(target: &TargetProgress) -> Result<Started, CopyError> {
    let started = paused::start(target.pool()).await?;
    let id = UnitId::new(STEP, copy::RUN);
    let old = target.unit(&id).await?;
    let unit = Unit {
        // The first time counts: what was changed since then is only here.
        completed_at: old.and_then(|unit| unit.completed_at).or(Some(Utc::now())),
        ..Unit::default()
    };
    target.save(&id, &unit, STEP, &[]).await?;
    Ok(started)
}
<<<<<<< HEAD

/// What the move leaves to people, with the names. What somebody has done already is not in it.
pub async fn by_hand(target: &TargetProgress) -> Result<String, CopyError> {
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT t.todo, t.name, t.detail, teams.name FROM migration_todo t \
         LEFT JOIN teams ON teams.id = t.team_id \
         JOIN migration_units u ON u.source = t.source AND u.entity = $2 AND u.unit = $3 \
         WHERE t.source = $1 AND rtrim(t.run, '+') = u.cursor->>'run' \
         AND (t.team_id IS NULL OR teams.id IS NOT NULL) \
         AND NOT EXISTS (SELECT 1 FROM alerts x WHERE t.entity = 'alerts' \
             AND x.id::text = t.id AND x.moved_note IS NULL) \
         AND NOT EXISTS (SELECT 1 FROM subscriptions x WHERE t.entity = 'subscriptions' \
             AND x.id::text = t.id AND (x.moved_note IS NULL OR x.deleted)) \
         AND NOT EXISTS (SELECT 1 FROM destinations x WHERE t.entity = 'destinations' \
             AND x.id::text = t.id AND (x.moved_note IS NULL OR x.deleted_at IS NOT NULL)) \
         AND NOT EXISTS (SELECT 1 FROM batch_exports x WHERE t.entity = 'batch_exports' \
             AND x.id::text = t.id AND (x.moved_note IS NULL OR x.deleted_at IS NOT NULL)) \
         AND (t.entity <> 'alert_destinations' OR EXISTS (SELECT 1 FROM alert_destinations x \
             WHERE x.id::text = t.id AND x.sealed_url IS NULL)) \
         ORDER BY t.entity, t.todo, teams.name, t.name, t.id",
    )
    .bind(target.source())
    .bind(copy::STEP)
    .bind(copy::RUN)
    .fetch_all(target.pool())
    .await?;
    let mut out = String::from("Do these things by hand\n");
    let mut last = "";
    for (todo, name, detail, team) in &rows {
        if todo != last {
            let _ = writeln!(out, "\n{todo}");
            last = todo;
        }
        // One line each, whatever somebody has typed there.
        let line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut more = Vec::new();
        if !detail.is_empty() {
            more.push(line(detail));
        }
        if let Some(team) = team {
            more.push(format!("project {}", line(team)));
        }
        let more = if more.is_empty() {
            String::new()
        } else {
            format!(" ({})", more.join(", "))
        };
        let _ = writeln!(out, "- {}{more}", line(name));
    }
    if rows.is_empty() {
        out.push_str("\nNothing: all that was found has come along.\n");
    }
    out.push_str(ALWAYS);
    Ok(out)
}

/// For every move. `docs/migration.md` has the same list.
const ALWAYS: &str = "
For every move:
- Tell people without a password here to use \"Forgot password\". `migrate check` counts them.
- Open one alert and one destination and press \"Send a test\".
- Look at the findings: `migrate findings`.
";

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

/// How to go back, with what the old instance would lack.
pub async fn guide(target: &TargetProgress) -> Result<String, CopyError> {
    let unit = target.unit(&UnitId::new(STEP, copy::RUN)).await?;
    let since = unit.and_then(|unit| unit.completed_at);
    let run = target.unit(&UnitId::new(copy::STEP, copy::RUN)).await?;
    let copied: Option<DateTime<Utc>> =
        run.and_then(|unit| unit.cursor?["started_at"].as_str()?.parse().ok());
    let mut out = String::from("How to go back to the old instance\n\n");
    // Before the cutover everything since the last copy counts.
    let Some(from) = since.or(copied) else {
        out.push_str(
            "Nothing was copied yet. The old instance was only read, so just keep using it.\n",
        );
        return Ok(out);
    };
    let _ = writeln!(
        out,
        "Only here since {} ({}):",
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
        let sql = format!("SELECT count(*) FROM {table} t WHERE {column} > $1 AND {copied}");
        let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(from)
            .bind(target.source())
            .bind(table)
            .fetch_one(target.pool())
            .await?;
        if count > 0 {
            any = true;
            let _ = writeln!(out, "- {count} new {what}");
        }
    }
    // Security first: whoever was locked out here is active again there.
    let changes = sqlx::query(
        "SELECT scope, action, count(*) AS n, \
         string_agg(DISTINCT item_id, ', ' ORDER BY item_id) AS ids FROM activity_log \
         WHERE created_at > $1 GROUP BY scope, action \
         ORDER BY lower(scope) NOT IN ('user', 'personalapikey', 'organizationmembership', \
         'organization_member', 'personal_api_key', 'team_secret_key'), scope, action",
    )
    .bind(from)
    .fetch_all(target.pool())
    .await?;
    for row in &changes {
        any = true;
        let ids: String = row.try_get("ids")?;
        let short: String = ids.chars().take(200).collect();
        let more = if short.len() < ids.len() { " ..." } else { "" };
        let _ = writeln!(
            out,
            "- {} {}: {} times ({short}{more})",
            row.try_get::<String, _>("scope")?,
            row.try_get::<String, _>("action")?,
            row.try_get::<i64, _>("n")?,
        );
    }
    if !any {
        out.push_str("- nothing that this program knows of\n");
    }
    out.push_str(STEPS);
    Ok(out)
}

const STEPS: &str = "
Nothing was changed at the old instance, so it can take over again:

1. Do what the list says about people and keys at the old instance first: users who were
   turned off here and keys that were taken back here still work there.
2. Repeat deletes of persons, events and recordings there, or the data comes back.
3. Repeat changes of flags. Until then users get the old flags.
4. Point the clients to the old instance: DNS or the reverse proxy. Keep this instance
   running until its last requests are done, and do not delete its data.
5. Switch off alerts, subscriptions, destinations and batch exports here before the old
   instance runs again, or people get everything twice.
6. Events from between: if they were forwarded to the old instance, it has them.
   Otherwise they are only here. Recordings from between stay here.
7. Dashboards, insights and cohorts that were made or changed here must be made again there.

There is no way back once the old instance is deleted, or its disks are reused. Keep it, off
but complete, for at least two weeks.
";
=======
>>>>>>> origin/master
