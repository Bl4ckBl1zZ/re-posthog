//! Whether a service writes more or fewer logs than usual: each part of the time is compared
//! with the same time of the week in the weeks before. Nothing is stored. In PostHog's shapes.

use chrono::TimeDelta;

use super::summaries::{ENVIRONMENT, text_of};
use super::*;

const WEEK: i64 = 7 * 24 * 60 * 60;
/// Counts of one series below this say nothing about a part of the time.
const FEW: f64 = 5.0;

#[derive(Deserialize, ToSchema)]
pub(crate) struct Watched {
    #[serde(rename = "serviceName", default)]
    service: String,
    /// `date_from` and `date_to`, at most seven days apart.
    #[schema(value_type = Object)]
    #[serde(rename = "dateRange", default)]
    dates: Value,
    /// Length of the parts: 5, 15, 30 or 60. Chosen by the time if it is missing.
    #[serde(rename = "intervalMinutes", default)]
    interval: Option<i64>,
}

/// The time to look at, in whole parts.
#[derive(Clone, Copy)]
struct Window {
    /// Both in parts since 1970.
    first: i64,
    count: usize,
    /// Seconds of a part.
    step: i64,
    weeks: i64,
}

impl Window {
    fn time(&self, part: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(part * self.step, 0).unwrap_or_default()
    }

    fn end(&self) -> DateTime<Utc> {
        self.time(self.first + self.count as i64)
    }

    /// `parts` counts back from the first week to the oldest.
    fn week(&self) -> i64 {
        WEEK / self.step
    }

    fn range(&self) -> Range {
        Range {
            from: self.time(self.first),
            to: self.end(),
        }
    }
}

fn window(team: &Team, sent: &Watched, step: Option<i64>, weeks: i64) -> Result<Window, ApiError> {
    let wrong = |detail: &str| Err(ApiError::invalid("dateRange", detail));
    let dates = match &sent.dates {
        Value::Null => json!({"date_from": "-7d"}),
        dates => dates.clone(),
    };
    let Range { from, to } = range(team, &json!({"dateRange": dates}))?;
    let to = to.min(Utc::now());
    let seconds = (to - from).num_seconds();
    // Some seconds more: `-7d` was read a moment ago.
    if seconds > WEEK + 60 {
        return wrong("This may span at most 7 days.");
    }
    // About 170 parts.
    let step = step.unwrap_or_else(|| match seconds / 60 {
        ..=840 => 300,
        841..=2520 => 900,
        2521..=5040 => 1800,
        _ => 3600,
    });
    let first = from.timestamp().div_euclid(step);
    let count = to.timestamp().div_euclid(step) - first;
    match usize::try_from(count) {
        Ok(count) if count > 0 => Ok(Window {
            first,
            count,
            step,
            weeks,
        }),
        _ => wrong("This time has no complete part."),
    }
}

/// Counts of one kind of log: those of the time that was asked for, and before it one list
/// for each earlier week, the latest first.
#[derive(Clone)]
struct Series {
    /// Severity, or namespace, environment and severity.
    names: Vec<String>,
    now: Vec<f64>,
    weeks: Vec<Vec<f64>>,
    /// The first part with anything in it, in the same hours of the earlier weeks as well.
    first: i64,
}

impl Series {
    fn new(names: Vec<String>, window: Window) -> Self {
        Self {
            names,
            now: vec![0.0; window.count],
            weeks: vec![vec![0.0; window.count]; window.weeks as usize],
            first: i64::MAX,
        }
    }

    fn add(&mut self, window: Window, part: i64, count: f64) {
        let place = part - window.first;
        let weeks = -place.div_euclid(window.week());
        let index = place.rem_euclid(window.week()) as usize;
        let list = match weeks {
            0 => Some(&mut self.now),
            _ => self.weeks.get_mut((weeks - 1) as usize),
        };
        if let Some(one) = list.and_then(|list| list.get_mut(index)) {
            *one += count;
            self.first = self.first.min(part);
        }
    }

