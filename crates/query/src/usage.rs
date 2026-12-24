//! Counts which events the queries name, for the pages of these events.
//!
//! It is only a hint for people: whatever goes wrong here costs a count, and never a query.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::ids::ProjectId;
use serde_json::Value;

use crate::actions;
use crate::hogql::Action;

/// Events that are counted between two times of writing.
const EVENTS: usize = 10_000;
/// Events of one query.
const NAMES: usize = 100;
/// Then a slow Postgres is left alone.
const PATIENCE: Duration = Duration::from_secs(5);
/// These show rows and calculate nothing. The page of an event has such a list itself,
/// and to look at the page must not count.
const LISTS: [&str; 3] = ["EventsQuery", "SessionsQuery", "InsightSqlQuery"];

#[derive(Default)]
pub(crate) struct Usage(Mutex<HashMap<(ProjectId, String), i64>>);

impl Usage {
    fn counts(&self) -> MutexGuard<'_, HashMap<(ProjectId, String), i64>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a query that ran.
    pub(crate) fn add(&self, project: ProjectId, node: &Value, actions: &[Action]) {
        let names = events_of(node, actions);
        let mut counts = self.counts();
        for name in names {
            let key = (project, name);
            if let Some(count) = counts.get_mut(&key) {
                *count += 1;
            } else if counts.len() < EVENTS {
                counts.insert(key, 1);
            }
        }
    }

    /// Adds the counts to those of today. If that fails, they are lost.
    pub(crate) async fn save(&self, postgres: &sqlx::PgPool) {
        let counts = std::mem::take(&mut *self.counts());
        if counts.is_empty() {
            return;
        }
        let (mut projects, mut events, mut numbers) = (vec![], vec![], vec![]);
        for ((project, event), number) in counts {
            projects.push(project.0);
            events.push(event);
            numbers.push(number);
        }
        // Names that are no event of the project are left out here. Always in the same order,
        // so that two servers do not wait for each other.
        let write = sqlx::query(
            "WITH used AS (
                 SELECT d.id, u.queries FROM unnest($1::bigint[], $2::text[], $3::bigint[])
                     AS u (project, event, queries)
                 JOIN event_definitions d ON d.project_id = u.project AND d.name = u.event
             ), old AS (
                 DELETE FROM event_queries q USING used
                 WHERE q.event_definition_id = used.id AND q.day <= current_date - 30
             )
             INSERT INTO event_queries AS q (event_definition_id, day, queries)
             SELECT id, current_date, queries FROM used ORDER BY id
             ON CONFLICT (event_definition_id, day)
                 DO UPDATE SET queries = q.queries + excluded.queries",
        )
        .bind(projects)
        .bind(events)
        .bind(numbers)
        .execute(postgres);
        match tokio::time::timeout(PATIENCE, write).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::warn!(%error, "the use of events was not counted"),
            Err(_) => tracing::warn!("the use of events was not counted in time"),
        }
    }
}

/// The names of events in a query, also those behind its actions.
fn events_of(node: &Value, actions: &[Action]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    if !LISTS.iter().any(|kind| node["kind"] == *kind) {
        collect(node, actions, &mut names);
    }
    names
}

fn add(name: &str, names: &mut BTreeSet<String>) {
    // Ingestion has no longer ones, and Postgres cannot store a zero.
    let fits = !name.is_empty() && name.len() <= 800 && !name.contains('\0');
    if fits && names.len() < NAMES {
        names.insert(name.to_owned());
    }
}

fn collect(value: &Value, all: &[Action], names: &mut BTreeSet<String>) {
    let map = match value {
        Value::Array(list) => return list.iter().for_each(|one| collect(one, all, names)),
        Value::Object(map) => map,
        _ => return,
    };
    let text = |key: &str| map.get(key).and_then(Value::as_str);
    let (kind, of_type) = (text("kind"), text("type"));
    if kind == Some("HogQLQuery") {
        return in_sql(text("query").unwrap_or_default(), names);
    }
    if let Some(event) = text("event") {
        add(event, names);
    }
    // Retention and old filters.
    if of_type == Some("events")
        && let Some(event) = text("id")
    {
        add(event, names);
    }
    if kind == Some("ActionsNode") || of_type == Some("actions") {
        let id = map.get("id");
        let id = id.and_then(|id| id.as_i64().or_else(|| id.as_str()?.parse().ok()));
        if let Some(action) = all.iter().find(|action| Some(action.id) == id) {
            for step in actions::read(action).as_array().into_iter().flatten() {
                add(step["event"].as_str().unwrap_or_default(), names);
            }
        }
    }
    // Paths.
    if let Some(Value::Array(events)) = map.get("includeEventTypes") {
        for event in events {
            add(event.as_str().unwrap_or_default(), names);
        }
    }
    map.values().for_each(|one| collect(one, all, names));
}

