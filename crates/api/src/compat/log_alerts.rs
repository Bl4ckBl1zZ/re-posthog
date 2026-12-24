//! Alerts on logs. Here such an alert is one on an insight that counts logs: its filters and
//! limits stand in `config.logs`, as `web/src/features/logs/log-alerts.ts` writes them, so both
//! change the same alerts. Whoever makes one needs the rights for alerts and for insights.

use axum::http::Method;
use axum::http::StatusCode;
use serde_json::{Map, Value, json};

use super::{Answer, Asked, invalid, not_found, only, page, part, refuse, rows};

type Refused = Box<axum::response::Response>;

/// What a caller can set, in PostHog's words.
const FIELDS: [&str; 12] = [
    "name",
    "enabled",
    "filters",
    "threshold_count",
    "threshold_operator",
    "window_minutes",
    "evaluation_periods",
    "datapoints_to_alarm",
    "cooldown_minutes",
    "schedule_restriction",
    "snooze_until",
    "send_resolved",
];

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    List,
    Create,
    Simulate,
    Get(String),
    Change(String),
    Delete(String),
    Events(String),
    Send(String),
    Stop(String),
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    let ["logs", "alerts", rest @ ..] = rest else {
        return None;
    };
    Some(match (method.as_str(), rest) {
        ("GET", []) => Plan::List,
        ("POST", []) => Plan::Create,
        ("POST", ["simulate"]) => Plan::Simulate,
        ("GET", [id]) => Plan::Get((*id).into()),
        ("PATCH" | "PUT", [id]) => Plan::Change((*id).into()),
        ("DELETE", [id]) => Plan::Delete((*id).into()),
        ("GET", [id, "events"]) => Plan::Events((*id).into()),
        ("POST", [id, "destinations"]) => Plan::Send((*id).into()),
        ("POST", [id, "destinations", "delete"]) => Plan::Stop((*id).into()),
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let base = format!("/api/projects/{team}");
    let all = format!("{base}/alerts/");
    let one = |id: &str| format!("{all}{id}/");
    match plan {
        Plan::List => {
            let mut list = asked.all(&all).await?;
            if let Some(by) = asked.given("created_by") {
                list.retain(|one| {
                    one["created_by"]["uuid"] == *by || one["created_by"]["id"] == *by
                });
            }
            Ok(part(
                list.iter().filter_map(shown).collect(),
                asked.number("offset", 0),
                asked.number("limit", 100),
            ))
        }
        Plan::Get(id) => {
            let (_, mut alert) = find(asked, &one(&id)).await?;
            let places = asked.get(&format!("{}destinations/", one(&id))).await?;
            let mut kinds: Vec<_> = rows(places).iter().map(|one| one["type"].clone()).collect();
            kinds.dedup();
            alert["destination_types"] = kinds.into();
            Ok(alert)
        }
        Plan::Create => {
            let wanted = Wanted::new(&json!({}), &asked.body)?;
            let query = count(asked, &base, &wanted).await?;
            let insight = json!({"name": wanted.name, "query": query,
                "description": "Made for an alert on logs."});
            let insight = asked.post(&format!("{base}/insights/"), insight).await?;
            let mut alert = wanted.alert(&insight["id"], &json!({}));
            alert["subscribed_users"] = json!([]);
            match asked.post(&all, alert).await {
                Ok(alert) => shown(&alert).ok_or_else(not_found),
                Err(why) => {
                    drop_insight(asked, &base, &insight["short_id"]).await;
                    Err(why)
                }
            }
        }
        Plan::Change(id) => {
            let (alert, old) = find(asked, &one(&id)).await?;
            let wanted = Wanted::new(&old, &asked.body)?;
            // First the query, as the limits are for what it counts.
            let query = count(asked, &base, &wanted).await?;
            let insight = alert["insight"]["short_id"].as_str().unwrap_or_default();
            let insight = format!("{base}/insights/{insight}/");
            asked.patch(&insight, json!({"query": query})).await?;
            let change = wanted.alert(&alert["insight"]["id"], &alert["config"]);
            let alert = asked.patch(&one(&id), change).await?;
            shown(&alert).ok_or_else(not_found)
        }
        Plan::Delete(id) => {
            let (alert, mut old) = find(asked, &one(&id)).await?;
            asked.ask(Method::DELETE, &one(&id), None).await?;
            drop_insight(asked, &base, &alert["insight"]["short_id"]).await;
            old["deleted"] = true.into();
            Ok(old)
        }
        Plan::Events(id) => {
            find(asked, &one(&id)).await?;
            let (limit, offset) = (
                asked.number("limit", 100).clamp(1, 499),
                asked.number("offset", 0),
            );
            // One more, which says how it was before the oldest of them.
            let path = format!(
                "{}?checks_limit={}&checks_offset={offset}",
                one(&id),
                limit + 1
            );
            let alert = asked.get(&path).await?;
            let checks = alert["checks"].as_array().cloned().unwrap_or_default();
            let mut events = page(events(&checks, counts_logs(&alert)));
            if let Some(events) = events["results"].as_array_mut() {
                events.truncate(limit);
            }
            events["count"] = alert["checks_total"].clone();
            Ok(events)
        }
        Plan::Send(id) => {
            find(asked, &one(&id)).await?;
            let kind = asked.body["type"].as_str().unwrap_or("webhook");
            let detail = match kind {
                "pagerduty" => "This server does not send to PagerDuty.",
                "slack" if asked.body["webhook_url"].is_null() => {
                    "Slack is reached by an incoming webhook here: send its address as webhook_url."
                }
                _ => {
                    let place = json!({"type": kind, "webhook_url": asked.body["webhook_url"]});
                    return asked
                        .post(&format!("{}destinations/", one(&id)), place)
                        .await;
                }
            };
            Err(refuse(StatusCode::BAD_REQUEST, "invalid_input", detail))
        }
        Plan::Stop(id) => {
            find(asked, &one(&id)).await?;
            let mut ids = asked.body["destination_ids"].clone();
            if ids.as_array().is_none_or(Vec::is_empty) {
                ids = asked.body["hog_function_ids"].clone();
            }
            let path = format!("{}destinations/delete/", one(&id));
            asked.post(&path, json!({"destination_ids": ids})).await
        }
        Plan::Simulate => {
            let wanted = Wanted::new(&json!({}), &asked.body)?;
            let mut query = wanted.query();
            let from = asked.body["date_from"].as_str().unwrap_or("-24h");
            query["dateRange"] = json!({"date_from": from});
            if let Some(every) = asked.body["check_interval_minutes"].as_u64() {
                query["everyMinutes"] = every.into();
            }
            let path = format!("{base}/logs/simulate_alert");
            let answer = asked.post(&path, json!({"query": query})).await?;
            Ok(simulated(&answer, &wanted))
        }
    }
}

/// The alert as it is, and in PostHog's form. Others are not alerts on logs, so here they do
/// not exist.
async fn find(asked: &Asked, path: &str) -> Result<(Value, Value), Refused> {
    let alert = asked.get(path).await?;
    let shown = shown(&alert).ok_or_else(not_found)?;
    Ok((alert, shown))
}

/// The insight that was only made for an alert. If it stays, it does no harm.
async fn drop_insight(asked: &Asked, base: &str, id: &Value) {
    if let Some(id) = id.as_str() {
        let path = format!("{base}/insights/{id}/");
        let _ = asked.patch(&path, json!({"deleted": true})).await;
    }
}

/// The query that counts the logs, or the bad checks.
async fn count(asked: &Asked, base: &str, wanted: &Wanted) -> Answer {
    let path = format!("{base}/logs/alert_query");
    let sql = asked.post(&path, json!({"query": wanted.query()})).await?;
    Ok(json!({"kind": "DataVisualizationNode",
        "source": {"kind": "HogQLQuery", "query": sql["query"]}}))
}

/// An alert as somebody wants it.
struct Wanted {
    name: String,
    /// In our form.
    filter: Map<String, Value>,
    is_above: bool,
    threshold: u64,
    window: u64,
    periods: u64,
    datapoints: u64,
    cooldown: u64,
    tells_end: bool,
    /// Those that go on as they were sent.
    same: Map<String, Value>,
}

impl Wanted {
    /// `old` has what the body does not say.
    fn new(old: &Value, body: &Value) -> Result<Self, Refused> {
        let mut all = only(old, &FIELDS);
        all.extend(only(body, &FIELDS));
        let all = Value::Object(all);
        let number = |name: &str, usual: u64, most: u64| match &all[name] {
            Value::Null => Ok(usual),
            value => value
                .as_u64()
                .filter(|number| *number <= most)
                .ok_or_else(|| {
                    invalid(
                        name,
                        &format!("This must be a whole number from 0 to {most}."),
                    )
                }),
        };
        let (periods, datapoints) = (
            number("evaluation_periods", 1, 10)?.max(1),
            number("datapoints_to_alarm", 1, 10)?.max(1),
        );
        if datapoints > periods {
            let detail = "There cannot be more bad checks than checks.";
            return Err(invalid("datapoints_to_alarm", detail));
        }
        let name = all["name"].as_str().map(str::trim);
        let name = name.filter(|name| !name.is_empty());
        let mut same = only(body, &["enabled"]);
        if let Some(until) = body.get("snooze_until") {
            same.insert("snoozed_until".into(), until.clone());
        }
        if let Some(quiet) = body.get("schedule_restriction") {
            same.insert("schedule_restriction".into(), quiet.clone());
        }
        Ok(Self {
            name: name.unwrap_or("Untitled alert").to_owned(),
            filter: ours(&all["filters"])?,
            is_above: all["threshold_operator"] != "below",
            threshold: number("threshold_count", 100, 1_000_000_000_000)?,
            window: number("window_minutes", 5, 1440)?.max(1),
            periods,
            datapoints,
            cooldown: number("cooldown_minutes", 0, 100_000)?,
            tells_end: all["send_resolved"] != false,
            same,
        })
    }

    /// Short windows are checked as often as the server can.
    fn every(&self) -> u64 {
        if self.window < 15 { 2 } else { 15 }
    }

    fn operator(&self) -> &'static str {
        if self.is_above { "above" } else { "below" }
    }

    fn trigger(&self) -> Value {
        json!({"operator": self.operator(), "threshold": self.threshold,
            "windowMinutes": self.window, "datapoints": self.datapoints,
            "periods": self.periods, "everyMinutes": self.every()})
    }

    /// The filter and the limits in one object, as our endpoints take them.
    fn query(&self) -> Value {
        let mut query = self.trigger();
        if let Some(query) = query.as_object_mut() {
            query.extend(self.filter.clone());
        }
        query
    }

    /// For our alerts. `config`: the old one, which can have more.
    fn alert(&self, insight: &Value, config: &Value) -> Value {
        let bounds = match (self.periods > 1, self.is_above) {
            // Then the query counts the bad checks.
            (true, _) => json!({"lower": null, "upper": self.datapoints - 1}),
            (_, true) => json!({"lower": null, "upper": self.threshold}),
            (_, false) => json!({"lower": self.threshold, "upper": null}),
        };
        let mut config = config.as_object().cloned().unwrap_or_default();
        let logs = json!({"filter": self.filter, "trigger": self.trigger()});
        for (name, value) in [
            ("type", json!("HogQLAlertConfig")),
            ("once", json!(true)),
            ("cooldown_minutes", json!(self.cooldown)),
            ("notify_on_end", json!(self.tells_end)),
            ("logs", logs),
        ] {
            config.insert(name.into(), value);
        }
        let mut alert = json!({
            "insight": insight,
            "name": self.name,
            "condition": {"type": "absolute_value"},
            "threshold": {"configuration": {"type": "absolute", "bounds": bounds}},
            "config": config,
            "calculation_interval": if self.every() == 2 { "real_time" } else { "every_15_minutes" },
        });
        if let Some(alert) = alert.as_object_mut() {
            alert.extend(self.same.clone());
        }
        alert
    }
}

