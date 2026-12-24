//! Logs and spans summed up in one answer, for assistants: which services got worse, whom an
//! error reaches, where the time goes. In PostHog's shapes.

use chrono::{SecondsFormat, TimeDelta};

use super::*;

/// What these endpoints take. The baseline stands next to the query.
#[derive(Deserialize, ToSchema)]
pub(crate) struct Compared {
    /// Filters as in `queryLogs`, with `compare`: `none`, `previous_period`, `previous_day` or
    /// `previous_week`.
    #[schema(value_type = Object)]
    #[serde(default)]
    query: Value,
    /// Another time to compare with, instead of `compare`.
    #[schema(value_type = Option<Object>)]
    #[serde(default, rename = "baselineDateRange")]
    baseline: Value,
}

struct Windows {
    now: Range,
    before: Option<Range>,
}

fn earlier(range: Range, by: TimeDelta) -> Range {
    Range {
        from: range.from - by,
        to: range.to - by,
    }
}

impl Windows {
    fn new(team: &Team, asked: &Compared, usual: &str) -> Result<Self, ApiError> {
        let now = range(team, &asked.query)?;
        let compare = asked.query["compare"].as_str().unwrap_or(usual);
        let before = if asked.baseline.is_object() {
            Some(range(team, &json!({"dateRange": asked.baseline}))?)
        } else {
            match compare {
                "none" => None,
                "previous_period" => Some(earlier(now, now.to - now.from)),
                "previous_day" => Some(earlier(now, TimeDelta::days(1))),
                "previous_week" => Some(earlier(now, TimeDelta::days(7))),
                _ => {
                    let detail = "Use none, previous_period, previous_day or previous_week.";
                    return Err(ApiError::invalid("compare", detail));
                }
            }
        };
        Ok(Self { now, before })
    }

    /// `names`: how the two ends are called.
    fn show(&self, (from, to): (&str, &str)) -> Value {
        let one = |range: Range| json!({from: text_of(range.from), to: text_of(range.to)});
        let mut out = json!({"current": one(self.now), "timezone": "UTC"});
        if let Some(before) = self.before {
            out["baseline"] = one(before);
        }
        out
    }
}

pub(super) fn text_of(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// The window of `compareFilter`: the time just before, or `-7d` earlier.
fn compared(query: &Value, now: Range) -> Result<Option<Range>, ApiError> {
    let filter = &query["compareFilter"];
    if filter["compare"] != true {
        return Ok(None);
    }
    let Some(text) = filter["compare_to"]
        .as_str()
        .filter(|text| !text.is_empty())
    else {
        return Ok(Some(earlier(now, now.to - now.from)));
    };
    let wrong = || ApiError::invalid("compare_to", "Use a time such as -1d or -7d.");
    let text = text.trim_start_matches('-');
    let (count, unit) = text
        .split_at_checked(text.len().saturating_sub(1))
        .ok_or_else(wrong)?;
    let count: i64 = count
        .parse()
        .ok()
        .filter(|n| (1..=1000).contains(n))
        .ok_or_else(wrong)?;
    let by = match unit {
        "h" => TimeDelta::hours(count),
        "d" => TimeDelta::days(count),
        "w" => TimeDelta::weeks(count),
        _ => return Err(wrong()),
    };
    Ok(Some(earlier(now, by)))
}

/// The environment that a program says it runs in.
pub(super) const ENVIRONMENT: &str = "coalesce(\
    nullIf(resource_attributes['deployment.environment.name'], ''), \
    nullIf(resource_attributes['deployment.environment'], ''), resource_attributes['env'])";

fn in_environment(filter: &mut Filter, query: &Value) -> bool {
    let wanted = query["environment"].as_str().unwrap_or_default().trim();
    if wanted.is_empty() {
        return false;
    }
    let wanted = filter.params.text(wanted.to_lowercase());
    filter.push(format!("lower({ENVIRONMENT}) = {wanted}"));
    true
}

fn percent(part: u64, all: u64) -> f64 {
    match all {
        0 => 0.0,
        all => part as f64 * 100.0 / all as f64,
    }
}

fn rounded(number: f64, digits: i32) -> f64 {
    let by = 10f64.powi(digits);
    (number * by).round() / by
}

/// What one service or operation did in one window.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Numbers {
    count: u64,
    errors: u64,
    /// In nanoseconds. Logs have none.
    p95: f64,
}

/// Of errors in percent: from there on something is wrong, whatever it was before.
const BAD: f64 = 5.0;
/// So many are needed to say that something got slower.
const ENOUGH: u64 = 20;

/// PostHog's word for how it goes, and why. `before` is missing if nothing was compared.
fn verdict(now: &Numbers, before: Option<&Numbers>) -> (&'static str, String) {
    let rate = percent(now.errors, now.count);
    let Some(before) = before else {
        return match rate >= BAD {
            true => ("degraded", format!("error rate {rate:.1}%")),
            false => ("ok", String::new()),
        };
    };
    if now.count == 0 {
        return ("silent", format!("nothing, {} before", before.count));
    }
    if before.count == 0 {
        return ("new", "nothing before".into());
    }
    let old = percent(before.errors, before.count);
    let change = format!("error rate {old:.1}% → {rate:.1}%");
    if rate - old >= 1.0 && rate >= old * 2.0 {
        return ("regressed", change);
    }
    let are_enough = now.count >= ENOUGH && before.count >= ENOUGH;
    let can_say = are_enough && before.p95 > 0.0;
    let ms = |nano: f64| nano / 1e6;
    let slower = format!("p95 {:.0} ms → {:.0} ms", ms(before.p95), ms(now.p95));
    // Less than 5 ms more is nothing that anybody notices.
    if can_say && now.p95 >= before.p95 * 1.5 && ms(now.p95 - before.p95) >= 5.0 {
        return ("regressed", slower);
    }
    if rate >= BAD {
        return ("degraded", format!("error rate {rate:.1}%"));
    }
    if old >= BAD {
        return ("recovered", change);
    }
    if are_enough && old - rate >= 1.0 && old >= rate * 2.0 {
        return ("improved", change);
    }
    if can_say && before.p95 >= now.p95 * 1.5 && ms(before.p95 - now.p95) >= 5.0 {
        return ("improved", slower);
    }
    ("ok", String::new())
}

