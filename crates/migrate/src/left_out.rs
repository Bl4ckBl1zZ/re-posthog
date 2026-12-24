//! Events that the user does not want to have: `MIGRATE_LEAVE_OUT_EVENTS`. They stay at the
//! source. What the apps send to the new instance is not touched.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::check::Ctx;
use crate::source::SourceError;

pub const SETTING: &str = "MIGRATE_LEAVE_OUT_EVENTS";

pub const REASON: &str = "left out on the user's order: MIGRATE_LEAVE_OUT_EVENTS has their name";

/// Names from the setting: with commas between them, or a list in JSON.
pub fn names(setting: &str) -> Option<Vec<String>> {
    let names: Vec<String> = if setting.trim_start().starts_with('[') {
        serde_json::from_str(setting).ok()?
    } else {
        let names = setting.split(',').map(str::trim);
        names.map(str::to_owned).collect()
    };
    let names: BTreeSet<String> = names.into_iter().filter(|name| !name.is_empty()).collect();
    // Their texts are in a table of their own.
    let is_ai = |name: &String| name.starts_with("$ai_");
    (!names.iter().any(is_ai)).then(|| names.into_iter().collect())
}

/// Actions with a step that asks for one of the events.
pub async fn actions(ctx: &Ctx<'_>, names: &[String]) -> Result<BTreeSet<i64>, SourceError> {
    let mut found = BTreeSet::new();
    if names.is_empty() {
        return Ok(found);
    }
    if ctx.schema.has("posthog_action", "steps_json") {
        let sql = "SELECT id::bigint, steps_json::text FROM posthog_action \
                   WHERE NOT coalesce(deleted, false) AND steps_json IS NOT NULL";
        let rows: Vec<(i64, String)> = ctx.pg("posthog_action", sql).all().await?;
        let rows = rows.into_iter().filter(|(_, steps)| {
            let steps: Value = serde_json::from_str(steps).unwrap_or_default();
            let mut steps = steps.as_array().into_iter().flatten();
            steps.any(|step| is_one(&step["event"], names))
        });
        found.extend(rows.map(|(id, _)| id));
    }
    if ctx.has_table("posthog_actionstep") {
        let sql = "SELECT DISTINCT action_id::bigint FROM posthog_actionstep WHERE event = ANY($1)";
        let query = ctx.pg("posthog_actionstep", sql).bind(names.to_vec());
        let rows: Vec<(i64,)> = query.all().await?;
        found.extend(rows.into_iter().map(|row| row.0));
    }
    Ok(found)
}

fn is_one(value: &Value, names: &[String]) -> bool {
    let text = value.as_str();
    text.is_some_and(|text| names.iter().any(|name| name == text))
}

/// Why a query or the criteria of a cohort give other results without these events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    /// It cannot be told from the text of the SQL.
    Sql,
    All,
    Action,
    Name,
}

impl Use {
    pub fn text(self) -> &'static str {
        match self {
            Self::Sql => "SQL over events without a name of one of them: look at it",
            Self::All => "counts all events",
            Self::Action => "uses an action with one of them",
            Self::Name => "names one of them",
        }
    }
}