/// Filters of the page for logs. Ours is a list that all must fit.
fn ours(filters: &Value) -> Result<Map<String, Value>, Refused> {
    let mut out = only(filters, &["severityLevels", "serviceNames", "searchTerm"]);
    out.retain(|_, value| !value.is_null() && *value != json!([]) && *value != "");
    let mut list = vec![];
    flat(&filters["filterGroup"], &mut list)?;
    if !list.is_empty() {
        out.insert("filterGroup".into(), list.into());
    }
    if out.is_empty() {
        let detail = "Give at least one of severityLevels, serviceNames and filterGroup.";
        return Err(invalid("filters", detail));
    }
    Ok(out)
}

fn flat(group: &Value, list: &mut Vec<Value>) -> Result<(), Refused> {
    let values = match group {
        Value::Null => return Ok(()),
        Value::Array(values) => values,
        Value::Object(fields) => match fields.get("values") {
            Some(Value::Array(values)) => {
                if fields.get("type") == Some(&json!("OR")) && values.len() > 1 {
                    let detail = "An alert takes filters that must all fit, and no OR.";
                    return Err(invalid("filters", detail));
                }
                values
            }
            _ if fields.contains_key("key") => {
                list.push(group.clone());
                return Ok(());
            }
            _ => return Ok(()),
        },
        _ => return Err(invalid("filters", "filterGroup is not a group of filters.")),
    };
    values.iter().try_for_each(|value| flat(value, list))
}

