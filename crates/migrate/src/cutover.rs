//! `migrate cutover`: the end of the migration.

use std::fmt::Write as _;

use chrono::{DateTime, Utc};

use crate::copy::paused::{self, Started};
use crate::copy::{self, CopyError};
use crate::history::Left;
use crate::progress::{Progress as _, TargetProgress, Unit, UnitId, obstacles};
use crate::verify;

pub const STEP: &str = "cutover";
/// Entities in `migration_units` of the copies of events and recordings. They must be
/// done, unless the operator leaves the history behind.
pub const HISTORY: [&str; 2] = ["events", "recordings"];

/// Logs and spans, which not every source has. The end of the migration copies them anyway,
/// and [`not_copied`] says it before.
const LOGS: &str = "logs";

/// The unit of the work of `--finish`. Not done: it was interrupted.
const FINISHING: &str = "finishing";

/// What does not let `--finish` begin. It repeats all steps, and then all counts: [`open`].
pub async fn open_to_begin(
    target: &TargetProgress,
    without_history: bool,
) -> Result<Vec<String>, CopyError> {
    let unit = target.unit(&UnitId::new(STEP, FINISHING)).await?;
    let returned = app_core::migration::returned_at(target.pool()).await?;
    let began = |unit: &Unit| -> Option<DateTime<Utc>> {
        unit.cursor.as_ref()?["began"].as_str()?.parse().ok()
    };
    // Before the clients went back it was the end of another move.
    let unit = unit.filter(|unit| began(unit) > returned);
    // Nothing kept it from its work then. All that is open now is what it had not repeated yet.
    if unit
        .as_ref()
        .is_some_and(|unit| unit.completed_at.is_none())
    {
        return Ok(Vec::new());
    }
    let mut open = open(target, without_history).await?;
    if !without_history {
        open.retain(|one| !crate::history::says_early(one));
    }
    if unit.is_some() {
        open.retain(|one| !verify::says_new(one));
    }
    Ok(open)
}

/// `--finish` begins its work, or it has come to its end, with whatever result.
pub async fn note_finishing(target: &TargetProgress, is_over: bool) -> Result<(), CopyError> {
    let id = UnitId::new(STEP, FINISHING);
    let old = target.unit(&id).await?.and_then(|unit| unit.cursor);
    let now = Utc::now();
    let unit = Unit {
        cursor: match is_over {
            true => old,
            false => Some(serde_json::json!({"began": now})),
        },
        completed_at: is_over.then_some(now),
        ..Unit::default()
    };
    target.save(&id, &unit, STEP, &[]).await?;
    Ok(())
}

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
        if !target.units(LOGS).await?.is_empty() {
            entities.push(LOGS.to_owned());
        }
    }
    let names: Vec<&str> = entities.iter().map(String::as_str).collect();
    let mut open = obstacles(target, &names).await?;
    if let Some(returned) = app_core::migration::returned_at(target.pool()).await? {
        open.extend(outdated(target, returned, without_history).await?);
    }
    Ok(open)
}

/// Whether no copy of logs and spans has begun. No step asks for it, so somebody has to say it.
pub async fn has_no_logs(target: &TargetProgress) -> Result<bool, CopyError> {
    Ok(target.units(LOGS).await?.is_empty())
}

/// What `--finish` would copy for the first time. None: it is not known.
pub fn not_copied(left: Option<&[Left]>) -> String {
    const HOW: &str = "`--finish` copies and compares them before it ends, which can take long. \
                       To do that now: `migrate copy --logs`, then `migrate verify --logs`.\n";
    let mut out = String::from("Not copied yet:\n");
    let Some(left) = left else {
        out.push_str(
            "- logs and spans, if there are any: the old instance could not be asked how many\n",
        );
        return out + HOW;
    };
    if left.is_empty() {
        return String::new();
    }
    for one in left {
        let Left {
            what,
            rows,
            days,
            too_old,
            blockers,
        } = one;
        if *rows > 0 {
            let s = if *days == 1 { "" } else { "s" };
            let _ = writeln!(out, "- {what}: about {rows}, of {days} day{s}");
        }
        if *too_old > 0 {
            let _ = writeln!(
                out,
                "- {what}: {too_old} more are older than the new project keeps them, and stay \
                 behind. To bring them too, set a longer time in the settings of logs there first"
            );
        }
        for blocker in blockers {
            let _ = writeln!(out, "- this will stop the end: {blocker}");
        }
    }
    out + HOW
}

/// Steps whose last end was before the clients went back to the old instance. It has got
/// more since then.
async fn outdated(
    target: &TargetProgress,
    returned: DateTime<Utc>,
    without_history: bool,
) -> Result<Vec<String>, CopyError> {
    const STEPS: [(&str, &str, &str); 8] = [
        (copy::STEP, copy::RUN, "copy"),
        ("events", "pass", "copy --events"),
        ("recordings", "run", "copy --recordings"),
        (verify::STEP, copy::RUN, "verify"),
        ("events", "compared", "verify --events"),
        ("recordings", "compared", "verify --recordings"),
        (LOGS, "pass", "copy --logs"),
        (LOGS, "compared", "verify --logs"),
    ];
    let mut out = Vec::new();
    for (entity, name, command) in STEPS {
        if without_history && (HISTORY.contains(&entity) || entity == LOGS) {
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

/// What the move leaves to people, with the names. What somebody has done already is not in it.
pub async fn by_hand(target: &TargetProgress) -> Result<String, CopyError> {
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT t.todo, t.name, t.detail, teams.name FROM migration_todo t \
         LEFT JOIN teams ON teams.id = t.team_id \
         JOIN migration_units u ON u.source = t.source AND u.entity = $2 AND u.unit = $3 \
         WHERE t.source = $1 AND rtrim(t.run, '+') = u.cursor->>'run' \
         AND (t.team_id IS NULL OR teams.id IS NOT NULL) \
         AND NOT EXISTS (SELECT 1 FROM alerts x WHERE t.entity IN ('alerts', 'logs_alerts') \
             AND x.id::text = t.id AND x.moved_note IS NULL) \
         AND NOT EXISTS (SELECT 1 FROM users x WHERE t.entity = 'users' \
             AND x.id::text = t.id AND x.password_hash IS NOT NULL) \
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