const STATUSES: [&str; 7] = [
    "silent",
    "regressed",
    "degraded",
    "new",
    "recovered",
    "improved",
    "ok",
];

fn rank(status: &Value) -> usize {
    let place = STATUSES.iter().position(|one| status == one);
    place.unwrap_or(STATUSES.len())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Service {
    service: String,
    #[serde(flatten)]
    numbers: Numbers,
    last_seen: Option<String>,
    debug: u64,
    info: u64,
    warn: u64,
    p50: f64,
    p99: f64,
}

type Services = BTreeMap<String, Service>;

async fn by_service(
    context: &Context,
    table: Table,
    mut filter: Filter,
    range: Range,
) -> Result<Services, ApiError> {
    filter.time(range);
    let columns = match table {
        Table::Logs => {
            "countIf(severity_text IN ('error', 'fatal')) AS errors, \
             countIf(severity_text IN ('trace', 'debug')) AS debug, \
             countIf(severity_text = 'info') AS info, countIf(severity_text = 'warn') AS warn"
        }
        Table::Spans => {
            "countIf(status_code = 2) AS errors, \
             toFloat64(quantileTDigest(0.5)(duration_nano)) AS p50, \
             toFloat64(quantileTDigest(0.95)(duration_nano)) AS p95, \
             toFloat64(quantileTDigest(0.99)(duration_nano)) AS p99"
        }
    };
    let sql = format!(
        "SELECT toString(service_name) AS service, count() AS count, \
         max(timestamp) AS last_seen, {columns} FROM {} WHERE {} \
         GROUP BY service ORDER BY count DESC, service LIMIT 10000",
        table.name(),
        filter.sql()
    );
    let found: Vec<Service> = rows(context, sql, filter.params).await?;
    let found = found.into_iter().map(|one| (one.service.clone(), one));
    Ok(found.collect())
}

/// Both windows, with a row for each service of either.
async fn services_of(
    context: &Context,
    table: Table,
    filter: Filter,
    windows: &Windows,
) -> Result<Vec<(Service, Option<Service>)>, ApiError> {
    let mut before = match windows.before {
        Some(before) => Some(by_service(context, table, filter.clone(), before).await?),
        None => None,
    };
    let now = by_service(context, table, filter, windows.now).await?;
    let mut all: Vec<_> = now
        .into_values()
        .map(|one| {
            let old = before.as_mut();
            let old = old.map(|all| all.remove(&one.service).unwrap_or_default());
            (one, old)
        })
        .collect();
    let gone = before.into_iter().flatten().map(|(service, old)| {
        let now = Service {
            service,
            last_seen: old.last_seen.clone(),
            ..Service::default()
        };
        (now, Some(old))
    });
    all.extend(gone);
    Ok(all)
}

fn next_call(tool: &str, why: String, query: Value) -> Value {
    json!({"tool": tool, "why": why, "query": query})
}

/// Each service that wrote logs, and how it goes compared with an earlier time.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/services",
    operation_id = "listLogServices", params(("team_id" = i64, Path)), request_body = Compared,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn log_services(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Compared>,
) -> Result<Json<Value>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let asked = asked(sent)?;
    let query = &asked.query;
    let windows = Windows::new(&team, &asked, "none")?;
    let mut filter = Filter::new(&context, &team, Table::Logs, query, None).await?;
    let has_environment = in_environment(&mut filter, query);
    if let Some(search) = query["serviceNameSearch"]
        .as_str()
        .filter(|one| !one.is_empty())
    {
        let pattern = filter.params.text(format!("%{}%", like(search)));
        filter.push(format!("lower(toString(service_name)) LIKE {pattern}"));
    }
    let by = ("service_name", "service_name");
    let bars = chart(
        &context,
        Table::Logs,
        filter.clone(),
        windows.now,
        by,
        ("count()", false),
    );
    let bars = bars.await?;
    let mut all = services_of(&context, Table::Logs, filter, &windows).await?;
    all.sort_by(|(a, _), (b, _)| {
        let counts = b.numbers.count.cmp(&a.numbers.count);
        counts.then_with(|| a.service.cmp(&b.service))
    });
    let total: u64 = all.iter().map(|(one, _)| one.numbers.count).sum();
    let mut statuses: BTreeMap<&str, u64> = BTreeMap::new();
    let mut next = vec![];
    let mut shown = vec![];
    for (one, old) in &all {
        let now = &one.numbers;
        let (status, reason) = verdict(now, old.as_ref().map(|old| &old.numbers));
        *statuses.entry(status).or_default() += 1;
        let rate = percent(now.errors, now.count);
        let change = old.as_ref().map(|old| {
            let old = &old.numbers;
            let volume = (old.count > 0)
                .then(|| rounded((now.count as f64 / old.count as f64 - 1.0) * 100.0, 1));
            (
                old.count,
                rounded(rate - percent(old.errors, old.count), 2),
                volume,
            )
        });
        if ["regressed", "degraded"].contains(&status) && next.len() < 3 && !has_environment {
            next.push(next_call(
                "logs-patterns-diff",
                format!("Which errors of {} are new or more frequent", one.service),
                json!({"serviceNames": [one.service], "severityLevels": ["error", "fatal"],
                    "dateRange": {"date_from": text_of(windows.now.from),
                        "date_to": text_of(windows.now.to)}}),
            ));
        }
        shown.push(json!({
            "service_name": if one.service.is_empty() { "(no service)" } else { &one.service },
            "status": status,
            "reason": reason,
            "log_count": now.count,
            "error_count": now.errors,
            "error_rate": rounded(rate / 100.0, 4),
            "error_rate_pct": rounded(rate, 1),
            "baseline_log_count": change.map(|(count, ..)| count),
            "error_rate_delta_pp": change.map(|(_, points, _)| points),
            "log_count_change_pct": change.and_then(|(.., volume)| volume),
            "last_seen": one.last_seen,
            "volume_share_pct": rounded(percent(now.count, total), 2),
            "severity_breakdown": {"debug": one.debug, "info": one.info, "warn": one.warn,
                "error": now.errors},
            "active_rules": [],
        }));
    }
    let top: u64 = all.iter().take(5).map(|(one, _)| one.numbers.count).sum();
    Ok(Json(json!({
        "services": shown,
        "sparkline": bars,
        "total_services": all.len(),
        "summary": {
            "top_services_count": all.len().min(5),
            "top_services_volume_share_pct": rounded(percent(top, total), 2),
            "status_counts": statuses,
            "truncated": false,
        },
        "window": windows.show(("from", "to")),
        "next": next,
    })))
}