/// Whether the value of a check is a number of logs, and not of bad checks.
fn counts_logs(alert: &Value) -> bool {
    let periods = alert["config"]["logs"]["trigger"]["periods"].as_u64();
    periods.unwrap_or(1) < 2
}

fn state(state: &Value) -> String {
    let state = state.as_str().unwrap_or("Not firing");
    state.to_lowercase().replace(' ', "_")
}

/// In PostHog's form. `None` for an alert on something else.
fn shown(alert: &Value) -> Option<Value> {
    let config = &alert["config"];
    let (filter, trigger) = (&config["logs"]["filter"], &config["logs"]["trigger"]);
    if !filter.is_object() || !trigger.is_object() {
        return None;
    }
    let mut filters = only(filter, &["severityLevels", "serviceNames", "searchTerm"]);
    if let Some(list) = filter["filterGroup"].as_array() {
        let inner = json!({"type": "AND", "values": list});
        let group = json!({"type": "AND", "values": [inner]});
        filters.insert("filterGroup".into(), group);
    }
    let mut out = only(
        alert,
        &[
            "id",
            "name",
            "enabled",
            "schedule_restriction",
            "next_check_at",
            "last_notified_at",
            "last_checked_at",
            "created_at",
            "created_by",
            "destination_count",
        ],
    );
    let last = alert["checks"].as_array().and_then(|checks| checks.first());
    let more = json!({
        "filters": filters,
        "threshold_count": trigger["threshold"],
        "threshold_operator": trigger["operator"],
        "window_minutes": trigger["windowMinutes"],
        "check_interval_minutes": trigger["everyMinutes"],
        "evaluation_periods": trigger["periods"],
        "datapoints_to_alarm": trigger["datapoints"],
        "cooldown_minutes": config["cooldown_minutes"].as_u64().unwrap_or(0),
        "send_resolved": config["notify_on_end"] == true,
        "snooze_until": alert["snoozed_until"],
        "state": state(&alert["state"]),
        "last_error_message": last.and_then(|check| check["error"]["message"].as_str()),
    });
    if let Value::Object(more) = more {
        out.extend(more);
    }
    Some(out.into())
}

