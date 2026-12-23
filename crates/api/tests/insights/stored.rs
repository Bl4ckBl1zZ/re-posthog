//! Insights as PostHog stores them: moved, saved, opened, calculated, and put on dashboards.
//! `tools/stored-insights` makes the list.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use app_migrate::convert::{NoteKind, Outcome, convert_insight};
use futures::{StreamExt as _, stream};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::events::Needs;
use crate::server::{Browser, Server};

const STORED: &str = include_str!("../../../../fixtures/insights/stored.json");
/// Those that do not work, and what we say about them.
const REFUSED: &str = include_str!("../../../../fixtures/insights/stored-refused.json");

#[derive(Deserialize)]
struct Entry {
    form: String,
    stored: Value,
}

/// Actions and cohorts have other ids here than in the list.
struct Ids {
    action: Value,
    cohort: Value,
}

impl Ids {
    fn put(&self, node: &mut Value) {
        match node {
            Value::Array(items) => items.iter_mut().for_each(|item| self.put(item)),
            Value::Object(map) => {
                let is = |key: &str, value: &str| map.get(key).is_some_and(|v| v == value);
                let is_action = is("kind", "ActionsNode") || is("type", "actions");
                let of_cohort = is("type", "cohort") || is("type", "precalculated-cohort");
                let by_cohort = is("breakdown_type", "cohort");
                if is_action && map.get("id").is_some_and(Value::is_number) {
                    map.insert("id".into(), self.action.clone());
                }
                for (key, applies) in [
                    ("value", of_cohort),
                    ("property", of_cohort),
                    ("breakdown", by_cohort),
                ] {
                    let Some(value) = map.get_mut(key).filter(|_| applies) else {
                        continue;
                    };
                    match value {
                        Value::Array(items) => {
                            items.retain(|item| !item.is_null());
                            let numbers = items.iter_mut().filter(|item| item.is_number());
                            numbers.for_each(|item| *item = self.cohort.clone());
                            items.dedup();
                        }
                        Value::Number(_) => *value = self.cohort.clone(),
                        _ => {}
                    }
                }
                map.values_mut().for_each(|value| self.put(value));
            }
            _ => {}
        }
    }
}

/// If a result has more in it than zeros.
fn has_something(result: &Value) -> bool {
    match result {
        Value::Array(items) => items.iter().any(|item| match item {
            // A row of SQL. The steps of a funnel by a property are lists too, but of objects.
            Value::Array(row) if !row.iter().any(Value::is_object) => row.iter().any(is_something),
            item => has_something(item),
        }),
        // The count of a funnel over time is that of its periods.
        Value::Object(map) if map.contains_key("data") && !map.contains_key("aggregated_value") => {
            is_something(&map["data"])
        }
        Value::Object(map) => map.iter().any(|(key, value)| match key.as_str() {
            // Each has its start and how many there are.
            "bins" => {
                let mut bins = value.as_array().into_iter().flatten();
                bins.any(|bin| is_something(&bin[1]))
            }
            "data" | "count" | "aggregated_value" | "value" => is_something(value),
            "values" | "calendar_heatmap_data" => has_something(value),
            _ => false,
        }),
        _ => false,
    }
}