/// Finds `event = 'a'` and `event IN ('a', 'b')` in the text, which is enough for a count.
/// Names with a quote in them are not found.
fn in_sql(sql: &str, names: &mut BTreeSet<String>) {
    for (at, word) in sql.match_indices("event") {
        let before = &sql[..at];
        let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '\'');
        if before.ends_with(is_part) || before.ends_with("properties.") {
            continue;
        }
        let rest = sql[at + word.len()..].trim_start_matches(['`', '"']);
        let rest = rest.trim_start();
        if let Some(rest) = rest.strip_prefix('=') {
            let rest = rest.strip_prefix('=').unwrap_or(rest);
            if let Some((name, _)) = quoted(rest) {
                add(name, names);
            }
            continue;
        }
        let is_in = rest
            .get(..2)
            .is_some_and(|word| word.eq_ignore_ascii_case("in"));
        let list = is_in.then(|| rest[2..].trim_start().strip_prefix(['(', '[']));
        let Some(mut rest) = list.flatten() else {
            continue;
        };
        for _ in 0..NAMES {
            let Some((name, after)) = quoted(rest) else {
                break;
            };
            add(name, names);
            let Some(next) = after.trim_start().strip_prefix(',') else {
                break;
            };
            rest = next;
        }
    }
}

/// The text in quotes that comes next, and what stands after it.
fn quoted(text: &str) -> Option<(&str, &str)> {
    text.trim_start().strip_prefix('\'')?.split_once('\'')
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn names(node: Value) -> Vec<String> {
        let steps =
            r#"[{"event": "buy", "properties": [{"type": "actions", "id": 7}]}, {"event": null}]"#;
        let action = Action {
            id: 7,
            name: "Bought".into(),
            steps: steps.into(),
            pinned_at: None,
        };
        events_of(&node, &[action]).into_iter().collect()
    }

    #[test]
    fn finds_the_events_of_insights() {
        let series = json!([
            {"kind": "EventsNode", "event": "$pageview", "properties": [{"key": "plan", "value": "team"}]},
            {"kind": "EventsNode", "event": null},
            {"kind": "GroupNode", "nodes": [{"kind": "EventsNode", "event": "signed up"}]},
            {"kind": "ActionsNode", "id": 7},
            {"kind": "ActionsNode", "id": 8},
        ]);
        let trends = json!({"kind": "TrendsQuery", "series": series});
        assert_eq!(names(trends.clone()), ["$pageview", "buy", "signed up"]);
        let persons = json!({"kind": "ActorsQuery", "source": {"kind": "InsightActorsQuery", "source": trends}});
        assert_eq!(names(persons), ["$pageview", "buy", "signed up"]);
        let retention = json!({"kind": "RetentionQuery", "retentionFilter": {
            "targetEntity": {"id": "signed up", "type": "events"},
            "returningEntity": {"id": "7", "type": "actions"},
        }});
        assert_eq!(names(retention), ["buy", "signed up"]);
        let paths =
            json!({"kind": "PathsQuery", "pathsFilter": {"includeEventTypes": ["$screen"]}});
        assert_eq!(names(paths), ["$screen"]);
    }

    #[test]
    fn finds_the_events_of_sql() {
        for (sql, expected) in [
            ("SELECT 1 FROM events WHERE event = 'a'", &["a"][..]),
            (
                "e.event=='a' OR `event` = 'b' OR \"event\" in ['c']",
                &["a", "b", "c"],
            ),
            ("event IN ( 'a', 'b' ,'c') AND x = 'd'", &["a", "b", "c"]),
            ("event_name = 'a' AND my_event = 'b' AND events = 'c'", &[]),
            (
                "properties.event = 'a' OR 'event' = 'b' OR event != 'c'",
                &[],
            ),
            ("event = {name} AND event IN (SELECT 'a') AND event", &[]),
            ("event = 'no end", &[]),
            ("event IN ('a', 'no end", &["a"]),
            ("event ü 'a'", &[]),
        ] {
            let node = json!({"kind": "HogQLQuery", "query": sql});
            assert_eq!(names(node), expected, "{sql}");
        }
    }

    #[test]
    fn lists_do_not_count() {
        assert!(names(json!({"kind": "EventsQuery", "event": "a"})).is_empty());
    }

    #[test]
    fn does_not_grow_without_end() {
        let usage = Usage::default();
        for start in 0..200 {
            let events = (0..NAMES + 5).map(|one| json!({"event": format!("{start} {one}")}));
            usage.add(ProjectId(1), &events.collect(), &[]);
        }
        assert_eq!(usage.counts().len(), EVENTS);
        // Those that it knows are still counted.
        usage.add(ProjectId(1), &json!({"event": "0 0"}), &[]);
        assert_eq!(usage.counts()[&(ProjectId(1), "0 0".to_owned())], 2);
    }
}
