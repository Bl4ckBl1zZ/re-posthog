//! What an alert on logs would have done in the past, to try its settings before it is saved.

use chrono::TimeDelta;
use serde::Serialize;

use super::*;

/// Days that can be looked at.
const MAX_DAYS: i64 = 7;
/// Points of the chart. A longer time has the largest of several checks in one.
const POINTS: usize = 500;

/// When an alert fires, in PostHog's words.
#[derive(Debug, Clone, Copy)]
struct Trigger {
    /// Each check counts the logs of so many minutes.
    window: usize,
    /// Minutes from one check to the next.
    every: usize,
    is_above: bool,
    limit: u64,
    /// So many of the last `periods` checks must be bad.
    datapoints: usize,
    periods: usize,
}

impl Trigger {
    fn read(query: &Value) -> Result<Self, ApiError> {
        let number = |name: &'static str, default: u64, max: u64| match &query[name] {
            Value::Null => Ok(default),
            value => value
                .as_u64()
                .filter(|number| (1..=max).contains(number))
                .ok_or_else(|| ApiError::invalid(name, format!("This must be from 1 to {max}."))),
        };
        let size = |number: u64| usize::try_from(number).map_err(ApiError::internal);
        let limit = query["threshold"].as_u64();
        let trigger = Self {
            window: size(number("windowMinutes", 5, 1440)?)?,
            every: size(number("everyMinutes", 2, 1440)?)?,
            is_above: query["operator"] != "below",
            limit: limit.ok_or_else(|| {
                ApiError::invalid("threshold", "This must be a number that is not negative.")
            })?,
            datapoints: size(number("datapoints", 1, 10)?)?,
            periods: size(number("periods", 1, 10)?)?,
        };
        if trigger.datapoints > trigger.periods {
            let detail = "There cannot be more bad checks than checks.";
            return Err(ApiError::invalid("datapoints", detail));
        }
        Ok(trigger)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Check {
    /// The minute at whose end it runs, counted from the start.
    minute: usize,
    count: u64,
    is_firing: bool,
}

/// Runs the checks over the logs of each minute. As in the real one, a good check ends it at once.
fn checks(minutes: &[u64], trigger: Trigger) -> Vec<Check> {
    let mut found: Vec<Check> = vec![];
    let mut bad: Vec<bool> = vec![];
    let mut sum = 0;
    for (minute, count) in minutes.iter().enumerate() {
        sum += count;
        if let Some(old) = minute.checked_sub(trigger.window) {
            sum -= minutes[old];
        }
        // Before that a check would not have all the logs of its window.
        let after = (minute + 1).checked_sub(trigger.window);
        if after.is_none_or(|after| after % trigger.every != 0) {
            continue;
        }
        let is_bad = match trigger.is_above {
            true => sum > trigger.limit,
            false => sum < trigger.limit,
        };
        bad.push(is_bad);
        let last = &bad[bad.len().saturating_sub(trigger.periods)..];
        let all = last.iter().filter(|is_bad| **is_bad).count();
        found.push(Check {
            minute,
            count: sum,
            is_firing: is_bad && all >= trigger.datapoints,
        });
    }
    found
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Point {
    time: DateTime<Utc>,
    count: u64,
    firing: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct Incident {
    from: DateTime<Utc>,
    /// Missing if it still fired at the end.
    to: Option<DateTime<Utc>>,
    /// The largest count, or the smallest for a lower limit.
    worst: u64,
}

#[derive(Serialize, ToSchema)]
#[schema(as = LogsAlertSimulation)]
pub(crate) struct Simulation {
    points: Vec<Point>,
    incidents: Vec<Incident>,
    fire_count: usize,
    resolve_count: usize,
    firing_seconds: i64,
}

fn summary(checks: &[Check], start: DateTime<Utc>, trigger: Trigger) -> Simulation {
    let minutes = |count: usize| TimeDelta::minutes(i64::try_from(count).unwrap_or(0));
    let time = |check: &Check| start + minutes(check.minute + 1);
    let worse = |a: u64, b: u64| if trigger.is_above { a.max(b) } else { a.min(b) };
    let mut incidents: Vec<Incident> = vec![];
    let mut firing_seconds = 0;
    let mut was_firing = false;
    for check in checks {
        if check.is_firing {
            firing_seconds += minutes(trigger.every).num_seconds();
            match incidents.last_mut().filter(|_| was_firing) {
                Some(open) => open.worst = worse(open.worst, check.count),
                None => incidents.push(Incident {
                    from: time(check),
                    to: None,
                    worst: check.count,
                }),
            }
        } else if was_firing && let Some(open) = incidents.last_mut() {
            open.to = Some(time(check));
        }
        was_firing = check.is_firing;
    }
    let together = checks.len().div_ceil(POINTS).max(1);
    let points = checks.chunks(together).filter_map(|some| {
        let worst = some.iter().map(|check| check.count).reduce(worse)?;
        Some(Point {
            time: time(some.first()?),
            count: worst,
            firing: some.iter().any(|check| check.is_firing),
        })
    });
    Simulation {
        points: points.collect(),
        fire_count: incidents.len(),
        resolve_count: incidents.iter().filter(|one| one.to.is_some()).count(),
        firing_seconds,
        incidents,
    }
}

/// Runs the checks of an alert over the past. Next to the filters it takes `dateRange` of at
/// most 7 days, `threshold`, `operator` (`above` or `below`), `windowMinutes`, `everyMinutes`,
/// and `datapoints` of `periods` checks that must be bad.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/simulate_alert",
    operation_id = "simulateLogsAlert", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Simulation), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn simulate(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Simulation>, ApiError> {
    #[derive(Deserialize)]
    struct Minute {
        minute: i64,
        count: u64,
    }
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let trigger = Trigger::read(&query)?;
    let shown = range(&team, &query)?;
    if shown.to - shown.from > TimeDelta::days(MAX_DAYS) + TimeDelta::minutes(1) {
        let detail = format!("Look at most at {MAX_DAYS} days.");
        return Err(ApiError::invalid("dateRange", detail));
    }
    // The first check needs the logs before it, and those before that.
    let ahead = trigger.window + (trigger.periods - 1) * trigger.every;
    let ahead = TimeDelta::minutes(i64::try_from(ahead).map_err(ApiError::internal)?);
    let first = (shown.from - ahead).timestamp().div_euclid(60);
    let last = shown.to.timestamp().div_euclid(60);
    let mut filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    let time = |minute: i64| DateTime::from_timestamp(minute * 60, 0).unwrap_or_default();
    filter.time(Range {
        from: time(first),
        to: time(last),
    });
    let sql = format!(
        "SELECT intDiv(toUnixTimestamp(timestamp), 60) AS minute, count() AS count \
         FROM logs WHERE {} GROUP BY minute LIMIT 20000",
        filter.sql()
    );
    let found: Vec<Minute> = rows(&context, sql, filter.params).await?;
    let length = usize::try_from((last - first).max(0)).map_err(ApiError::internal)?;
    let mut minutes = vec![0; length];
    for one in found {
        let index = usize::try_from(one.minute - first).ok();
        if let Some(minute) = index.and_then(|index| minutes.get_mut(index)) {
            *minute = one.count;
        }
    }
    let mut checks = checks(&minutes, trigger);
    // What came before the time that was asked for only fills the last checks.
    checks.retain(|check| {
        let minute = i64::try_from(check.minute).unwrap_or(i64::MAX);
        time(first.saturating_add(minute).saturating_add(1)) >= shown.from
    });
    Ok(Json(summary(&checks, time(first), trigger)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRIGGER: Trigger = Trigger {
        window: 2,
        every: 1,
        is_above: true,
        limit: 4,
        datapoints: 1,
        periods: 1,
    };

    fn firing(minutes: &[u64], trigger: Trigger) -> Vec<(u64, bool)> {
        let checks = checks(minutes, trigger);
        checks
            .iter()
            .map(|one| (one.count, one.is_firing))
            .collect()
    }

    #[test]
    fn a_window_moves_over_the_minutes() {
        let expected = [(3, false), (5, true), (6, true), (3, false)];
        assert_eq!(firing(&[1, 2, 3, 3, 0], TRIGGER), expected);
        let below = Trigger {
            is_above: false,
            ..TRIGGER
        };
        let expected = [(3, true), (5, false), (6, false), (3, true)];
        assert_eq!(firing(&[1, 2, 3, 3, 0], below), expected);
        let slow = Trigger {
            every: 2,
            ..TRIGGER
        };
        assert_eq!(firing(&[1, 2, 3, 3, 0], slow), [(3, false), (6, true)]);
        assert!(firing(&[9], TRIGGER).is_empty());
    }

    #[test]
    fn some_of_the_last_checks_must_be_bad() {
        let two_of_three = Trigger {
            window: 1,
            datapoints: 2,
            periods: 3,
            ..TRIGGER
        };
        let found = firing(&[9, 0, 9, 9, 0, 0, 9], two_of_three);
        let found: Vec<_> = found.into_iter().map(|(_, is_firing)| is_firing).collect();
        // The good one in between ends it, although two of three are bad.
        assert_eq!(found, [false, false, true, true, false, false, false]);
    }

    #[test]
    fn incidents_have_a_start_and_an_end() {
        let start = DateTime::from_timestamp(0, 0).unwrap_or_default();
        let trigger = Trigger {
            window: 1,
            ..TRIGGER
        };
        let found = summary(&checks(&[0, 5, 9, 0, 7], trigger), start, trigger);
        assert_eq!((found.fire_count, found.resolve_count), (2, 1));
        assert_eq!(found.firing_seconds, 180);
        let first = &found.incidents[0];
        assert_eq!((first.from.timestamp(), first.worst), (120, 9));
        assert_eq!(first.to.map(|time| time.timestamp()), Some(240));
        assert_eq!(found.incidents[1].to, None);
        assert_eq!(found.points.len(), 5);
    }
}