fn is_something(value: &Value) -> bool {
    match value {
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::Array(items) => items.iter().any(is_something),
        Value::Object(map) => {
            let mut numbers = map.values().filter(|value| value.is_number());
            has_something(value) || numbers.any(is_something)
        }
        Value::String(text) => !text.is_empty(),
        Value::Bool(is) => *is,
        Value::Null => false,
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Fate {
    Works,
    /// With a message that says why.
    Refused,
    Broken,
}

/// Without the list of all tables at the end, which grows.
fn without_tables(message: &str) -> &str {
    let end = message.find(" There are `events`, ");
    &message[..end.unwrap_or(message.len())]
}

struct Case {
    id: String,
    fate: Fate,
    outcome: Outcome,
    message: String,
    /// What the converter could not carry, and what it did not keep.
    lost: Vec<String>,
    /// It has a result, but there is nothing in it.
    is_empty: bool,
}

struct Project<'a> {
    browser: &'a Browser,
    insights: String,
    ids: Ids,
    /// With a date range and a filter that lets events pass.
    dashboard: i64,
    /// With a filter that lets nothing pass.
    empty: i64,
}

impl Project<'_> {
    async fn check(&self, id: String, entry: Entry) -> Case {
        let mut stored = entry.stored;
        self.ids.put(&mut stored);
        let conversion = match entry.form.as_str() {
            "query" => convert_insight(Some(&stored), None),
            _ => convert_insight(None, Some(&stored)),
        };
        let outcome = conversion.outcome;
        let lossy = conversion
            .notes
            .iter()
            .filter(|note| note.kind == NoteKind::Lossy);
        let lost = conversion.lost.iter().map(|note| ("lost", note));
        let lost = lost.chain(lossy.map(|note| ("lossy", note)));
        let lost = lost
            .map(|(what, note)| format!("{what} {}: {}", note.path, note.message))
            .collect();
        let notes: Vec<_> = conversion
            .notes
            .iter()
            .map(|note| format!("{}: {}", note.path, note.message))
            .collect();
        let (fate, message, is_empty) = if outcome == Outcome::Failed {
            (
                Fate::Refused,
                format!("not converted: {}", notes.join("; ")),
                false,
            )
        } else {
            self.use_it(&conversion.value).await
        };
        Case {
            id,
            fate,
            outcome,
            message,
            lost,
            is_empty,
        }
    }

    async fn use_it(&self, query: &Value) -> (Fate, String, bool) {
        let broken = |message: String| (Fate::Broken, message, false);
        let body =
            json!({"name": "Moved", "query": query, "dashboards": [self.dashboard, self.empty]});
        let (status, made) = self.browser.send("POST", &self.insights, body).await;
        if status != 201 {
            return broken(format!("not saved: {status} {made}"));
        }
        let one = format!("{}{}/", self.insights, made["short_id"].as_str().unwrap());
        let (_, opened) = self.browser.send("GET", &one, Value::Null).await;
        if &opened["query"] != query {
            return broken("saved as another query".into());
        }
        let mut found = Vec::new();
        for (place, more) in [
            ("alone", String::new()),
            (
                "on a dashboard",
                format!("&from_dashboard={}", self.dashboard),
            ),
            ("with a filter", format!("&from_dashboard={}", self.empty)),
        ] {
            let path = format!("{one}?refresh=force_blocking{more}");
            let (status, answer) = self.browser.send("GET", &path, Value::Null).await;
            let error = &answer["query_error"];
            if status != 200 || error["code"] == "unavailable" {
                return broken(format!("{place}: {status} {} {error}", answer["detail"]));
            }
            if !error.is_null() {
                let detail = error["detail"].as_str().unwrap_or_default();
                return match place {
                    "alone" if !detail.is_empty() => (Fate::Refused, detail.into(), false),
                    _ => broken(format!("{place}: {error}")),
                };
            }
            if answer["result"].is_null() {
                return broken(format!("{place}: no result"));
            }
            found.push(has_something(&answer["result"]));
        }
        let text = query.to_string();
        // SQL uses the filters of a dashboard only where it says so.
        let takes_filters = !text.contains("HogQLQuery") || text.contains("{filters}");
        if takes_filters && !text.contains("formula") && found[2] {
            return broken("the filter of the dashboard has no effect".into());
        }
        (Fate::Works, String::new(), !found[0])
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stored_insights_survive() {
    let mut list: BTreeMap<String, Entry> = serde_json::from_str(STORED).unwrap();
    if let Ok(part) = std::env::var("STORED_INSIGHTS_ONLY") {
        list.retain(|id, _| part.split(',').any(|part| id.starts_with(part)));
    }
    let is_whole = std::env::var_os("STORED_INSIGHTS_ONLY").is_none();
    let server = Server::start().await;
    let Server {
        browser,
        project,
        person,
        ..
    } = &server;
    let team = project["id"].as_i64().unwrap();
    let api = format!("/api/projects/{team}");
    let make = async |what: &str, body: Value| {
        let (status, made) = browser.send("POST", &format!("{api}/{what}"), body).await;
        assert_eq!(status, 201, "{made}");
        made["id"].clone()
    };
    let action = json!({"name": "An action", "steps": [{"event": "$pageview"}]});
    let members = json!({"properties": {"type": "OR", "values": [{"type": "OR", "values": [
        {"type": "person", "key": "email", "value": "example.com", "operator": "icontains"}]}]}});
    let dashboard = |browser: &str| {
        let filter =
            json!({"type": "event", "key": "$browser", "value": [browser], "operator": "exact"});
        json!({"name": browser, "filters": {"date_from": "-7d", "properties": [filter]}})
    };

    let needs: BTreeSet<Needs> = list
        .values()
        .map(|entry| Needs::of(&entry.stored))
        .collect();
    let mut group = needs
        .iter()
        .fold(json!({"name": "Acme"}), |mut group, needs| {
            group.as_object_mut().unwrap().extend(needs.group());
            group
        });
    group["plan"] = "pro".into();
    let mut events = vec![json!({"event": "$groupidentify", "distinct_id": person,
        "properties": {"$group_type": "organization", "$group_key": "acme", "$group_set": group}})];
    for (number, needs) in needs.iter().enumerate() {
        events.extend(needs.events(&format!("{person}-{number}")));
    }
    let token = &project["api_token"];
    for part in events.chunks(1000) {
        let batch = json!({"api_key": token, "historical_migration": true, "batch": part});
        assert_eq!(browser.send("POST", "/batch/", batch).await.0, 200);
    }
    // The cohort is calculated once, so wait until no more persons arrive either.
    let count =
        "SELECT count(), uniqIf(person_id, person.properties.email IS NOT NULL) FROM events";
    let count =
        json!({"query": {"kind": "HogQLQuery", "query": count}, "refresh": "force_blocking"});
    let mut last = Value::Null;
    let mut same = 0;
    for _ in 0..600 {
        let path = format!("/api/environments/{team}/query/");
        let now = browser.send("POST", &path, count.clone()).await.1["results"][0].take();
        same = if now == last { same + 1 } else { 0 };
        last = now;
        if last[0] == events.len() && last[1] != 0 && same >= 15 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(
        last[0] == events.len() && same >= 15,
        "{last} of {}",
        events.len()
    );

    let project = Project {
        browser,
        insights: format!("{api}/insights/"),
        ids: Ids {
            action: make("actions", action).await,
            cohort: make("cohorts", json!({"name": "Members", "filters": members})).await,
        },
        dashboard: make("dashboards/", dashboard("Firefox"))
            .await
            .as_i64()
            .unwrap(),
        empty: make("dashboards/", dashboard("Nobody"))
            .await
            .as_i64()
            .unwrap(),
    };
    let one = format!("{api}/cohorts/{}", project.ids.cohort);
    for _ in 0..300 {
        let cohort = browser.send("GET", &one, Value::Null).await.1;
        if cohort["is_calculating"] == false && cohort["count"].as_u64() > Some(0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let cases = list.into_iter().map(|(id, entry)| project.check(id, entry));
    let cases: Vec<Case> = stream::iter(cases).buffer_unordered(8).collect().await;
    server.stop().await;

    let mut lines: Vec<_> = cases
        .iter()
        .map(|case| {
            let empty = if case.is_empty { "empty" } else { "" };
            format!(
                "{:?}\t{:?}\t{empty}\t{}\t{}\t{}",
                case.fate,
                case.outcome,
                case.id,
                case.message,
                case.lost.join("; ")
            )
        })
        .collect();
    lines.sort();
    if let Some(path) = std::env::var_os("STORED_INSIGHTS_REPORT") {
        std::fs::write(path, lines.join("\n")).unwrap();
    }
    let number = |fate| cases.iter().filter(|case| case.fate == fate).count();
    println!(
        "{} insights: {} work, {} are refused, {} are broken",
        cases.len(),
        number(Fate::Works),
        number(Fate::Refused),
        number(Fate::Broken)
    );
    let known: BTreeMap<String, String> = serde_json::from_str(REFUSED).unwrap();
    let changed: Vec<_> = cases
        .iter()
        .filter(|case| match case.fate {
            Fate::Works => known.contains_key(&case.id),
            Fate::Refused => {
                known.get(&case.id).map(String::as_str) != Some(without_tables(&case.message))
            }
            Fate::Broken => true,
        })
        .map(|case| format!("{} {:?}: {}", case.id, case.fate, case.message))
        .collect();
    assert!(
        changed.is_empty(),
        "{} (whole list: {is_whole})\n{}",
        changed.len(),
        changed.join("\n")
    );
}