/// Checks, the latest first, each with the state before it.
fn events(checks: &[Value], counts_logs: bool) -> Vec<Value> {
    let events = checks.iter().enumerate().map(|(index, check)| {
        let before = checks.get(index + 1).map(|check| state(&check["state"]));
        let after = state(&check["state"]);
        json!({
            "id": check["id"],
            "created_at": check["created_at"],
            "kind": "check",
            "state_before": before.unwrap_or_else(|| "not_firing".into()),
            "threshold_breached": after == "firing",
            "state_after": after,
            "result_count": if counts_logs { check["calculated_value"].clone() } else { Value::Null },
            "error_message": check["error"]["message"].as_str(),
            "query_duration_ms": null,
        })
    });
    events.collect()
}

fn simulated(answer: &Value, wanted: &Wanted) -> Value {
    let mut was_firing = false;
    let points = answer["points"].as_array().into_iter().flatten();
    let buckets = points.map(|point| {
        let count = point["count"].as_u64().unwrap_or(0);
        let is_bad = match wanted.is_above {
            true => count > wanted.threshold,
            false => count < wanted.threshold,
        };
        let is_firing = point["firing"] == true;
        let (notification, reason) = match (was_firing, is_firing) {
            (false, true) => ("fire", "Enough of the last checks were bad."),
            (true, false) => ("resolve", "A check was good again."),
            (true, true) => ("none", "It still fires."),
            _ if is_bad => ("none", "This check was bad, but too few of the last ones."),
            _ => ("none", "The check was good."),
        };
        was_firing = is_firing;
        json!({
            "timestamp": point["time"],
            "count": count,
            "threshold_breached": is_bad,
            "state": if is_firing { "firing" } else { "not_firing" },
            "notification": notification,
            "reason": reason,
        })
    });
    let buckets: Vec<_> = buckets.collect();
    json!({
        "total_buckets": buckets.len(),
        "buckets": buckets,
        "fire_count": answer["fire_count"],
        "resolve_count": answer["resolve_count"],
        "threshold_count": wanted.threshold,
        "threshold_operator": wanted.operator(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(old: &Value, body: Value) -> Wanted {
        Wanted::new(old, &body).unwrap_or_else(|_| panic!("refused"))
    }

    #[test]
    fn goes_there_and_back() {
        let leaf =
            json!({"key": "user", "type": "log_attribute", "operator": "exact", "value": "a"});
        let group = json!({"type": "AND", "values": [{"type": "AND", "values": [leaf]}]});
        let body = json!({
            "name": " Payments ",
            "filters": {"severityLevels": ["error"], "serviceNames": [], "filterGroup": group},
            "threshold_count": 7, "window_minutes": 15, "evaluation_periods": 3,
            "datapoints_to_alarm": 2, "snooze_until": null,
        });
        let made = wanted(&json!({}), body);
        assert_eq!(made.query()["filterGroup"], json!([leaf]));
        assert!(made.query()["serviceNames"].is_null());
        let mut alert = made.alert(&json!(5), &json!({}));
        assert_eq!(alert["name"], "Payments");
        assert_eq!(alert["calculation_interval"], "every_15_minutes");
        // Two of three bad checks are more than one.
        assert_eq!(alert["threshold"]["configuration"]["bounds"]["upper"], 1);
        assert!(alert["snoozed_until"].is_null() && alert.get("snoozed_until").is_some());
        alert["state"] = "Not firing".into();
        let shown = shown(&alert).unwrap_or_default();
        assert_eq!(shown["state"], "not_firing");
        assert_eq!(shown["threshold_count"], 7);
        assert_eq!(shown["filters"]["filterGroup"], group);

        // A change keeps the rest.
        let changed = wanted(
            &shown,
            json!({"threshold_operator": "below", "evaluation_periods": 1,
            "datapoints_to_alarm": 1}),
        );
        let changed = changed.alert(&json!(5), &json!({"mine": 1}));
        let bounds = &changed["threshold"]["configuration"]["bounds"];
        assert_eq!(*bounds, json!({"lower": 7, "upper": null}));
        assert_eq!(changed["config"]["mine"], 1);
        assert_eq!(
            changed["config"]["logs"]["filter"]["filterGroup"],
            json!([leaf])
        );
        assert!(changed.get("enabled").is_none());
    }

    #[test]
    fn refuses_what_it_cannot_do() {
        let filters = json!({"severityLevels": ["error"]});
        for body in [
            json!({}),
            json!({"filters": filters, "threshold_count": -1}),
            json!({"filters": filters, "window_minutes": 9999}),
            json!({"filters": filters, "datapoints_to_alarm": 2}),
            json!({"filters": {"filterGroup": {"type": "OR", "values": [{"key": "a"}, {"key": "b"}]}}}),
        ] {
            assert!(Wanted::new(&json!({}), &body).is_err(), "{body}");
        }
        assert_eq!(
            shown(&json!({"config": {"type": "TrendsAlertConfig"}})),
            None
        );
    }

    #[test]
    fn tells_what_happened() {
        let checks = [
            json!({"id": "c", "state": "Firing", "calculated_value": 9.0}),
            json!({"id": "b", "state": "Errored", "error": {"message": "Too much."}}),
            json!({"id": "a", "state": "Not firing"}),
        ];
        let events = events(&checks, true);
        assert_eq!(events[0]["state_before"], "errored");
        assert_eq!(
            (&events[0]["threshold_breached"], &events[0]["result_count"]),
            (&json!(true), &json!(9.0))
        );
        assert_eq!(events[1]["error_message"], "Too much.");

        let points = json!({"points": [{"count": 1, "firing": false}, {"count": 9, "firing": true},
            {"count": 1, "firing": false}], "fire_count": 1, "resolve_count": 1});
        let made = wanted(
            &json!({}),
            json!({"filters": {"serviceNames": ["a"]},
            "threshold_count": 5}),
        );
        let answer = simulated(&points, &made);
        let told = answer["buckets"].as_array().into_iter().flatten();
        let told: Vec<_> = told.map(|one| one["notification"].clone()).collect();
        assert_eq!(told, ["none", "fire", "resolve"]);
    }
}