fn asked(sent: Body<Compared>) -> Result<Compared, ApiError> {
    let mut asked = body(sent)?;
    match asked.query {
        Value::Null => asked.query = json!({}),
        Value::Object(_) => {}
        _ => return Err(ApiError::invalid("query", "query must be an object")),
    }
    Ok(asked)
}

/// How each service with spans goes: requests, errors and durations, compared with an earlier
/// time. The worst come first.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/service_health",
    operation_id = "getServiceHealth", params(("team_id" = i64, Path)), request_body = Compared,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn service_health(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Compared>,
) -> Result<Json<Value>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let asked = asked(sent)?;
    let query = &asked.query;
    let limit = limit(query, 25, 200)? as usize;
    let windows = Windows::new(&team, &asked, "previous_period")?;
    let mut filter = Filter::new(&context, &team, Table::Spans, query, None).await?;
    let has_environment = in_environment(&mut filter, query);
    if query["spanScope"] != "all" {
        // Once for each request: the first span, or one that answers another service.
        filter.push("(is_root_span OR kind IN (2, 5))".into());
    }
    let all = services_of(&context, Table::Spans, filter, &windows).await?;
    let minutes = (windows.now.to - windows.now.from).num_seconds().max(1) as f64 / 60.0;
    let ms = |nano: f64| rounded(nano / 1e6, 2);
    let mut shown: Vec<Value> = all
        .iter()
        .map(|(one, old)| {
            let now = &one.numbers;
            let old = old.as_ref().map(|old| &old.numbers);
            let (status, reason) = verdict(now, old);
            let is_there = now.count > 0;
            let rate = is_there.then(|| percent(now.errors, now.count));
            let old = old.filter(|old| old.count > 0);
            let points = rate
                .zip(old)
                .map(|(rate, old)| rounded(rate - percent(old.errors, old.count), 2));
            let slower = old.filter(|old| is_there && old.p95 > 0.0);
            let slower = slower.map(|old| rounded((now.p95 / old.p95 - 1.0) * 100.0, 1));
            json!({
                "service": one.service,
                "status": status,
                "reason": reason,
                "requests": now.count,
                "throughput_per_min": rounded(now.count as f64 / minutes, 2),
                "error_count": now.errors,
                "error_rate_pct": rate.map(|rate| rounded(rate, 2)),
                "error_rate_delta_pp": points,
                "p50_ms": is_there.then(|| ms(one.p50)),
                "p95_ms": is_there.then(|| ms(now.p95)),
                "p95_change_pct": slower,
                "p99_ms": is_there.then(|| ms(one.p99)),
                "baseline_requests": old.map(|old| old.count),
                "last_seen": one.last_seen,
            })
        })
        .collect();
    let field = match query["orderBy"].as_str().unwrap_or("status") {
        "status" => None,
        "requests" | "throughput" => Some("requests"),
        "error_count" => Some("error_count"),
        "error_rate" => Some("error_rate_pct"),
        "p95" => Some("p95_ms"),
        _ => {
            let detail = "Use status, requests, error_rate or p95.";
            return Err(ApiError::invalid("orderBy", detail));
        }
    };
    let number = |row: &Value, name: &str| row[name].as_f64().unwrap_or(-1.0);
    shown.sort_by(|a, b| {
        let by_field = field.map(|name| number(b, name).total_cmp(&number(a, name)));
        by_field
            .unwrap_or_else(|| rank(&a["status"]).cmp(&rank(&b["status"])))
            .then_with(|| number(b, "requests").total_cmp(&number(a, "requests")))
    });
    let mut summary = json!({"services": shown.len(),
        "requests": all.iter().map(|(one, _)| one.numbers.count).sum::<u64>()});
    for status in STATUSES {
        summary[status] = shown
            .iter()
            .filter(|one| one["status"] == status)
            .count()
            .into();
    }
    let bad = shown
        .iter()
        .filter(|one| rank(&one["status"]) < 3 && one["status"] != "silent");
    let time = json!({"date_from": text_of(windows.now.from), "date_to": text_of(windows.now.to)});
    let next = bad.take(3).filter(|_| !has_environment).map(|one| {
        let why = format!("Which operations of {} are slow or fail", one["service"]);
        let query = json!({"serviceNames": [one["service"]], "dateRange": time});
        next_call("apm-spans-aggregate", why, query)
    });
    let next: Vec<_> = next.collect();
    let truncated = shown.len() > limit;
    shown.truncate(limit);
    let mut window = windows.show(("date_from", "date_to"));
    if windows.before.is_none() {
        window["baseline"] = Value::Null;
    }
    Ok(Json(
        json!({"window": window, "summary": summary, "services": shown, "next": next,
        "truncated": truncated, "notes": []}),
    ))
}

