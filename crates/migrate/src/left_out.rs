//! Events that the user does not want to have: `MIGRATE_LEAVE_OUT_EVENTS`. They stay at the
//! source. What the apps send to the new instance is not touched.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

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

/// What uses the events: itself, or through an action or a cohort.
pub struct Users<'a> {
    names: &'a [String],
    actions: BTreeSet<i64>,
    cohorts: BTreeSet<i64>,
}

impl<'a> Users<'a> {
    pub async fn load(ctx: &Ctx<'a>) -> Result<Self, SourceError> {
        let mut users = Self {
            names: &ctx.config.left_out_events,
            actions: BTreeSet::new(),
            cohorts: BTreeSet::new(),
        };
        if users.names.is_empty() {
            return Ok(users);
        }
        let actions = actions(ctx).await?;
        let cohorts: Vec<(i64, Value)> = { cohorts(ctx).await?.into_iter() }
            .map(|(id, _, criteria)| (id, criteria))
            .collect();
        users.follow(&actions, &cohorts);
        Ok(users)
    }

    /// Cohorts can be made of cohorts, and a step can ask for one.
    fn follow(&mut self, actions: &[(i64, Value)], cohorts: &[(i64, Value)]) {
        loop {
            let before = self.actions.len() + self.cohorts.len();
            for (id, steps) in actions {
                if self.has_step(steps) || self.find(steps).is_some() {
                    self.actions.insert(*id);
                }
            }
            for (id, criteria) in cohorts {
                if self.find(criteria).is_some() {
                    self.cohorts.insert(*id);
                }
            }
            if self.actions.len() + self.cohorts.len() == before {
                return;
            }
        }
    }

    /// An action without steps, and a step without an event, take events of any name.
    fn has_step(&self, steps: &Value) -> bool {
        let steps = steps.as_array().map_or(&[][..], Vec::as_slice);
        steps.is_empty()
            || steps.iter().any(|step| {
                let event = step["event"].as_str().unwrap_or_default();
                event.is_empty() || self.names.iter().any(|name| name == event)
            })
    }

    /// The clearest use in a value, which can have the form of any version.
    pub fn find(&self, value: &Value) -> Option<Use> {
        if self.names.is_empty() {
            return None;
        }
        self.find_in(value, "")
    }

    /// `list`: the name of the field that has the value.
    fn find_in(&self, value: &Value, list: &str) -> Option<Use> {
        match value {
            Value::String(text) => {
                let is_there = |name: &String| {
                    text == name || {
                        let name = name.replace('\'', "\\'");
                        ['\'', '"']
                            .iter()
                            .any(|q| text.contains(&format!("{q}{name}{q}")))
                    }
                };
                self.names.iter().any(is_there).then_some(Use::Name)
            }
            Value::Array(items) => {
                let items = items.iter().filter_map(|item| self.find_in(item, list));
                items.max()
            }
            Value::Object(map) => {
                let inner = map
                    .iter()
                    // Results of another time, and what people wrote.
                    .filter(|(name, _)| {
                        !["response", "name", "custom_name"].contains(&name.as_str())
                    })
                    .filter_map(|(name, item)| self.find_in(item, name));
                inner.max().max(self.own(map, list))
            }
            _ => None,
        }
    }