    /// Complete weeks that it has existed.
    fn known_weeks(&self, window: Window) -> usize {
        let age = (window.first - self.first).max(0) / window.week();
        (age as usize).min(self.weeks.len())
    }

    fn total(&self) -> f64 {
        self.now.iter().sum()
    }

    /// What is usual for a part. `None` without an earlier week.
    fn band(&self, window: Window, index: usize) -> Option<Band> {
        let weeks = self.known_weeks(window);
        let near = index.saturating_sub(1)..(index + 2).min(window.count);
        let mut usual: Vec<f64> = vec![];
        for week in &self.weeks[..weeks] {
            usual.extend(&week[near.clone()]);
        }
        let expected = median(&mut usual)?;
        let mut away: Vec<_> = usual.iter().map(|one| (one - expected).abs()).collect();
        // Of a normal distribution this is its deviation, and one week does not move it.
        let spread = 1.4826 * median(&mut away)?;
        let width = spread.max(expected.sqrt()).max(1.0);
        // One week can have been an odd one.
        let width = width * if weeks == 1 { 6.0 } else { 3.5 };
        Some(Band {
            expected,
            lower: (expected - width).max(0.0),
            upper: expected + width,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    expected: f64,
    lower: f64,
    upper: f64,
}

fn median(values: &mut [f64]) -> Option<f64> {
    values.sort_unstable_by(f64::total_cmp);
    let middle = values.len() / 2;
    match values.len() % 2 {
        1 => values.get(middle).copied(),
        _ => Some(f64::midpoint(
            *values.get(middle.checked_sub(1)?)?,
            *values.get(middle)?,
        )),
    }
}

#[derive(Deserialize)]
struct Counted {
    names: Vec<String>,
    part: i64,
    count: f64,
}

/// The largest first. `names`: a list of columns.
async fn series(
    context: &Context,
    team: &Team,
    service: &str,
    window: Window,
    names: &str,
    max: usize,
) -> Result<Vec<Series>, ApiError> {
    let mut filter = Filter::team(team.id);
    filter.push("expires_at > now()".into());
    if service.trim().is_empty() {
        return Err(ApiError::invalid("serviceName", "This field is required."));
    }
    let name = filter.params.text(service);
    filter.push(format!("service_name = {name}"));
    let all = Range {
        from: window.time(window.first) - TimeDelta::weeks(window.weeks),
        to: window.end(),
    };
    filter.time(all);
    let (step, start) = (window.step, all.from.timestamp());
    let length = window.count as i64 * step;
    filter.push(format!(
        "timestamp < toDateTime({}, 'UTC') \
         AND modulo(toUnixTimestamp(timestamp) - {start}, {WEEK}) < {length}",
        window.end().timestamp()
    ));
    let sql = format!(
        "SELECT {names} AS names, intDiv(toUnixTimestamp(timestamp), {step}) AS part, \
         count() AS count FROM logs WHERE {} GROUP BY names, part \
         ORDER BY names, part LIMIT 500000",
        filter.sql()
    );
    let found: Vec<Counted> = rows(context, sql, filter.params).await?;
    let mut all: Vec<Series> = vec![];
    for one in found {
        // They come in order.
        if all.last().is_none_or(|last| last.names != one.names) {
            if all.len() > max {
                break;
            }
            all.push(Series::new(one.names.clone(), window));
        }
        if let Some(last) = all.last_mut() {
            last.add(window, one.part, one.count);
        }
    }
    all.sort_by(|a, b| b.total().total_cmp(&a.total()));
    Ok(all)
}

fn stage(weeks: usize) -> &'static str {
    match weeks {
        0 => "insufficient",
        1 => "cold_start",
        2 | 3 => "developing",
        _ => "mature",
    }
}

/// Odd parts of the time that belong together.
#[derive(Debug, PartialEq)]
struct Issue {
    /// Indexes of the parts.
    odd: Vec<usize>,
    resolved: Option<usize>,
}

/// Three usual parts end an issue. A single odd part that is over was nothing.
fn issues(is_odd: &[bool]) -> Vec<Issue> {
    const CALM: usize = 3;
    let mut all: Vec<Issue> = vec![];
    for (index, is_odd) in is_odd.iter().enumerate() {
        let open = all.last_mut().filter(|issue| issue.resolved.is_none());
        match (open, is_odd) {
            (Some(issue), true) => issue.odd.push(index),
            (None, true) => all.push(Issue {
                odd: vec![index],
                resolved: None,
            }),
            (Some(issue), false) => {
                let last = issue.odd.last().copied().unwrap_or(index);
                if index - last >= CALM {
                    issue.resolved = Some(index);
                }
            }
            (None, false) => {}
        }
    }
    all.retain(|issue| issue.resolved.is_none() || issue.odd.len() > 1);
    all
}

/// Looks for times at which a service wrote unusually many or few logs, in parts of five
/// minutes. An issue is `pending` after one odd part, `active` after two, and `resolved` after
/// three usual ones.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/anomalies/scan",
    operation_id = "scanLogAnomalies", params(("team_id" = i64, Path)), request_body = Watched,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn scan(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Watched>,
) -> Result<Json<Value>, ApiError> {
    const WEEKS: i64 = 6;
    let team = open(&context, &headers, &team, LOGS).await?;
    let sent = body(sent)?;
    let window = window(&team, &sent, Some(300), WEEKS)?;
    let names = "[toString(severity_text)]";
    let found = series(&context, &team, &sent.service, window, names, 20).await?;
    let days = settings::read(&context, &team).await?.retention_days;
    let is_short = i64::from(days) < WEEKS * 7;
    let time = |index: usize| text_of(window.time(window.first + index as i64));
    let mut problems = vec![];
    let mut add = |odd: &[bool], severity: Option<&str>, kind: &str| {
        for issue in issues(odd) {
            let state = match (&issue.resolved, issue.odd.len()) {
                (Some(_), _) => "resolved",
                (None, 1) => "pending",
                _ => "active",
            };
            let times: Vec<_> = issue.odd.iter().map(|index| time(*index)).collect();
            problems.push(json!({
                "direction": if severity.is_some() { "up" } else { "down" },
                "severity": severity,
                "kind": kind,
                "state": state,
                "opened_at": times.first(),
                "last_anomalous_at": times.last(),
                "resolved_at": issue.resolved.map(time),
                "anomalous_bucket_times": times,
            }));
        }
    };
    // Whether the service got quiet is about all of its logs.
    let mut whole = Series::new(vec![], window);
    let mut shown = vec![];
    for one in &found {
        for (sum, count) in whole.now.iter_mut().zip(&one.now) {
            *sum += count;
        }
        for (sums, week) in whole.weeks.iter_mut().zip(&one.weeks) {
            for (sum, count) in sums.iter_mut().zip(week) {
                *sum += count;
            }
        }
        whole.first = whole.first.min(one.first);
        let weeks = one.known_weeks(window);
        let mut odd = vec![];
        let mut buckets = vec![];
        for (index, count) in one.now.iter().enumerate() {
            let band = one.band(window, index);
            // Also one that is usually silent can become loud.
            let band = band.filter(|band| band.expected.max(*count) >= FEW);
            let verdict = band.and_then(|band| verdict(*count, band));
            odd.push(verdict == Some("spike"));
            buckets.push(json!({
                "time": time(index),
                "observed": count,
                "expected": band.map(|band| band.expected),
                "lower": band.map(|band| band.lower),
                "upper": band.map(|band| band.upper),
                "stage": band.map(|_| stage(weeks)),
                "verdict": verdict,
            }));
        }
        let severity = one.names.first().map(String::as_str).unwrap_or_default();
        add(&odd, Some(severity), "spike");
        let tail = &one.now[window.count.saturating_sub(12)..];
        let rate = tail.iter().sum::<f64>() / tail.len() as f64 / 300.0;
        let tier = match rate {
            0.5.. => "a",
            0.1.. => "b",
            0.016.. => "c",
            _ => "d",
        };
        let is_young = weeks < WEEKS as usize;
        shown.push(json!({
            "severity": severity,
            "stage": stage(weeks),
            "tier": tier,
            "history_start": text_of(window.time(one.first)),
            "limited_by": match (is_young, is_short) {
                (true, true) => Some("team_retention"),
                (true, false) => Some("series_history"),
                _ => None,
            },
            "buckets": buckets,
        }));
    }
    let quiet = |index: usize| {
        let band = whole.band(window, index);
        let band = band.filter(|band| band.expected >= FEW)?;
        verdict(whole.now[index], band).filter(|verdict| *verdict != "spike")
    };
    let quiet: Vec<_> = (0..window.count).map(quiet).collect();
    let odd: Vec<_> = quiet.iter().map(Option::is_some).collect();
    add(&odd, None, "drop");
    for problem in &mut problems {
        // Within one, silence is worse than fewer.
        let times = problem["anomalous_bucket_times"].as_array().cloned();
        let times = times.unwrap_or_default();
        let is_silent = |(index, verdict): (usize, &Option<&str>)| {
            *verdict == Some("silence") && times.contains(&time(index).into())
        };
        if problem["direction"] == "down" && quiet.iter().enumerate().any(is_silent) {
            problem["kind"] = "silence".into();
        }
    }
    problems.sort_by_key(|one| one["opened_at"].as_str().unwrap_or_default().to_owned());
    let Range { from, to } = window.range();
    Ok(Json(json!({
        "service_name": sent.service,
        "eval_start": text_of(from),
        "eval_end": text_of(to),
        "lookback_days": WEEKS * 7,
        "eval_clipped": false,
        "degraded": false,
        "binding_constraints": if is_short { json!(["team_retention"]) } else { json!([]) },
        "series": shown,
        "issues": problems,
    })))
}

fn verdict(count: f64, band: Band) -> Option<&'static str> {
    if count > band.upper {
        Some("spike")
    } else if count >= band.lower {
        None
    } else if count == 0.0 {
        Some("silence")
    } else {
        Some("drop")
    }
}

/// The number of logs of a service over time, for each namespace, environment and severity,
/// with what is usual for the time of the week.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/anomalies/series_bands",
    operation_id = "listLogBands", params(("team_id" = i64, Path)), request_body = Watched,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn series_bands(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Watched>,
) -> Result<Json<Value>, ApiError> {
    const SERIES: usize = 100;
    /// Parts of one series in the answer.
    const PARTS: usize = 500;
    /// Without so many weeks no band is shown.
    const NEEDED: usize = 4;
    let team = open(&context, &headers, &team, LOGS).await?;
    let sent = body(sent)?;
    if sent
        .interval
        .is_some_and(|one| ![5, 15, 30, 60].contains(&one))
    {
        return Err(ApiError::invalid("intervalMinutes", "Use 5, 15, 30 or 60."));
    }
    let window = window(&team, &sent, sent.interval.map(|one| one * 60), 5)?;
    if window.count > PARTS {
        let detail = "This gives too many parts. Choose longer ones or a shorter time.";
        return Err(ApiError::invalid("intervalMinutes", detail));
    }
    let names = format!(
        "[resource_attributes['service.namespace'], {ENVIRONMENT}, toString(severity_text)]"
    );
    let mut found = series(&context, &team, &sent.service, window, &names, SERIES).await?;
    found.retain(|one| one.total() > 0.0);
    let is_truncated = found.len() > SERIES;
    found.truncate(SERIES);
    let shown = found.iter().map(|one| {
        let weeks = one.known_weeks(window);
        let buckets = one.now.iter().enumerate().map(|(index, count)| {
            let band = one.band(window, index).filter(|_| weeks >= NEEDED);
            let verdict = band.and_then(|band| match count {
                count if *count > band.upper => Some("above"),
                count if *count < band.lower => Some("below"),
                _ => None,
            });
            json!({
                "time": text_of(window.time(window.first + index as i64)),
                "observed": *count as u64,
                "lower": band.map(|band| band.lower),
                "upper": band.map(|band| band.upper),
                "verdict": verdict,
            })
        });
        let buckets: Vec<_> = buckets.collect();
        let filled = one.now.iter().filter(|count| **count > 0.0).count();
        let thin = if (filled as f64) < window.count as f64 * 0.2 {
            Some("sparse")
        } else if one.total() / (filled as f64) < FEW {
            Some("quiet")
        } else {
            None
        };
        let start = window.time(one.first);
        let ready = (weeks < NEEDED).then(|| {
            let length = window.end() - window.time(window.first);
            text_of(start + TimeDelta::weeks(NEEDED as i64) + length)
        });
        json!({
            "namespace": one.names.first(),
            "environment": one.names.get(1),
            "severity": one.names.get(2),
            "total_count": one.total() as u64,
            "baseline_weeks": weeks,
            "history_start": text_of(start),
            "band_ready_at": ready,
            "interval_minutes": window.step / 60,
            "coarsened_reason": thin,
            "buckets": buckets,
        })
    });
    let shown: Vec<_> = shown.collect();
    let Range { from, to } = window.range();
    Ok(Json(json!({
        "service_name": sent.service,
        "window_start": text_of(from),
        "window_end": text_of(to),
        "interval_minutes": window.step / 60,
        "series_truncated": is_truncated,
        "series": shown,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(count: usize) -> Window {
        Window {
            first: 1_000_000,
            count,
            step: 300,
            weeks: 6,
        }
    }

    /// The same count in every earlier week.
    fn steady(count: f64, weeks: i64) -> Series {
        let window = window(10);
        let mut series = Series::new(vec!["info".into()], window);
        for week in 1..=weeks {
            for part in 0..10 {
                let part = window.first + part - week * window.week();
                series.add(window, part, count);
            }
        }
        series
    }

    #[test]
    fn learns_what_is_usual() -> Result<(), &'static str> {
        let window = window(10);
        let series = steady(100.0, 6);
        assert_eq!(series.known_weeks(window), 6);
        let band = series.band(window, 0).ok_or("no band")?;
        assert_eq!(
            (band.expected, band.lower, band.upper),
            (100.0, 65.0, 135.0)
        );
        assert_eq!(verdict(136.0, band), Some("spike"));
        assert_eq!(verdict(100.0, band), None);
        assert_eq!(verdict(20.0, band), Some("drop"));
        assert_eq!(verdict(0.0, band), Some("silence"));
        // Less is known after one week, and nothing without any.
        let young = steady(100.0, 1).band(window, 5).ok_or("no band")?;
        assert_eq!(young.upper, 160.0);
        assert!(steady(100.0, 0).band(window, 5).is_none());
        // One week with an incident does not change it.
        let mut odd = steady(100.0, 6);
        odd.weeks[2] = vec![5000.0; 10];
        assert_eq!(odd.band(window, 5), series.band(window, 5));
        Ok(())
    }

    #[test]
    fn counts_go_to_their_week() {
        let window = window(10);
        let mut series = steady(0.0, 0);
        series.add(window, window.first + 3, 2.0);
        series.add(window, window.first + 9 - window.week(), 4.0);
        assert_eq!((series.now[3], series.weeks[0][9]), (2.0, 4.0));
        // Older than all weeks, or between them.
        series.add(window, window.first - 7 * window.week(), 9.0);
        series.add(window, window.first + 11 - window.week(), 9.0);
        assert_eq!(series.weeks.iter().flatten().sum::<f64>(), 4.0);
    }

    #[test]
    fn issues_begin_and_end() {
        let of = |text: &str| -> Vec<Issue> {
            let odd: Vec<_> = text.chars().map(|one| one == '!').collect();
            issues(&odd)
        };
        let issue = |odd: &[usize], resolved| Issue {
            odd: odd.to_vec(),
            resolved,
        };
        assert_eq!(of("....."), []);
        assert_eq!(of("..!...."), [], "one that is over");
        assert_eq!(of("...!"), [issue(&[3], None)]);
        assert_eq!(of(".!.!...!"), [issue(&[1, 3], Some(6)), issue(&[7], None)]);
    }
}