/// How many logs there were in each part of the time. Parts without any are left out.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/count-ranges",
    operation_id = "countLogRanges", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn count_ranges(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Value>, ApiError> {
    const STEPS: [(i64, &str); 15] = [
        (1, "1s"),
        (5, "5s"),
        (10, "10s"),
        (60, "1m"),
        (120, "2m"),
        (300, "5m"),
        (600, "10m"),
        (900, "15m"),
        (1800, "30m"),
        (3600, "1h"),
        (7200, "2h"),
        (14_400, "4h"),
        (21_600, "6h"),
        (43_200, "12h"),
        (86_400, "1d"),
    ];
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let parts = match &query["targetBuckets"] {
        Value::Null => 10,
        parts => parts
            .as_i64()
            .filter(|parts| (1..=100).contains(parts))
            .ok_or_else(|| ApiError::invalid("targetBuckets", "This must be from 1 to 100."))?,
    };
    let wanted = (range.to - range.from).num_seconds() / parts;
    let near = STEPS.iter().min_by_key(|(step, _)| (step - wanted).abs());
    let (step, name) = *near.unwrap_or(&(86_400, "1d"));
    let mut filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    filter.time(range);
    let sql = format!(
        "SELECT intDiv(toUnixTimestamp(timestamp), {step}) * {step} AS time, count() AS count \
         FROM logs WHERE {} GROUP BY time ORDER BY time LIMIT 5000",
        filter.sql()
    );
    let found: Vec<Value> = rows(&context, sql, filter.params).await?;
    let ranges = found.iter().filter_map(|row| {
        let from = DateTime::from_timestamp(row["time"].as_i64()?, 0)?;
        // The first and the last are cut by the time that was asked for.
        let to = (from + TimeDelta::seconds(step)).min(range.to);
        let from = from.max(range.from);
        Some(json!({"date_from": text_of(from), "date_to": text_of(to), "count": row["count"]}))
    });
    let ranges: Vec<_> = ranges.collect();
    Ok(Json(json!({"ranges": ranges, "interval": name})))
}

/// Something to group by, as SQL. `Err` says what is possible.
fn dimension(filter: &mut Filter, key: &str, source: &str) -> Result<String, ApiError> {
    let wrong = |detail: &str| Err(ApiError::invalid("groupBys", detail));
    if key.is_empty() {
        return wrong("Each one needs a key.");
    }
    let column = match (source, key) {
        ("column", "severity_level" | "severity_text") => "severity_text".to_owned(),
        ("column", "service_name") => key.to_owned(),
        // Zeros stand for none.
        ("column", "trace_id" | "span_id") => format!("if(match({key}, '^0*$'), '', {key})"),
        ("column", "pattern") => {
            return wrong("Patterns are found with logs-patterns-create and logs-patterns-diff.");
        }
        ("log", key) => format!("attributes[{}]", filter.params.text(key)),
        ("resource", key) => format!("resource_attributes[{}]", filter.params.text(key)),
        ("body", key) => {
            let path: Vec<_> = key
                .split('.')
                .map(|part| filter.params.text(part))
                .collect();
            format!(
                "trim(BOTH '\"' FROM JSONExtractRaw(body, {}))",
                path.join(", ")
            )
        }
        _ => return wrong("source is column, log, resource or body."),
    };
    Ok(format!("substringUTF8(toString({column}), 1, 500)"))
}

#[derive(Deserialize)]
struct Grouped {
    values: Vec<String>,
    log_count: u64,
    error_count: u64,
    first_seen: String,
    last_seen: String,
    groups: u64,
    logs: u64,
}

/// Counts logs by one to four things: `groupBys` is a list of `{"key", "source"}`, where the
/// source is `column`, `log`, `resource` or `body`. Logs without a value do not count.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/group-by",
    operation_id = "countLogGroups", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn group_logs(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Value>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let limit = limit(&query, 25, 500)?;
    let range = range(&team, &query)?;
    let one = [json!({"key": query["groupBy"], "source": query["groupBySource"]})];
    let keys = query["groupBys"].as_array().map_or(&one[..], Vec::as_slice);
    if !(1..=4).contains(&keys.len()) {
        return Err(ApiError::invalid(
            "groupBys",
            "Group by one to four things.",
        ));
    }
    let order = match query["orderGroupsBy"].as_str() {
        None | Some("log_count") => "log_count",
        Some("error_count") => "error_count",
        Some("last_seen") => "last_seen",
        _ => return Err(ApiError::invalid("orderGroupsBy", "This is not an order.")),
    };
    let mut filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    filter.time(range);
    let mut columns = vec![];
    for one in keys {
        let key = one["key"].as_str().unwrap_or_default();
        let source = one["source"].as_str().unwrap_or("log");
        columns.push(dimension(&mut filter, key, source)?);
    }
    let sql = format!(
        "SELECT [{}] AS `values`, count() AS log_count, \
         countIf(severity_text IN ('error', 'fatal')) AS error_count, \
         min(timestamp) AS first_seen, max(timestamp) AS last_seen, \
         count() OVER () AS groups, sum(count()) OVER () AS logs \
         FROM logs WHERE {} GROUP BY `values` HAVING NOT has(`values`, '') \
         ORDER BY {order} DESC, `values` LIMIT {limit}",
        columns.join(", "),
        filter.sql()
    );
    let found: Vec<Grouped> = rows(&context, sql, filter.params).await?;
    let (groups, logs) = found.first().map_or((0, 0), |one| (one.groups, one.logs));
    let truncated = groups > found.len() as u64;
    let shown = found.into_iter().map(|one| {
        json!({"value": one.values.first(), "values": one.values, "log_count": one.log_count,
            "error_count": one.error_count, "first_seen": one.first_seen,
            "last_seen": one.last_seen})
    });
    let shown: Vec<_> = shown.collect();
    Ok(Json(
        json!({"groups": shown, "total_groups": groups, "total_logs": logs,
        "truncated": truncated}),
    ))
}

/// The value of the first of these attributes that a log has, and the places of all that count.
struct Id {
    value: String,
    /// Names of the attributes, each once in the log and once in its resource.
    keys: Vec<String>,
    place: String,
}

fn id_of(filter: &mut Filter, keys: Vec<String>) -> Id {
    let mut all = vec![];
    for key in &keys {
        let key = filter.params.text(key);
        all.push(format!("attributes[{key}]"));
        all.push(format!("resource_attributes[{key}]"));
    }
    let all = format!("[{}]", all.join(", "));
    Id {
        value: format!("arrayFirst(one -> one != '', {all})"),
        place: format!("arrayFirstIndex(one -> one != '', {all})"),
        keys,
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Reached {
    total: u64,
    with_id: u64,
    ids: u64,
    place: Vec<u64>,
}

/// Whom one kind of id reaches: numbers, the most frequent ones, and where they stand.
async fn reached(
    context: &Context,
    mut filter: Filter,
    keys: Vec<String>,
) -> Result<(Reached, Vec<Value>, Value), ApiError> {
    let id = id_of(&mut filter, keys);
    let inner = format!(
        "SELECT {} AS id, {} AS place FROM logs WHERE {}",
        id.value,
        id.place,
        filter.sql()
    );
    let sql = format!(
        "SELECT count() AS total, countIf(id != '') AS with_id, uniqIf(id, id != '') AS ids, \
         topKIf(1)(place, place > 0) AS place FROM ({inner})"
    );
    let found: Vec<Reached> = rows(context, sql, filter.params.clone()).await?;
    let found = found.into_iter().next().unwrap_or_default();
    let sql = format!(
        "SELECT substringUTF8(id, 1, 500) AS value, count() AS count FROM ({inner}) \
         WHERE id != '' GROUP BY value ORDER BY count DESC, value LIMIT 5"
    );
    let top = rows(context, sql, filter.params).await?;
    let place = found.place.first().and_then(|place| {
        let place = usize::try_from(*place).ok()?.checked_sub(1)?;
        let source = if place % 2 == 0 { "log" } else { "resource" };
        Some(json!({"source": source, "key": id.keys.get(place / 2)?}))
    });
    Ok((found, top, place.unwrap_or_default()))
}

/// How many sessions and people the matching logs are about, by the attributes for them.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/impact",
    operation_id = "getLogsImpact", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn impact(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Value>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let query = search(sent)?;
    let range = range(&team, &query)?;
    let mut filter = Filter::new(&context, &team, Table::Logs, &query, None).await?;
    filter.time(range);
    let settings = settings::read(&context, &team).await?;
    let (sessions, people) = (settings.session_id_keys(), settings.distinct_id_keys());
    let (session, top_sessions, session_key) = reached(&context, filter.clone(), sessions).await?;
    let (person, top_people, person_key) = reached(&context, filter, people).await?;
    Ok(Json(json!({
        "total": session.total,
        "logsWithSessionId": session.with_id,
        "sessions": session.ids,
        "logsWithDistinctId": person.with_id,
        "users": person.ids,
        "topSessions": top_sessions,
        "topUsers": top_people,
        "sessionGroupKey": session_key,
        "personGroupKey": person_key,
    })))
}

/// Which patterns of logs are new, gone, or come at another rate than before.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/patterns_diff",
    operation_id = "compareLogPatterns", params(("team_id" = i64, Path)), request_body = Compared,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn patterns_diff(
    state: State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Compared>,
) -> Result<Json<Value>, ApiError> {
    let own = open(&state, &headers, &team, LOGS).await?;
    let mut asked = asked(sent)?;
    let windows = Windows::new(&own, &asked, "previous_week")?;
    let before = windows.before;
    let before = before.unwrap_or_else(|| earlier(windows.now, TimeDelta::days(7)));
    let time =
        |range: Range| json!({"date_from": text_of(range.from), "date_to": text_of(range.to)});
    let limit = limit(&asked.query, 50, 200)? as usize;
    asked.query["dateRange"] = time(windows.now);
    asked.query["compareDateRange"] = time(before);
    let query = asked.query.clone();
    let search = Search { query: asked.query };
    let found = logs::patterns(state, headers, Path(team), Ok(Json(search))).await?;
    let found = serde_json::to_value(found.0).map_err(ApiError::internal)?;
    let length = |range: Range| (range.to - range.from).num_seconds().max(1) as f64;
    let (long, old_long) = (length(windows.now), length(before));
    let old_total = found["baseline_total_count"].as_u64().unwrap_or(0);
    let mut entries: Vec<(usize, f64, Value)> = vec![];
    for pattern in found["patterns"].as_array().into_iter().flatten() {
        let now = pattern["estimated_count"].as_u64().unwrap_or(0);
        let old = pattern["baseline_count"].as_u64().unwrap_or(0);
        let share = pattern["volume_share_pct"].as_f64().unwrap_or(0.0);
        let has_errors = pattern["error_count"].as_u64().unwrap_or(0) > 0;
        let ratio = (old > 0).then(|| (now as f64 / long) / (old as f64 / old_long));
        let (kind, order, size) = match ratio {
            None if share >= 1.0 || has_errors => ("new", 0, now as f64),
            Some(ratio) if now > 0 && (ratio >= 2.0 || ratio <= 0.5) => {
                ("rate_shift", 1, ratio.ln().abs())
            }
            Some(_) if now == 0 => ("gone", 2, old as f64),
            _ => continue,
        };
        let entry = json!({
            "masked_example": pattern["pattern"],
            "services": pattern["services"],
            "first_seen_ever": null,
            "classification": kind,
            "rate_ratio": ratio.map(|ratio| rounded(ratio, 2)),
            "pattern": pattern,
            "baseline_estimated_count": (old > 0).then_some(old),
            "baseline_volume_share_pct": (old > 0).then(|| rounded(percent(old, old_total), 2)),
        });
        entries.push((order, size, entry));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.total_cmp(&a.1)));
    let truncated = entries.len() > limit;
    let entries: Vec<_> = entries
        .into_iter()
        .take(limit)
        .map(|(_, _, one)| one)
        .collect();
    let next = entries.iter().take(3).filter_map(|entry| {
        let regex = entry["pattern"]["match_regex"].as_str()?;
        (entry["classification"] != "gone").then_some(())?;
        let mut query = query.clone();
        if let Some(query) = query.as_object_mut() {
            query.remove("compareDateRange");
            query.remove("compare");
        }
        query["filterGroup"] = json!({"type": "AND", "values": [query["filterGroup"],
            {"type": "log", "key": "message", "operator": "regex", "value": regex}]});
        let why = format!("Logs of the pattern {}", entry["masked_example"]);
        Some(next_call("query-logs", why, query))
    });
    let next: Vec<_> = next.collect();
    let mut notes = vec![];
    if old_total == 0 {
        notes.push("There are no logs in the earlier time, so everything is new.");
    }
    let half = |range: Range, scanned: &Value, total: &Value| {
        let (some, all) = (scanned.as_u64(), total.as_u64());
        let covered = some.zip(all).filter(|(_, all)| *all > 0);
        let covered = covered.map(|(some, all)| rounded(percent(some, all), 1));
        json!({"source": "body_mining", "scanned_count": scanned, "total_count": total,
            "sampled": found["sampled"], "sample_coverage_pct": covered,
            "date_from": text_of(range.from), "date_to": text_of(range.to)})
    };
    Ok(Json(json!({
        "window": {"current": {"from": text_of(windows.now.from), "to": text_of(windows.now.to)},
            "baseline": {"from": text_of(before.from), "to": text_of(before.to)},
            "timezone": "UTC"},
        "source": "body_mining",
        "pattern_version": null,
        "sampled": found["sampled"],
        "truncated": truncated,
        "notes": notes,
        "next": next,
        "entries": entries,
        "current": half(windows.now, &found["scanned_count"], &found["total_count"]),
        // Of the earlier time only the number of logs is known.
        "baseline": half(before, &Value::Null, &found["baseline_total_count"]),
    })))
}

/// Percentiles and sums of `duration_nano`, for each group.
const DURATIONS: &str = "sum(duration_nano) AS total_duration_nano, \
    avg(duration_nano) AS avg_duration_nano, \
    arrayMap(one -> toFloat64(one), \
        quantilesTDigest(0.5, 0.95, 0.99, 0.999)(duration_nano)) AS quantiles, \
    countIf(status_code = 2) AS error_count";
/// Of the query around it.
const QUANTILES: &str = "quantiles[1] AS p50_duration_nano, quantiles[2] AS p95_duration_nano, \
    quantiles[3] AS p99_duration_nano, quantiles[4] AS p999_duration_nano";

/// Spans by service and name in one window. `page`: how many, and after how many.
async fn operations(
    context: &Context,
    mut filter: Filter,
    range: Range,
    is_by_route: bool,
    page: (u64, u64),
) -> Result<Vec<Value>, ApiError> {
    filter.time(range);
    let name = match is_by_route {
        true => {
            filter.push("kind = 2 AND attributes['http.route'] != ''".into());
            "trimLeft(concat(if(attributes['http.request.method'] != '', \
                attributes['http.request.method'], attributes['http.method']), ' ', \
                attributes['http.route']))"
        }
        false => "name",
    };
    let sql = format!(
        "SELECT service_name, operation AS name, count, error_count, total_duration_nano, \
         avg_duration_nano, {QUANTILES} FROM (\
         SELECT toString(service_name) AS service_name, {name} AS operation, count() AS count, \
         {DURATIONS} FROM trace_spans WHERE {} GROUP BY service_name, operation \
         ORDER BY total_duration_nano DESC, service_name, operation LIMIT {} OFFSET {}) \
         ORDER BY total_duration_nano DESC, service_name, name",
        filter.sql(),
        page.0,
        page.1,
    );
    rows(context, sql, filter.params).await
}

fn numbers_of(row: &Value) -> Numbers {
    Numbers {
        count: row["count"].as_u64().unwrap_or(0),
        errors: row["error_count"].as_u64().unwrap_or(0),
        p95: row["p95_duration_nano"].as_f64().unwrap_or(0.0),
    }
}

/// Where the time of the spans goes, by service and name, or by route with `groupByEndpoint`.
/// `compareFilter` adds another time, and `includeHealth` says what got worse.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/aggregate",
    operation_id = "aggregateSpans", params(("team_id" = i64, Path)), request_body = Compared,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn aggregate(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Compared>,
) -> Result<Json<Value>, ApiError> {
    const MAX_ROWS: u64 = 5000;
    let team = open(&context, &headers, &team, TRACING).await?;
    let asked = asked(sent)?;
    let query = &asked.query;
    let limit = limit(query, 100, MAX_ROWS)?;
    let offset = query["offset"].as_u64().unwrap_or(0).min(1_000_000);
    let now = range(&team, query)?;
    let by_route = query["groupByEndpoint"] == true;
    let filter = Filter::new(&context, &team, Table::Spans, query, None).await?;
    let page = (limit + 1, offset);
    let mut results = operations(&context, filter.clone(), now, by_route, page).await?;
    let has_more = results.len() as u64 > limit;
    results.truncate(limit as usize);
    let compare = match compared(query, now)? {
        Some(before) => Some((before, (limit, offset))),
        // Those of this page can stand anywhere in the earlier time.
        None if query["includeHealth"] == true => {
            let windows = Windows::new(&team, &asked, "previous_period")?;
            windows.before.map(|before| (before, (MAX_ROWS, 0)))
        }
        None => None,
    };
    let old = match compare {
        Some((before, page)) => Some(operations(&context, filter, before, by_route, page).await?),
        None => None,
    };
    let place = |row: &Value| {
        let text = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
        (text("service_name"), text("name"))
    };
    let known: Option<BTreeMap<_, _>> = old
        .as_ref()
        .filter(|_| query["includeHealth"] == true)
        .map(|old| {
            old.iter()
                .map(|one| (place(one), numbers_of(one)))
                .collect()
        });
    for row in &mut results {
        let health = known.as_ref().map(|known| {
            let old = known.get(&place(row)).cloned().unwrap_or_default();
            verdict(&numbers_of(row), Some(&old))
        });
        row["health_status"] = health.as_ref().map(|(status, _)| *status).into();
        row["health_reason"] = health.map(|(_, reason)| reason).into();
        for name in [
            "sessions",
            "users",
            "spans_with_session_id",
            "spans_with_distinct_id",
        ] {
            row[name] = Value::Null;
        }
    }
    let is_compared = query["compareFilter"]["compare"] == true;
    Ok(Json(
        json!({"results": results, "compare": old.filter(|_| is_compared),
        "has_more": has_more, "next_offset": has_more.then(|| offset + limit)}),
    ))
}

/// Spans by the value of one attribute: what is different about the bad ones.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/attribute-breakdown",
    operation_id = "breakDownSpans", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn attribute_breakdown(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Value>, ApiError> {
    let team = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let now = range(&team, &query)?;
    let key = query["breakdownKey"].as_str().filter(|key| !key.is_empty());
    let key = key.ok_or_else(|| ApiError::invalid("breakdownKey", "This field is required."))?;
    let map = match query["breakdownType"].as_str() {
        Some("span_attribute") => "attributes",
        Some("span_resource_attribute") => "resource_attributes",
        _ => {
            let detail = "Use span_attribute or span_resource_attribute.";
            return Err(ApiError::invalid("breakdownType", detail));
        }
    };
    let order = match query["orderBy"] == "error_count" {
        true => "error_count",
        false => "count",
    };
    let limit = limit(&query, 100, 5000)?;
    let filter = Filter::new(&context, &team, Table::Spans, &query, None).await?;
    let mut found = vec![];
    for range in [Some(now), compared(&query, now)?] {
        let Some(range) = range else {
            continue;
        };
        let mut filter = filter.clone();
        filter.time(range);
        let key = filter.params.text(key);
        let sql = format!(
            "SELECT value, count, error_count, quantiles[1] AS p50_duration_nano, \
             quantiles[2] AS p95_duration_nano FROM (\
             SELECT substringUTF8({map}[{key}], 1, 500) AS value, count() AS count, {DURATIONS} \
             FROM trace_spans WHERE {} GROUP BY value ORDER BY {order} DESC, value LIMIT {limit}) \
             ORDER BY {order} DESC, value",
            filter.sql()
        );
        let one: Vec<Value> = rows(&context, sql, filter.params).await?;
        found.push(one);
    }
    let mut found = found.into_iter();
    Ok(Json(
        json!({"results": found.next(), "compare": found.next()}),
    ))
}

/// What a span of a service calls, and how long that takes: each span with the one above it, in
/// the traces that have `spanName` of `serviceName`.
#[utoipa::path(post, path = "/api/projects/{team_id}/tracing/spans/tree",
    operation_id = "getSpanTree", params(("team_id" = i64, Path)), request_body = Search,
    responses((status = 200, body = Object), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn tree(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<Search>,
) -> Result<Json<Value>, ApiError> {
    /// The newest ones. More would not fit into the memory of one query.
    const TRACES: u32 = 2000;
    let own = open(&context, &headers, &team, TRACING).await?;
    let query = search(sent)?;
    let now = range(&own, &query)?;
    let needed = |name: &'static str| {
        let value = query[name].as_str().filter(|value| !value.is_empty());
        value.ok_or_else(|| ApiError::invalid(name, "This field is required."))
    };
    let (name, service) = (needed("spanName")?, needed("serviceName")?);
    let filter = Filter::new(&context, &own, Table::Spans, &query, None).await?;
    let mut found = vec![];
    for range in [Some(now), compared(&query, now)?] {
        let Some(range) = range else {
            continue;
        };
        let mut filter = filter.clone();
        filter.time(range);
        // Those above them can have begun before.
        let mut all = Filter {
            params: filter.params,
            parts: vec![format!("team_id = {} AND expires_at > now()", own.id)],
        };
        all.time(Range {
            from: range.from - TimeDelta::hours(1),
            to: range.to,
        });
        let (name, service) = (all.params.text(name), all.params.text(service));
        let traces = format!(
            "SELECT trace_id FROM trace_spans WHERE {} AND name = {name} \
             AND service_name = {service} GROUP BY trace_id ORDER BY max(timestamp) DESC \
             LIMIT {TRACES}",
            filter.parts.join(" AND ")
        );
        let sql = format!(
            "WITH matched AS ({traces}) \
             SELECT parent_service, if(parent_name = '', '<ROOT>', parent_name) AS parent_name, \
             service_name, name, count, error_count, total_duration_nano, avg_duration_nano, \
             {QUANTILES}, avg_start_offset_nano, \
             if(parent_name = '', NULL, count / parents) AS calls_per_parent_invocation FROM (\
             SELECT above.service AS parent_service, above.name AS parent_name, \
             child.service AS service_name, child.name AS name, count() AS count, {DURATIONS}, \
             avg(if(above.name = '', 0, greatest(0, \
                 dateDiff('microsecond', above.started, child.started) * 1000))) \
                 AS avg_start_offset_nano, \
             uniqExact(child.trace_id, child.parent_span_id) AS parents \
             FROM (SELECT trace_id, parent_span_id, toString(service_name) AS service, name, \
                 duration_nano, status_code, timestamp AS started FROM trace_spans \
                 WHERE {all} AND service_name = {service} AND trace_id IN (SELECT trace_id FROM matched)) AS child \
             LEFT JOIN (SELECT trace_id, span_id, toString(service_name) AS service, name, \
                 timestamp AS started FROM trace_spans \
                 WHERE {all} AND trace_id IN (SELECT trace_id FROM matched)) AS above \
             ON above.trace_id = child.trace_id AND above.span_id = child.parent_span_id \
             GROUP BY parent_service, parent_name, service_name, name \
             ORDER BY total_duration_nano DESC LIMIT 5000) \
             ORDER BY total_duration_nano DESC, service_name, name",
            all = all.sql(),
        );
        let one: Vec<Value> = rows(&context, sql, all.params).await?;
        found.push(one);
    }
    let mut found = found.into_iter();
    Ok(Json(
        json!({"results": found.next(), "compare": found.next()}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(count: u64, errors: u64, ms: f64) -> Numbers {
        let p95 = ms * 1e6;
        Numbers { count, errors, p95 }
    }

    #[test]
    fn says_how_a_service_goes() {
        let status = |now: Numbers, before: Numbers| verdict(&now, Some(&before)).0;
        let fine = numbers(100, 1, 20.0);
        for (now, before, expected) in [
            (fine.clone(), fine.clone(), "ok"),
            (numbers(0, 0, 0.0), fine.clone(), "silent"),
            (fine.clone(), numbers(0, 0, 0.0), "new"),
            (numbers(100, 4, 20.0), fine.clone(), "regressed"),
            (numbers(100, 1, 40.0), fine.clone(), "regressed"),
            // Too few to say, or nothing that anybody would notice.
            (numbers(5, 0, 90.0), fine.clone(), "ok"),
            (numbers(100, 1, 3.0), numbers(100, 1, 1.0), "ok"),
            (numbers(100, 8, 20.0), numbers(100, 7, 20.0), "degraded"),
            (numbers(100, 4, 20.0), numbers(100, 6, 20.0), "recovered"),
            (numbers(100, 0, 20.0), numbers(100, 2, 20.0), "improved"),
            (numbers(100, 1, 20.0), numbers(100, 1, 40.0), "improved"),
        ] {
            assert_eq!(
                status(now.clone(), before.clone()),
                expected,
                "{now:?} {before:?}"
            );
        }
        assert_eq!(verdict(&numbers(100, 5, 1.0), None).0, "degraded");
        assert_eq!(verdict(&fine, None), ("ok", String::new()));
    }

    #[test]
    fn compares_with_an_earlier_time() -> Result<(), ApiError> {
        let time = |hour: i64| DateTime::from_timestamp(hour * 3600, 0).unwrap_or_default();
        let now = Range {
            from: time(1000),
            to: time(1002),
        };
        let hours = |filter: Value| -> Result<Option<i64>, ApiError> {
            let found = compared(&json!({"compareFilter": filter}), now)?;
            Ok(found.map(|one| (now.from - one.from).num_hours()))
        };
        assert_eq!(hours(Value::Null)?, None);
        assert_eq!(hours(json!({"compare": true}))?, Some(2));
        assert_eq!(
            hours(json!({"compare": true, "compare_to": "-7d"}))?,
            Some(168)
        );
        for wrong in ["-", "x", "-5y", "-99999d", "é"] {
            assert!(
                hours(json!({"compare": true, "compare_to": wrong})).is_err(),
                "{wrong}"
            );
        }
        Ok(())
    }
}
