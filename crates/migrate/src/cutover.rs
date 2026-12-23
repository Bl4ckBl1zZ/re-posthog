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