    fn own(&self, map: &Map<String, Value>, list: &str) -> Option<Use> {
        let text = |name: &str| map.get(name).and_then(Value::as_str).unwrap_or_default();
        let nothing = |name: &str| {
            let value = map.get(name);
            value.is_none_or(|value| value.is_null() || value.as_str() == Some(""))
        };
        let has = |ids: &BTreeSet<i64>, name: &str| {
            let ids_in = |value: &Value| value.as_i64().or_else(|| value.as_str()?.parse().ok());
            match map.get(name) {
                Some(Value::Array(list)) => {
                    list.iter().filter_map(ids_in).any(|id| ids.contains(&id))
                }
                Some(value) => ids_in(value).is_some_and(|id| ids.contains(&id)),
                None => false,
            }
        };
        let (kind, sort) = (text("kind"), text("type"));
        let is_action = kind == "ActionsNode"
            || sort == "actions"
            // Lists of old forms whose entries do not say what they are.
            || kind.is_empty() && sort.is_empty() && matches!(list, "actions" | "series");
        if is_action && has(&self.actions, "id")
            || text("event_type") == "actions" && has(&self.actions, "key")
            || text("seq_event_type") == "actions" && has(&self.actions, "seq_event")
            || has(&self.actions, "action_id")
        {
            return Some(Use::Action);
        }
        let is_cohort = matches!(sort, "cohort" | "static-cohort" | "precalculated-cohort");
        if is_cohort && has(&self.cohorts, "value")
            || text("breakdown_type") == "cohort" && has(&self.cohorts, "breakdown")
            || sort == "cohort" && has(&self.cohorts, "property")
        {
            return Some(Use::Cohort);
        }
        let is_all = matches!(kind, "EventsNode" | "EventsQuery") && nothing("event")
            || sort == "events" && nothing("id") && nothing("event")
            || kind.is_empty()
                && sort.is_empty()
                && matches!(list, "events" | "series")
                && nothing("id")
                && nothing("event")
            || kind == "PathsQuery"
            || text("insight").eq_ignore_ascii_case("PATHS");
        if is_all {
            return Some(Use::All);
        }
        (kind == "HogQLQuery" && reads_events(text("query"))).then_some(Use::Sql)
    }
}

/// Every action with its steps, from the new place or the old table.
async fn actions(ctx: &Ctx<'_>) -> Result<Vec<(i64, Value)>, SourceError> {
    let steps = if ctx.schema.has("posthog_action", "steps_json") {
        "steps_json::text"
    } else {
        "NULL::text"
    };
    let sql = format!(
        "SELECT id::bigint, {steps} FROM posthog_action WHERE NOT coalesce(deleted, false)"
    );
    let rows: Vec<(i64, Option<String>)> = ctx.pg("posthog_action", sql).all().await?;
    let mut old: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
    if ctx.has_table("posthog_actionstep") {
        let sql = "SELECT action_id::bigint, event::text FROM posthog_actionstep";
        let rows: Vec<(i64, Option<String>)> = ctx.pg("posthog_actionstep", sql).all().await?;
        for (id, event) in rows {
            old.entry(id).or_default().push(json!({"event": event}));
        }
    }
    let rows = rows.into_iter().map(|(id, steps)| {
        let steps = steps.and_then(|steps| serde_json::from_str(&steps).ok());
        let steps = steps.filter(|steps: &Value| !steps.is_null());
        (id, steps.unwrap_or_else(|| json!(old.remove(&id))))
    });
    Ok(rows.collect())
}

/// Every cohort that is calculated: id, name and criteria.
pub async fn cohorts(ctx: &Ctx<'_>) -> Result<Vec<(i64, String, Value)>, SourceError> {
    type Stored = (i64, String, Option<String>, Option<String>);
    let groups = if ctx.schema.has("posthog_cohort", "groups") {
        "groups::text"
    } else {
        "NULL::text"
    };
    let sql = format!(
        "SELECT id::bigint, coalesce(name::text, ''), filters::text, {groups} FROM posthog_cohort \
         WHERE NOT coalesce(deleted, false) AND NOT is_static ORDER BY id"
    );
    let stored: Vec<Stored> = ctx.pg("posthog_cohort", sql).all().await?;
    let read = |text: Option<String>| -> Value {
        text.and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    };
    let rows = stored.into_iter();
    let rows =
        rows.map(|(id, name, filters, groups)| (id, name, json!([read(filters), read(groups)])));
    Ok(rows.collect())
}

/// Why a query or the criteria of a cohort give other results without these events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Use {
    /// It cannot be told from the text of the SQL.
    Sql,
    All,
    Cohort,
    Action,
    Name,
}

impl Use {
    pub fn text(self) -> &'static str {
        match self {
            Self::Sql => "SQL over events without a name of one of them: look at it",
            Self::All => "counts all events",
            Self::Cohort => "uses a cohort that uses one of them",
            Self::Action => "uses an action that one of them can match",
            Self::Name => "names one of them",
        }
    }
}

