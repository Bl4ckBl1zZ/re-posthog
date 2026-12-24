//! What PostHog tells about a project as a whole: which insights people look at, whether their
//! numbers can be trusted, what changed lately, how long events stay, and the week of a site.

use app_core::auth::Scope;
use axum::http::{Method, StatusCode};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde_json::{Map, Value, json};

use super::{Answer, Asked, encoded, invalid, only, refuse, refused, rows};

type Refused = Box<axum::response::Response>;

/// Entries of a log that are read for a list.
const MOST: usize = 500;
/// The periods that one can pick, in months. Others are possible, too.
const MONTHS: [i64; 8] = [1, 3, 12, 24, 36, 60, 84, 120];
/// As the setting allows: 36,500 days.
const LONGEST: i64 = 1199;

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    Trending,
    /// Of a saved insight, or of the query in the body.
    Checks(Option<String>),
    Changes,
    LogFilters,
    Enable,
    Retention,
    SetRetention,
    /// How many events a shorter time would delete.
    Expiring,
    Digest,
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    Some(match (method.as_str(), rest) {
        ("GET", ["insights", "trending"]) => Plan::Trending,
        ("GET", ["insights", id, "data_checks"]) => Plan::Checks(Some((*id).into())),
        ("POST", ["insights", "data_checks"]) => Plan::Checks(None),
        ("GET", ["change_feed"]) => Plan::Changes,
        ("GET", ["advanced_activity_logs", "available_filters"]) => Plan::LogFilters,
        ("POST", ["product_enablement"]) => Plan::Enable,
        ("GET", ["events_retention"]) => Plan::Retention,
        ("POST", ["events_retention"]) => Plan::SetRetention,
        ("GET", ["events_retention", "deletion_count"]) => Plan::Expiring,
        ("GET", ["web_analytics", "weekly_digest"]) => Plan::Digest,
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let base = format!("/api/projects/{team}");
    let environment = format!("/api/environments/{team}/");
    match plan {
        Plan::Trending => trending(asked, team, &base).await,
        Plan::Checks(id) => {
            let query = match id {
                Some(id) => insight(asked, &base, &id).await?["query"].clone(),
                None => asked.body["query"].clone(),
            };
            checks(asked, team, &query).await
        }
        Plan::Changes => changes(asked, &base).await,
        Plan::LogFilters => {
            let path = format!("{base}/activity_log/?limit={MOST}");
            Ok(log_filters(&rows(asked.get(&path).await?)))
        }
        Plan::Enable => {
            let place = asked.get(&environment).await?;
            let (change, results) = enabled(&place, &asked.body["products"])?;
            if change.as_object().is_some_and(|change| !change.is_empty()) {
                asked.patch(&environment, change).await?;
            }
            Ok(json!({"results": results}))
        }
        Plan::Retention => Ok(retention(&asked.get(&environment).await?, Utc::now())),
        Plan::SetRetention => {
            let days = match asked.body.get("retention_months") {
                Some(Value::Null) => None,
                Some(months) => Some(days(months.as_i64())?),
                None => return Err(invalid("retention_months", "This field is needed.")),
            };
            let change = json!({"event_retention_days": days});
            let place = asked.patch(&environment, change).await?;
            Ok(retention(&place, Utc::now()))
        }
        Plan::Expiring => {
            let months = asked.given("retention_months");
            let months = months.and_then(|months| months.parse().ok());
            let query = format!(
                "SELECT count() FROM events WHERE timestamp < now() - INTERVAL {} DAY",
                days(months)?
            );
            let found = asked.sql(team, &query, json!({}), json!({})).await?;
            let count = found.first().and_then(|row| row.first());
            Ok(json!({"retention_months": months, "events_deleted": count}))
        }
        Plan::Digest => digest(asked, team).await,
    }
}

/// An insight by its number or its short id.
async fn insight(asked: &Asked, base: &str, id: &str) -> Answer {
    asked.get(&format!("{base}/insights/{id}/")).await
}

/// Insights by how many people opened them. The server keeps one row for each of them, so
/// that is the count, as it is in PostHog.
async fn trending(asked: &Asked, team: &str, base: &str) -> Answer {
    let (context, access) = asked.access(team, Scope::read("insight")).await?;
    let days = asked.number("days", 7).clamp(1, 365) as i32;
    let limit = asked.number("limit", 10).clamp(1, 100);
    let found: Vec<(String, i64, Value, i64)> = sqlx::query_as(concat!(
        "SELECT i.short_id, count(*), jsonb_path_query_array(
             jsonb_agg(",
        app_core::user_json!("v.user_id"),
        " ORDER BY v.viewed_at DESC), '$[0 to 2]'), count(*) OVER ()
         FROM insight_views v JOIN insights i ON i.id = v.insight_id
         WHERE i.team_id = $1 AND i.deleted_at IS NULL AND i.saved
             AND v.viewed_at > now() - make_interval(days => $2)
         GROUP BY i.id ORDER BY count(*) DESC, max(v.viewed_at) DESC LIMIT $3 OFFSET $4"
    ))
    .bind(access.team.id)
    .bind(days)
    .bind(limit as i64)
    .bind(asked.number("offset", 0) as i64)
    .fetch_all(&context.postgres)
    .await
    .map_err(|error| refused(error.into()))?;
    let count = found.first().map_or(0, |row| row.3);
    let mut results = vec![];
    for (id, views, viewers, _) in found {
        let path = format!("{base}/insights/?short_id={}", encoded(&id));
        // Somebody can have deleted it since.
        let Some(mut one) = rows(asked.get(&path).await?).into_iter().next() else {
            continue;
        };
        if let Some(one) = one.as_object_mut() {
            one.remove("result");
        }
        one["view_count"] = views.into();
        one["viewers"] = viewers;
        results.push(one);
    }
    Ok(json!({"count": count, "next": null, "previous": null, "results": results}))
}

const CHECKS: [&str; 4] = [
    "internal_users",
    "local_development",
    "bot_traffic",
    "duplicate_events",
];
const LOCAL: &str =
    r"(?i)^(localhost|[a-z0-9.-]+\.localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])(:[0-9]+)?$";

/// What is wrong with the events of an insight.
#[derive(Default)]
struct Events {
    all: u64,
    /// Without those of test accounts. `None`: the insight leaves them out itself.
    kept: Option<u64>,
    has_test_filter: bool,
    local: Found,
    bots: Found,
    repeated: Found,
}

#[derive(Default)]
struct Found {
    count: u64,
    top_events: Vec<String>,
}

/// Which events an insight counts, as a condition and its values.
fn events_of(query: &Value) -> Option<(String, Map<String, Value>)> {
    let mut values = Map::new();
    let mut any = vec![];
    for node in query["series"].as_array()? {
        match (node["kind"].as_str()?, &node["event"], node["id"].as_i64()) {
            ("EventsNode", Value::String(event), _) => {
                let name = format!("e{}", values.len());
                any.push(format!("event = {{{name}}}"));
                values.insert(name, event.clone().into());
            }
            ("EventsNode", _, _) => any.push("1 = 1".into()),
            ("ActionsNode", _, Some(id)) => any.push(format!("matchesAction({id})")),
            _ => return None,
        }
    }
    (!any.is_empty()).then(|| (format!("({})", any.join(" OR ")), values))
}

async fn checks(asked: &Asked, team: &str, query: &Value) -> Answer {
    let query = match query["source"].is_object() {
        true => &query["source"],
        false => query,
    };
    let is_known = matches!(
        query["kind"].as_str(),
        Some("TrendsQuery" | "FunnelsQuery" | "StickinessQuery" | "LifecycleQuery")
    );
    let Some((condition, mut values)) = events_of(query).filter(|_| is_known) else {
        let skipped = CHECKS.map(|key| json!({"key": key, "level": "skipped"}));
        return Ok(json!({"status": "unsupported", "checks": skipped, "coverage": null}));
    };
    let is_filtered = query["filterTestAccounts"] == true;
    let mut range = only(
        &query["dateRange"],
        &["date_from", "date_to", "explicitDate"],
    );
    if range.get("date_from").is_none_or(Value::is_null) {
        range.insert("date_from".into(), "-7d".into());
    }
    let filters = |is_filtered: bool| {
        json!({"dateRange": range, "filterTestAccounts": is_filtered,
        "properties": match query["properties"].is_null() {
            true => json!([]),
            false => query["properties"].clone(),
        }})
    };
    let kept = format!("SELECT count() FROM events WHERE {condition} AND {{filters}}");
    let kept = asked.sql(team, &kept, values.clone().into(), filters(true));
    values.insert("local".into(), LOCAL.into());
    let all = format!(
        "SELECT event, count() AS sent,
             countIf(match(coalesce(toString(properties.$host), ''), {{local}})),
             countIf(properties.$virt_traffic_type IN ('Bot', 'AI Agent')),
             count() - uniqExact(distinct_id, timestamp),
             toString(toDate(min(timestamp))), toString(toDate(max(timestamp)))
         FROM events WHERE {condition} AND {{filters}}
         GROUP BY event ORDER BY sent DESC LIMIT 1000"
    );
    let all = asked.sql(team, &all, values.into(), filters(is_filtered));
    let place = format!("/api/environments/{team}/");
    let (kept, all, place) = tokio::try_join!(kept, all, asked.get(&place))?;
    let number = |row: &[Value], at: usize| row.get(at).and_then(Value::as_u64).unwrap_or(0);
    let sum = |at: usize| {
        let mut rows: Vec<_> = all.iter().filter(|row| number(row, at) > 0).collect();
        rows.sort_by_key(|row| std::cmp::Reverse(number(row, at)));
        let names = rows.iter().take(3).filter_map(|row| row.first()?.as_str());
        Found {
            count: rows.iter().map(|row| number(row, at)).sum(),
            top_events: names.map(str::to_owned).collect(),
        }
    };
    let found = Events {
        all: sum(1).count,
        kept: (!is_filtered).then(|| kept.first().map_or(0, |row| number(row, 0))),
        has_test_filter: place["test_account_filters"]
            .as_array()
            .is_some_and(|all| !all.is_empty()),
        local: sum(2),
        bots: sum(3),
        repeated: sum(4),
    };
    let day = |at: usize| all.iter().filter_map(move |row| row.get(at)?.as_str());
    let days = day(5).min().zip(day(6).max());
    let mut out = judged(&found);
    out["coverage"] = match days {
        Some((from, to)) => {
            let dates = from
                .parse::<NaiveDate>()
                .ok()
                .zip(to.parse::<NaiveDate>().ok());
            let count = dates.map(|(from, to)| (to - from).num_days() + 1);
            json!({"date_from": from, "date_to": to, "days_in_range": count,
                "checked_date_from": from, "checked_date_to": to, "days_checked": count,
                "filters_test_accounts": is_filtered, "events_checked": found.all,
                "sample": null})
        }
        None => Value::Null,
    };
    Ok(out)
}

/// The levels have PostHog's limits.
fn judged(found: &Events) -> Value {
    if found.all == 0 {
        let skipped = CHECKS.map(|key| json!({"key": key, "level": "skipped"}));
        return json!({"status": "no_events", "checks": skipped});
    }
    let share = |count: u64| count as f64 / found.all as f64;
    // At least so many, and so many of all.
    let level = |count: u64, least: u64, part: f64| match share(count) {
        share if count < least || share < part => "passed",
        share if share >= 0.2 => "problem",
        _ => "warning",
    };
    let check = |key: &str, level: &str, count: u64, action: Value, names: &[String]| {
        json!({"key": key, "level": level, "skip_reason": null, "method": "counted",
            "events": count, "share": share(count), "scaled": false,
            "action": if level == "passed" { Value::Null } else { action },
            "top_events": names})
    };
    let settings = json!("open_filter_settings");
    let internal = match found.kept {
        // Then none of theirs are in the numbers.
        None => check("internal_users", "passed", 0, Value::Null, &[]),
        Some(_) if !found.has_test_filter => {
            json!({"key": "internal_users", "level": "skipped", "skip_reason": null,
                "detail": "The project has no filter for internal and test users."})
        }
        Some(kept) => {
            let count = found.all.saturating_sub(kept);
            let level = level(count, 50, 0.01);
            let mut internal = check(
                "internal_users",
                level,
                count,
                json!("filter_internal_users"),
                &[],
            );
            internal["removed_by_filter"] = count.into();
            internal
        }
    };
    let (local, bots, twice) = (&found.local, &found.bots, &found.repeated);
    // If nearly all are local, it is an app that runs so. And it is for the owner to say.
    let is_local = local.count >= 50 && share(local.count) < 0.9;
    let mut checks = vec![
        internal,
        check(
            "local_development",
            if is_local { "warning" } else { "passed" },
            local.count,
            settings.clone(),
            &local.top_events,
        ),
        check(
            "bot_traffic",
            level(bots.count, 50, 0.01),
            bots.count,
            settings,
            &bots.top_events,
        ),
        check(
            "duplicate_events",
            level(twice.count, 100, 0.05),
            twice.count,
            Value::Null,
            &twice.top_events,
        ),
    ];
    if checks[2]["level"] != "passed" {
        checks[2]["filter_to_add"] = json!({"key": "$virt_traffic_type", "type": "event",
            "operator": "is_not", "value": ["AI Agent", "Bot"]});
    }
    let has = |level: &str| checks.iter().any(|one| one["level"] == level);
    let status = if has("problem") {
        "problem"
    } else if has("warning") {
        "warning"
    } else if has("skipped") {
        "partial"
    } else {
        "passed"
    };
    json!({"status": status, "checks": checks})
}

/// `date_from` and `date_to` of the address. Without them the last 24 hours.
fn window(asked: &Asked) -> Result<(DateTime<Utc>, DateTime<Utc>), Refused> {
    let time = |name: &str| match asked.given(name) {
        None => Ok(None),
        Some(text) => {
            let day = || {
                let day = text.parse::<NaiveDate>().ok()?;
                Some(day.and_hms_opt(0, 0, 0)?.and_utc())
            };
            let time = DateTime::parse_from_rfc3339(text);
            let time = time.map(|time| time.to_utc()).ok().or_else(day);
            time.map(Some)
                .ok_or_else(|| invalid(name, "Give a time in the form of ISO 8601."))
        }
    };
    let to = time("date_to")?.unwrap_or_else(Utc::now);
    let from = match time("date_from")? {
        Some(from) => from,
        None => to - Duration::hours(24),
    };
    match from < to {
        true => Ok((from, to)),
        false => Err(invalid("date_from", "This must be before date_to.")),
    }
}

fn time_of(value: &Value) -> Option<DateTime<Utc>> {
    let time = DateTime::parse_from_rfc3339(value.as_str()?).ok()?;
    Some(time.to_utc())
}

async fn changes(asked: &Asked, base: &str) -> Answer {
    let (from, to) = window(asked)?;
    let limit = asked.number("limit", 50).clamp(1, 200);
    let kinds = asked.given("kinds").unwrap_or_default();
    let wants = |kind: &str| kinds.is_empty() || kinds.split(',').any(|one| one.trim() == kind);
    let dates = format!(
        "date_from={}&date_to={}",
        encoded(&from.to_rfc3339()),
        encoded(&to.to_rfc3339())
    );
    let mut all = vec![];
    for (kind, scope) in [
        ("feature_flag", "FeatureFlag"),
        ("experiment", "Experiment"),
    ] {
        if wants(kind) {
            let path = format!("{base}/activity_log/?scope={scope}&{dates}&limit={MOST}");
            let entries = rows(asked.get(&path).await?);
            all.extend(entries.iter().map(|entry| logged(kind, entry)));
        }
    }
    if wants("release") {
        let path = format!("{base}/error_tracking/releases?limit={MOST}");
        let releases = rows(asked.get(&path).await?);
        all.extend(releases.iter().map(|one| {
            json!({"kind": "release", "timestamp": one["created_at"], "item_id": one["id"],
                "name": one["version"], "activity": "released", "changed_fields": [],
                "service": one["project"], "actor_name": null})
        }));
    }
    if wants("annotation") {
        let path = format!("{base}/annotations?{dates}&limit={MOST}");
        let notes = rows(asked.get(&path).await?);
        all.extend(notes.iter().map(|one| {
            json!({"kind": "annotation", "timestamp": one["date_marker"],
                "item_id": one["id"].to_string(), "name": one["content"],
                "activity": "annotated", "changed_fields": [], "service": null,
                "actor_name": person(&one["created_by"])})
        }));
    }
    Ok(newest(all, from, to, limit))
}

/// The latest first, and only those in the time that was asked for.
fn newest(all: Vec<Value>, from: DateTime<Utc>, to: DateTime<Utc>, limit: usize) -> Value {
    let times = all.into_iter().filter_map(|one| {
        let time = time_of(&one["timestamp"])?;
        (from <= time && time <= to).then_some((time, one))
    });
    let mut times: Vec<_> = times.collect();
    times.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    let has_more = times.len() > limit;
    let results: Vec<_> = times.into_iter().take(limit).map(|one| one.1).collect();
    json!({"results": results, "has_more": has_more})
}

fn person(user: &Value) -> Option<&str> {
    let name = user["first_name"].as_str().filter(|name| !name.is_empty());
    name.or(user["email"].as_str())
}

/// An entry of the activity log. Fields stand there as names, or with their values.
fn logged(kind: &str, entry: &Value) -> Value {
    let detail = &entry["detail"];
    let fields = detail["changes"].as_array().into_iter().flatten();
    let fields = fields.filter_map(|one| one.as_str().or(one["field"].as_str()));
    let name = match detail["name"].is_string() {
        true => &detail["name"],
        false => &detail["key"],
    };
    json!({"kind": kind, "timestamp": entry["created_at"], "item_id": entry["item_id"],
        "name": name, "activity": entry["activity"], "changed_fields": fields.collect::<Vec<_>>(),
        "service": null, "actor_name": person(&entry["user"])})
}

/// What stands in the newest entries.
fn log_filters(entries: &[Value]) -> Value {
    let named = |name: &str| {
        let values = entries.iter().filter_map(|entry| entry[name].as_str());
        let values: std::collections::BTreeSet<_> = values.collect();
        let values = values.into_iter().map(|value| json!({"value": value}));
        values.collect::<Vec<_>>()
    };
    let mut users: Vec<Value> = vec![];
    for user in entries.iter().map(|entry| &entry["user"]) {
        if user["uuid"].is_string() && !users.iter().any(|one| one["value"] == user["uuid"]) {
            users.push(json!({"value": user["uuid"], "label": person(user)}));
        }
    }
    json!({
        "static_filters": {"users": users, "scopes": named("scope"),
            "activities": named("activity"), "clients": []},
        "detail_fields": {},
    })
}

/// The change that turns these products on, and what each of them was.
fn enabled(place: &Value, products: &Value) -> Result<(Value, Value), Refused> {
    let (mut change, mut results) = (json!({}), Map::new());
    let products = products.as_array().filter(|all| !all.is_empty());
    let products = products.ok_or_else(|| invalid("products", "Name at least one product."))?;
    for product in products {
        let name = product.as_str().unwrap_or_default();
        let is_on = match name {
            "session_replay" => {
                change["session_recording_opt_in"] = true.into();
                place["session_recording_opt_in"] == true
            }
            "error_tracking" => {
                change["settings"] = json!({"autocapture_exceptions_opt_in": true});
                place["settings"]["autocapture_exceptions_opt_in"] == true
            }
            "conversations" => {
                let detail = "This server does not have support conversations.";
                let status = StatusCode::BAD_REQUEST;
                return Err(refuse(status, "product_not_available", detail));
            }
            _ => {
                let detail = "Products are session_replay and error_tracking.";
                return Err(invalid("products", detail));
            }
        };
        if is_on && let Some(change) = change.as_object_mut() {
            let field = match name {
                "session_replay" => "session_recording_opt_in",
                _ => "settings",
            };
            change.remove(field);
        }
        let answer = if is_on { "already_enabled" } else { "enabled" };
        results.insert(name.to_owned(), answer.into());
    }
    Ok((change, results.into()))
}

/// A month has 365.25 / 12 days, and no event goes too early.
fn days(months: Option<i64>) -> Result<i64, Refused> {
    let months = months.filter(|months| (1..=LONGEST).contains(months));
    let months = months.ok_or_else(|| {
        invalid(
            "retention_months",
            &format!("Give 1 to {LONGEST} months, or null to keep all events."),
        )
    })?;
    Ok((months * 1461 + 47) / 48)
}

/// Here each project has its own time and no other counts. Without one, events stay for ever.
fn retention(place: &Value, now: DateTime<Utc>) -> Value {
    let days = place["event_retention_days"].as_i64();
    let months = days.map(|days| (days * 48 + 730) / 1461);
    let first = days.map(|days| (now - Duration::days(days)).date_naive());
    let tomorrow = (now + Duration::days(1)).date_naive();
    json!({
        "organization_retention_months": null,
        "default_retention_months": null,
        "default_is_grandfathered": false,
        "retention_months_choices": MONTHS,
        "plan_retention_months": LONGEST,
        "min_retention_months": 1,
        "max_retention_months": LONGEST,
        // Old events go every day here, not once a month.
        "next_monthly_cleanup_on": tomorrow,
        "retention_months": months,
        "project_retention_months": months,
        "retention_days": days,
        "retained_from": first,
        "next_deletion_on": days.map(|_| tomorrow),
        "next_deletion_before": first,
        "scheduled_pass_on": null,
        "first_pass_on": tomorrow,
        "docs_url": "",
    })
}

async fn digest(asked: &Asked, team: &str) -> Answer {
    let days = asked.number("days", 7).clamp(1, 90);
    let compares = asked
        .given("compare")
        .is_none_or(|text| !text.eq_ignore_ascii_case("false"));
    let place = asked.get(&format!("/api/environments/{team}/")).await?;
    let is_filtered = place["settings"]["test_account_filters_default_checked"] == true;
    let path = format!("/api/environments/{team}/query/");
    let ask = async |more: Value| {
        let mut query = json!({
            "dateRange": {"date_from": format!("-{days}dStart"), "date_to": "-1dEnd"},
            "compareFilter": {"compare": compares},
            "filterTestAccounts": is_filtered,
            "properties": [],
        });
        if let (Some(query), Value::Object(more)) = (query.as_object_mut(), more) {
            query.extend(more);
        }
        asked.post(&path, json!({"query": query})).await
    };
    let top = |by: &str| {
        json!({"kind": "WebStatsTableQuery", "breakdownBy": by, "limit": 5,
            "includeHost": by == "Page"})
    };
    let (numbers, pages, sources, goals) = tokio::try_join!(
        ask(json!({"kind": "WebOverviewQuery"})),
        ask(top("Page")),
        ask(top("InitialReferringDomain")),
        ask(json!({"kind": "WebGoalsQuery", "limit": 5})),
    )?;
    let numbers = rows(numbers);
    let number = |key: &str| {
        let found = numbers.iter().find(|one| one["key"] == key);
        let found = found.map(|one| (one["value"].as_f64(), one["previous"].as_f64()));
        let (now, before) = found.unwrap_or_default();
        (now.unwrap_or(0.0), before)
    };
    let metric = |key: &str| {
        let (now, before) = number(key);
        json!({"current": now, "previous": before, "change": change(now, before, key == "bounce rate")})
    };
    let (long, long_before) = number("session duration");
    let table = |answer: Value| {
        let rows = rows(answer).into_iter();
        let rows = rows.map(|row| {
            let people = &row[1];
            let now = people[0].as_f64().unwrap_or(0.0);
            (row[0].clone(), now, change(now, people[1].as_f64(), false))
        });
        rows.take(5).collect::<Vec<_>>()
    };
    let pages = table(pages).into_iter().map(|(page, visitors, change)| {
        let page = page.as_str().unwrap_or_default();
        let (host, path) = page.split_at(page.find('/').unwrap_or(page.len()));
        json!({"host": host, "path": path, "visitors": visitors, "change": change})
    });
    let sources = table(sources).into_iter().map(
        |(name, visitors, change)| json!({"name": name, "visitors": visitors, "change": change}),
    );
    let goals = rows(goals).into_iter().map(|row| {
        let now = row[1][0].as_f64().unwrap_or(0.0);
        json!({"name": row[0], "conversions": row[2][0],
            "change": change(now, row[1][1].as_f64(), false)})
    });
    let has_any = number("views").0 > 0.0 || number("sessions").0 > 0.0;
    let zone = place["timezone"].as_str().unwrap_or("UTC");
    let today = Utc::now().with_timezone(&zone.parse().unwrap_or(chrono_tz::UTC));
    let day = |back: i64| today.date_naive() - Duration::days(back);
    Ok(json!({
        "visitors": metric("visitors"),
        "pageviews": metric("views"),
        "sessions": metric("sessions"),
        "bounce_rate": metric("bounce rate"),
        "avg_session_duration": {"current": duration(long),
            "previous": long_before.map(duration), "change": change(long, long_before, false)},
        "top_pages": pages.collect::<Vec<_>>(),
        "top_sources": sources.collect::<Vec<_>>(),
        "goals": goals.collect::<Vec<_>>(),
        "metadata": {
            "data_status": if has_any { "ok" } else { "no_web_sessions" },
            "date_from": day(days as i64),
            "date_to": day(1),
            "timezone": zone,
            "filter_test_accounts": is_filtered,
            "notes": ["Whole days that ended yesterday, in the time zone of the project."],
        },
        "dashboard_url": format!("/project/{}/web", encoded(team)),
    }))
}

/// `None` without anything before.
fn change(now: f64, before: Option<f64>, more_is_bad: bool) -> Option<Value> {
    let before = before.filter(|before| *before > 0.0)?;
    let percent = ((now - before) / before * 100.0).round() as i64;
    if percent == 0 {
        return None;
    }
    let is_up = percent > 0;
    let (direction, color) = match (is_up, is_up != more_is_bad) {
        (true, true) => ("Up", "#2f7d4f"),
        (true, false) => ("Up", "#a13232"),
        (false, true) => ("Down", "#2f7d4f"),
        (false, false) => ("Down", "#a13232"),
    };
    let text = format!("{direction} {}%", percent.abs());
    Some(
        json!({"percent": percent.abs(), "direction": direction, "color": color,
        "text": text, "long_text": format!("{text} from prior period")}),
    )
}

fn duration(seconds: f64) -> String {
    let seconds = seconds.round().max(0.0) as u64;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, seconds) => format!("{seconds}s"),
        (0, minutes, seconds) => format!("{minutes}m {seconds}s"),
        (hours, minutes, _) => format!("{hours}h {minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_behind_an_insight() {
        let query = json!({"series": [{"kind": "EventsNode", "event": "it's"},
            {"kind": "ActionsNode", "id": 7}, {"kind": "EventsNode", "event": "b"}]});
        let (condition, values) = events_of(&query).unwrap_or_default();
        assert_eq!(
            condition,
            "(event = {e0} OR matchesAction(7) OR event = {e1})"
        );
        assert_eq!(Value::from(values), json!({"e0": "it's", "e1": "b"}));
        for odd in [
            json!({}),
            json!({"series": []}),
            json!({"series": [{"kind": "DataWarehouseNode", "id": "a"}]}),
        ] {
            assert_eq!(events_of(&odd), None, "{odd}");
        }
    }

    #[test]
    fn says_what_is_wrong() {
        let found = |count| Found {
            count,
            top_events: vec!["a".into()],
        };
        let level = |answer: &Value, at: usize| answer["checks"][at]["level"].clone();
        let mut events = Events {
            all: 1000,
            kept: Some(995),
            has_test_filter: true,
            local: found(0),
            bots: found(0),
            repeated: found(99),
        };
        assert_eq!(judged(&events)["status"], "passed");
        events.bots = found(300);
        events.local = found(60);
        let answer = judged(&events);
        assert_eq!(
            (level(&answer, 1), level(&answer, 2)),
            (json!("warning"), json!("problem"))
        );
        assert_eq!(answer["status"], "problem");
        assert_eq!(
            answer["checks"][2]["filter_to_add"]["key"],
            "$virt_traffic_type"
        );
        // An app that only runs so.
        events.local = found(990);
        assert_eq!(level(&judged(&events), 1), "passed");
        events.kept = Some(500);
        assert_eq!(judged(&events)["checks"][0]["removed_by_filter"], 500);
        events.has_test_filter = false;
        assert_eq!(level(&judged(&events), 0), "skipped");
        assert_eq!(judged(&Events::default())["status"], "no_events");
    }

    #[test]
    fn lately() {
        let at = |text: &str| time_of(&json!(text)).unwrap_or_default();
        let entry = json!({"created_at": "2026-01-02T00:00:00Z", "item_id": "5",
            "activity": "updated", "user": {"first_name": "", "email": "a@example.com"},
            "detail": {"name": "flag", "changes": ["name", {"field": "filters"}]}});
        let one = logged("feature_flag", &entry);
        assert_eq!(one["changed_fields"], json!(["name", "filters"]));
        assert_eq!(
            (&one["name"], &one["actor_name"]),
            (&json!("flag"), &json!("a@example.com"))
        );
        let old = json!({"timestamp": "2025-12-01T00:00:00Z"});
        let next = json!({"timestamp": "2026-01-03T00:00:00Z"});
        let (from, to) = (at("2026-01-01T00:00:00Z"), at("2026-01-04T00:00:00Z"));
        let found = newest(vec![one, old, next], from, to, 1);
        assert_eq!(found["results"][0]["timestamp"], "2026-01-03T00:00:00Z");
        assert_eq!(found["has_more"], true);

        let user = json!({"uuid": "u", "first_name": "Kim"});
        let entry = json!({"scope": "Insight", "activity": "created", "user": user});
        let filters = &log_filters(&[entry.clone(), entry])["static_filters"];
        assert_eq!(filters["users"], json!([{"value": "u", "label": "Kim"}]));
        assert_eq!(filters["scopes"], json!([{"value": "Insight"}]));
    }

    #[test]
    fn turns_products_on() {
        let place = json!({"session_recording_opt_in": true, "settings": {}});
        let wanted = json!(["session_replay", "error_tracking"]);
        let (change, results) = enabled(&place, &wanted).unwrap_or_default();
        assert_eq!(
            change,
            json!({"settings": {"autocapture_exceptions_opt_in": true}})
        );
        let was = json!({"session_replay": "already_enabled", "error_tracking": "enabled"});
        assert_eq!(results, was);
        for wrong in [json!([]), json!(["conversations"]), json!(["other"])] {
            assert!(enabled(&place, &wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn months_and_days() {
        for months in MONTHS {
            let days = days(Some(months)).unwrap_or_default();
            assert!(days as f64 >= months as f64 * 30.4375, "{months}");
            let place = json!({"event_retention_days": days});
            assert_eq!(retention(&place, Utc::now())["retention_months"], months);
        }
        assert!(days(Some(LONGEST)).is_ok_and(|days| days <= 36_500));
        assert!(days(Some(0)).is_err() && days(None).is_err());
        assert!(retention(&json!({}), Utc::now())["retention_months"].is_null());
    }

    #[test]
    fn numbers_for_people() {
        assert_eq!(duration(154.4), "2m 34s");
        assert_eq!(
            (duration(5.0), duration(3700.0)),
            ("5s".into(), "1h 1m".into())
        );
        let up = change(112.0, Some(100.0), false).unwrap_or_default();
        assert_eq!(
            (&up["text"], &up["color"]),
            (&json!("Up 12%"), &json!("#2f7d4f"))
        );
        let bad = change(112.0, Some(100.0), true).unwrap_or_default();
        assert_eq!(bad["color"], "#a13232");
        assert_eq!(change(5.0, None, false), None);
        assert_eq!(change(5.0, Some(0.0), false), None);
    }
}