/// The clearest use in a value, which can have the form of any version.
pub fn used_in(value: &Value, names: &[String], actions: &BTreeSet<i64>) -> Option<Use> {
    if names.is_empty() {
        return None;
    }
    match value {
        Value::String(text) => {
            let is_quoted = |name: &String| {
                ['\'', '"'].iter().any(|quote| {
                    let name = name.replace('\'', "\\'");
                    text.contains(&format!("{quote}{name}{quote}"))
                })
            };
            (is_one(value, names) || names.iter().any(is_quoted)).then_some(Use::Name)
        }
        Value::Array(items) => {
            let items = items
                .iter()
                .filter_map(|item| used_in(item, names, actions));
            items.max()
        }
        Value::Object(map) => {
            let text = |name: &str| map.get(name).and_then(Value::as_str).unwrap_or_default();
            let nothing = |name: &str| map.get(name).is_none_or(Value::is_null);
            let id = map.get("id").or_else(|| map.get("key"));
            let id = id.and_then(|id| id.as_i64().or_else(|| id.as_str()?.parse().ok()));
            let is_action = text("kind") == "ActionsNode"
                || text("type") == "actions"
                || text("event_type") == "actions";
            let is_all = text("kind") == "EventsNode" && nothing("event")
                || text("type") == "events" && map.contains_key("id") && nothing("id")
                || text("kind") == "PathsQuery"
                || text("insight").eq_ignore_ascii_case("PATHS");
            let own = if is_action && id.is_some_and(|id| actions.contains(&id)) {
                Some(Use::Action)
            } else if is_all {
                Some(Use::All)
            } else if text("kind") == "HogQLQuery" && reads_events(text("query")) {
                Some(Use::Sql)
            } else {
                None
            };
            let inner = map
                .iter()
                // Results of another time, and what people wrote.
                .filter(|(name, _)| !["response", "name", "custom_name"].contains(&name.as_str()))
                .filter_map(|(_, item)| used_in(item, names, actions));
            inner.max().max(own)
        }
        _ => None,
    }
}

fn reads_events(sql: &str) -> bool {
    let mut words = sql.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'));
    words.any(|word| word.eq_ignore_ascii_case("events"))
}

/// Adds one count for each name.
pub fn add(sums: &mut BTreeMap<String, i64>, more: &BTreeMap<String, i64>) {
    for (name, count) in more {
        *sums.entry(name.clone()).or_default() += count;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn names_are_read_from_a_list() {
        let two = Some(vec![
            "app log".to_owned(),
            "bot gateway disconnected".to_owned(),
        ]);
        assert_eq!(names(" bot gateway disconnected, app log,,"), two);
        assert_eq!(names(r#"["app log", "bot gateway disconnected"]"#), two);
        assert_eq!(names(r#"["a, b"]"#), Some(vec!["a, b".to_owned()]));
        assert_eq!(names(""), Some(vec![]));
        assert_eq!(names("[broken"), None);
        assert_eq!(names("app log,$ai_generation"), None);
    }

    #[test]
    fn finds_what_uses_an_event() {
        let names = ["app log".to_owned()];
        let actions = BTreeSet::from([7]);
        for (value, want) in [
            (
                json!({"kind": "EventsNode", "event": "app log"}),
                Some(Use::Name),
            ),
            (
                json!({"events": [{"id": "app log", "type": "events"}]}),
                Some(Use::Name),
            ),
            (
                json!({"type": "behavioral", "key": "app log"}),
                Some(Use::Name),
            ),
            (
                json!({"kind": "HogQLQuery", "query": "select 1 from events where event = 'app log'"}),
                Some(Use::Name),
            ),
            (
                json!({"kind": "HogQLQuery", "query": "select count() from events"}),
                Some(Use::Sql),
            ),
            (
                json!({"kind": "HogQLQuery", "query": "select 1 from persons"}),
                None,
            ),
            (json!({"kind": "ActionsNode", "id": 7}), Some(Use::Action)),
            (
                json!({"actions": [{"id": "7", "type": "actions"}]}),
                Some(Use::Action),
            ),
            (
                json!({"event_type": "actions", "key": 7}),
                Some(Use::Action),
            ),
            (json!({"kind": "ActionsNode", "id": 8}), None),
            (
                json!({"source": {"series": [{"kind": "EventsNode"}]}}),
                Some(Use::All),
            ),
            (
                json!({"events": [{"id": null, "type": "events"}]}),
                Some(Use::All),
            ),
            (json!({"insight": "PATHS"}), Some(Use::All)),
            (
                json!({"kind": "EventsNode", "event": "other", "name": "app log"}),
                None,
            ),
            (
                json!([{"kind": "EventsNode", "event": null}, {"event": "app log"}]),
                Some(Use::Name),
            ),
        ] {
            assert_eq!(used_in(&value, &names, &actions), want, "{value}");
            assert_eq!(used_in(&value, &[], &actions), None, "{value}");
        }
    }
}