fn reads_events(sql: &str) -> bool {
    let mut words = sql.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'));
    words.any(|word| {
        let word = word.to_ascii_lowercase();
        word == "events" || word.ends_with(".events")
    })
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
        let mut users = Users {
            names: &names,
            actions: BTreeSet::new(),
            cohorts: BTreeSet::new(),
        };
        let actions = [
            (6, json!([{"event": "other"}])),
            (7, json!([{"event": "other"}, {"event": "app log"}])),
            // These take events of any name.
            (8, json!([{"event": null, "url": "/x"}])),
            (9, Value::Null),
            (
                10,
                json!([{"event": "other", "properties": [{"type": "cohort", "value": 3}]}]),
            ),
        ];
        let cohorts = [
            // Of a cohort that comes later.
            (2, json!([{"type": "cohort", "key": "id", "value": 3}])),
            (3, json!([{"type": "behavioral", "key": "app log"}])),
            (4, json!([{"type": "person", "key": "plan"}])),
        ];
        users.follow(&actions, &cohorts);
        assert_eq!(users.actions, BTreeSet::from([7, 8, 9, 10]));
        assert_eq!(users.cohorts, BTreeSet::from([2, 3]));
        let (name, all) = (Some(Use::Name), Some(Use::All));
        let (action, cohort) = (Some(Use::Action), Some(Use::Cohort));
        let sql = |text: &str| json!({"kind": "HogQLQuery", "query": text});
        for (value, want) in [
            (json!({"kind": "EventsNode", "event": "app log"}), name),
            (
                json!({"events": [{"id": "app log", "type": "events"}]}),
                name,
            ),
            (json!({"type": "behavioral", "key": "app log"}), name),
            (
                json!({"seq_event_type": "events", "seq_event": "app log"}),
                name,
            ),
            (json!([{"event_id": "app log", "days": 7}]), name),
            (sql("select 1 from events where event = 'app log'"), name),
            (sql("select count() from events"), Some(Use::Sql)),
            (sql("select count() from posthog.events"), Some(Use::Sql)),
            (sql("select 1 from persons"), None),
            (json!({"kind": "ActionsNode", "id": 7}), action),
            (json!({"kind": "ActionsNode", "id": 6}), None),
            (json!({"actions": [{"id": "7", "type": "actions"}]}), action),
            (json!({"actions": [{"id": 7}]}), action),
            (json!({"series": [{"id": 7}]}), action),
            (json!({"event_type": "actions", "key": 7}), action),
            (json!({"seq_event_type": "actions", "seq_event": 7}), action),
            (json!([{"action_id": 7, "days": 7}]), action),
            (
                json!({"properties": [{"type": "cohort", "value": 2}]}),
                cohort,
            ),
            (
                json!({"properties": [{"type": "cohort", "value": 4}]}),
                None,
            ),
            (
                json!({"breakdown_type": "cohort", "breakdown": ["all", 3]}),
                cohort,
            ),
            (
                json!({"breakdowns": [{"type": "cohort", "property": 3}]}),
                cohort,
            ),
            (json!({"source": {"series": [{"kind": "EventsNode"}]}}), all),
            (json!({"series": [{}]}), all),
            (
                json!({"kind": "DataTableNode", "source": {"kind": "EventsQuery"}}),
                all,
            ),
            (json!({"kind": "EventsQuery", "event": "other"}), None),
            (json!({"events": [{"id": null, "type": "events"}]}), all),
            (json!({"events": [{"id": null}]}), all),
            (json!({"events": [{"id": "other"}]}), None),
            (json!({"insight": "PATHS"}), all),
            (
                json!({"kind": "EventsNode", "event": "other", "name": "app log"}),
                None,
            ),
            (
                json!([{"kind": "EventsNode", "event": null}, {"event": "app log"}]),
                name,
            ),
        ] {
            assert_eq!(users.find(&value), want, "{value}");
        }
        users.names = &[];
        assert_eq!(users.find(&json!({"event": "app log"})), None);
    }
}
