//! The names of events and properties that a project has seen, for pickers and types.
//!
//! What is stored is what PostHog's `property-defs-rs` stores.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId};
use chrono::{DateTime, Duration, SubsecRound, Timelike, Utc};
use sqlx::PgPool;

use crate::json::Object;
use crate::rules::GROUP_KEYS;

/// Longer names are left out.
const MAX_NAME: usize = 200;
/// An event with more is left out, so that one mistake does not flood the lists.
const MAX_PROPERTIES: usize = 10_000;
const MAX_SEEN: usize = 200_000;
/// Names of a batch that can be new, or a stranger could fill the memory with them. Those that are
/// left out are new again the next time they come.
const MAX_NEW: usize = 50_000;
/// Rows per statement.
const CHUNK: usize = 5_000;

type PropertyKey = (ProjectId, i16, Option<i16>, String);

/// New names wait here until [`save`](Definitions::save). It remembers what is
/// stored, so that most events cost no query.
#[derive(Default)]
pub struct Definitions {
    seen: HashSet<u64>,
    new: HashSet<u64>,
    events: BTreeMap<(ProjectId, String), DateTime<Utc>>,
    properties: BTreeMap<PropertyKey, Option<&'static str>>,
    pairs: BTreeSet<(ProjectId, String, String)>,
    /// Teams with their first event since this process started.
    teams: BTreeSet<TeamId>,
}

impl Definitions {
    /// The team has events, which ends the wait of its install page.
    pub fn arrived(&mut self, team: TeamId) {
        if self.is_new(&("team", team)) {
            self.teams.insert(team);
        }
    }

    /// `group` is the index of the group for `$groupidentify`.
    pub fn add(
        &mut self,
        project: ProjectId,
        event: &str,
        group: Option<u8>,
        at: DateTime<Utc>,
        properties: &Object<'_>,
    ) {
        if event == "$$plugin_metrics" || event.len() > MAX_NAME {
            return;
        }
        if properties.iter().count() > MAX_PROPERTIES {
            return;
        }
        // Good enough for when it was last seen, and saves most of the updates.
        let hour = at
            .with_minute(0)
            .and_then(|at| at.with_second(0))
            .unwrap_or(at);
        let hour = hour.trunc_subsecs(0);
        if self.is_new(&(project, event, hour)) {
            let last = self.events.entry((project, clean(event))).or_insert(hour);
            *last = hour.max(*last);
        }
        let nested = |key| properties.get(key).and_then(|raw| Object::parse(raw).ok());
        if event == "$groupidentify" {
            if let (Some(index), Some(set)) = (group, nested("$group_set")) {
                self.add_properties(project, 3, Some(index.into()), at, &set);
            }
            return;
        }
        for (name, _) in properties.iter() {
            let is_flag = name.starts_with("$feature/") || name.starts_with("$feature_enrollment/");
            if is_internal(name) || is_flag || name.len() > MAX_NAME {
                continue;
            }
            if self.is_new(&(project, event, name)) {
                self.pairs.insert((project, clean(event), clean(name)));
            }
        }
        self.add_properties(project, 1, None, at, properties);
        for key in ["$set", "$set_once"] {
            if let Some(set) = nested(key) {
                self.add_properties(project, 2, None, at, &set);
            }
        }
    }

    fn add_properties(
        &mut self,
        project: ProjectId,
        kind: i16,
        group: Option<i16>,
        now: DateTime<Utc>,
        properties: &Object<'_>,
    ) {
        for (name, raw) in properties.iter() {
            let skipped = (kind == 1 && is_internal(name))
                || (kind == 2 && name.starts_with("$device_push_subscription_"));
            if skipped || name.len() > MAX_NAME {
                continue;
            }
            // A later value can still show the type.
            let has_type = !raw.starts_with(['n', '{', '[']);
            if self.is_new(&(project, kind, group, name, has_type)) {
                let key = (project, kind, group, clean(name));
                let found = self.properties.entry(key).or_default();
                *found = found.or_else(|| property_type(name, raw, now));
            }
        }
    }

    fn is_new(&mut self, key: &impl Hash) -> bool {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let hash = hasher.finish();
        !self.seen.contains(&hash) && self.new.len() < MAX_NEW && self.new.insert(hash)
    }

    /// Can be repeated. Projects that no longer exist are left out.
    pub async fn save(&mut self, postgres: &PgPool) -> Result<(), ApiError> {
        let events: Vec<_> = self.events.iter().collect();
        for part in events.chunks(CHUNK) {
            sqlx::query(
                "INSERT INTO event_definitions (project_id, name, first_seen_at, last_seen_at) \
                 SELECT n.project_id, n.name, n.at, n.at \
                 FROM unnest($1::bigint[], $2::text[], $3::timestamptz[]) AS n (project_id, name, at) \
                 JOIN projects p ON p.id = n.project_id ORDER BY 1, 2 \
                 ON CONFLICT (project_id, name) DO UPDATE SET \
                 first_seen_at = least(event_definitions.first_seen_at, excluded.first_seen_at), \
                 last_seen_at = greatest(event_definitions.last_seen_at, excluded.last_seen_at)",
            )
            .bind(part.iter().map(|((project, _), _)| *project).collect::<Vec<_>>())
            .bind(part.iter().map(|((_, name), _)| name.as_str()).collect::<Vec<_>>())
            .bind(part.iter().map(|(_, at)| **at).collect::<Vec<_>>())
            .execute(postgres)
            .await?;
        }
        let properties: Vec<_> = self.properties.iter().collect();
        for part in properties.chunks(CHUNK) {
            sqlx::query(
                "INSERT INTO property_definitions \
                 (project_id, type, group_type_index, name, property_type) \
                 SELECT n.* FROM unnest($1::bigint[], $2::smallint[], $3::smallint[], $4::text[], \
                 $5::text[]) AS n (project_id, type, group_type_index, name, property_type) \
                 JOIN projects p ON p.id = n.project_id ORDER BY 1, 2, 3, 4 \
                 ON CONFLICT (project_id, type, group_type_index, name) \
                 DO UPDATE SET property_type = excluded.property_type \
                 WHERE property_definitions.property_type IS NULL \
                 AND excluded.property_type IS NOT NULL",
            )
            .bind(
                part.iter()
                    .map(|((project, ..), _)| *project)
                    .collect::<Vec<_>>(),
            )
            .bind(
                part.iter()
                    .map(|((_, kind, ..), _)| *kind)
                    .collect::<Vec<_>>(),
            )
            .bind(
                part.iter()
                    .map(|((_, _, group, _), _)| *group)
                    .collect::<Vec<_>>(),
            )
            .bind(
                part.iter()
                    .map(|((.., name), _)| name.as_str())
                    .collect::<Vec<_>>(),
            )
            .bind(part.iter().map(|(_, found)| **found).collect::<Vec<_>>())
            .execute(postgres)
            .await?;
        }
        let pairs: Vec<_> = self.pairs.iter().collect();
        for part in pairs.chunks(CHUNK) {
            sqlx::query(
                "INSERT INTO event_properties (project_id, event, property) \
                 SELECT n.* FROM unnest($1::bigint[], $2::text[], $3::text[]) \
                 AS n (project_id, event, property) \
                 JOIN projects p ON p.id = n.project_id ORDER BY 1, 2, 3 ON CONFLICT DO NOTHING",
            )
            .bind(
                part.iter()
                    .map(|(project, ..)| *project)
                    .collect::<Vec<_>>(),
            )
            .bind(
                part.iter()
                    .map(|(_, event, _)| event.as_str())
                    .collect::<Vec<_>>(),
            )
            .bind(
                part.iter()
                    .map(|(.., name)| name.as_str())
                    .collect::<Vec<_>>(),
            )
            .execute(postgres)
            .await?;
        }
        if !self.teams.is_empty() {
            sqlx::query(
                "UPDATE teams SET ingested_event = true WHERE id = ANY($1) AND NOT ingested_event",
            )
            .bind(self.teams.iter().copied().collect::<Vec<_>>())
            .execute(postgres)
            .await?;
        }
        if self.seen.len() > MAX_SEEN {
            self.seen.clear();
        }
        self.seen.extend(self.new.drain());
        self.events.clear();
        self.properties.clear();
        self.pairs.clear();
        self.teams.clear();
        Ok(())
    }
}

fn is_internal(name: &str) -> bool {
    matches!(name, "$set" | "$set_once" | "$unset" | "$groups") || GROUP_KEYS.contains(&name)
}

fn clean(name: &str) -> String {
    name.replace('\0', "\u{fffd}")
}

fn property_type(name: &str, raw: &str, now: DateTime<Utc>) -> Option<&'static str> {
    let name = name.to_lowercase();
    let text = [
        "utm_",
        "$initial_utm_",
        "$feature/",
        "$feature_flag_response",
        "$feature_flag_variant_key",
        "$mcp_protocol_version",
        "$survey_response",
    ];
    if text.iter().any(|start| name.starts_with(start)) {
        return Some("String");
    }
    match raw.as_bytes().first()? {
        b'"' => {
            let text: String = serde_json::from_str(raw).ok()?;
            Some(match text.trim() {
                "true" | "false" | "TRUE" | "FALSE" => "Boolean",
                text if is_date(text) => "DateTime",
                _ => "String",
            })
        }
        b't' | b'f' => Some("Boolean"),
        b'-' | b'0'..=b'9' => {
            let words = ["time", "date", "_at", "-at", "createdat", "updatedat"];
            let recent = (now - Duration::days(182)).timestamp();
            let is_time = words.iter().any(|word| name.contains(word))
                && raw
                    .parse::<u64>()
                    .is_ok_and(|n| i64::try_from(n).is_ok_and(|n| n >= recent));
            Some(if is_time { "DateTime" } else { "Numeric" })
        }
        _ => None,
    }
}

/// RFC 3339, RFC 2822, or a day like 2026-01-31 or 31/01/2026 that can have a time.
fn is_date(text: &str) -> bool {
    if DateTime::parse_from_rfc3339(text).is_ok() || DateTime::parse_from_rfc2822(text).is_ok() {
        return true;
    }
    // 0 stands for a digit, / for a slash or hyphen.
    let has_shape = |text: &str, shape: &str| {
        let fits = |(byte, shape): (u8, u8)| match shape {
            b'0' => byte.is_ascii_digit(),
            b'/' => matches!(byte, b'/' | b'-'),
            b' ' => matches!(byte, b' ' | b'T'),
            other => byte == other,
        };
        text.len() >= shape.len() && text.bytes().zip(shape.bytes()).all(fits)
    };
    let is_day = has_shape(text, "0000/00/00") || has_shape(text, "00/00/0000");
    is_day && (text.len() == 10 || has_shape(&text[10..], " 00:00:00"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_are_those_of_posthog() {
        let now = "2026-06-15T12:00:00Z".parse().unwrap();
        for (name, raw, expected) in [
            ("plan", "\"pro\"", Some("String")),
            ("paid", "true", Some("Boolean")),
            ("paid", "\" FALSE \"", Some("Boolean")),
            ("n", "-1.5", Some("Numeric")),
            ("utm_id", "7", Some("String")),
            ("$Feature_Flag_Response", "true", Some("String")),
            ("$survey_response_2", "9", Some("String")),
            ("created_at", "1781000000", Some("DateTime")),
            ("created_at", "12", Some("Numeric")),
            ("n", "1781000000", Some("Numeric")),
            ("x", "\"2026-01-31\"", Some("DateTime")),
            ("x", "\"31/01/2026 10:00:00\"", Some("DateTime")),
            ("x", "\"2026-01-31T10:00:00Z\"", Some("DateTime")),
            ("x", "\"2026-01-31x\"", Some("String")),
            ("x", "\"2026-01-3é\"", Some("String")),
            ("x", "null", None),
            ("x", "[1]", None),
        ] {
            assert_eq!(property_type(name, raw, now), expected, "{name} {raw}");
        }
    }

    #[tokio::test]
    async fn names_that_were_not_saved_are_saved_later() {
        let context = app_core::testing::context_with(vec![]);
        app_core::testing::seed(&context).await;
        let team = app_core::testing::new_team(&context).await;
        let away = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(50))
            .connect_lazy("postgres://nobody@127.0.0.1:9/none")
            .unwrap();
        let mut definitions = Definitions::default();
        let properties = Object::parse(r#"{"a":1,"b":2}"#).unwrap();
        for postgres in [&away, &context.postgres] {
            definitions.add(team.project_id, "e", None, Utc::now(), &properties);
            let saved = definitions.save(postgres).await;
            assert_eq!(saved.is_ok(), !std::ptr::eq(postgres, &away));
        }
        for table in ["event_definitions", "property_definitions"] {
            let count: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT count(*) FROM {table} WHERE project_id = $1"
            )))
            .bind(team.project_id)
            .fetch_one(&context.postgres)
            .await
            .unwrap();
            assert_eq!(count, if table == "event_definitions" { 1 } else { 2 });
        }
    }

    /// A stranger can send ten thousand new names with each event.
    #[test]
    fn a_batch_has_a_limit_of_new_names() {
        let mut definitions = Definitions::default();
        for event in 0..20 {
            let names: Vec<_> = (0..9_000).map(|n| format!("\"n{event}_{n}\":1")).collect();
            let names = format!("{{{}}}", names.join(","));
            let names = Object::parse(&names).unwrap();
            definitions.add(ProjectId(1), "e", None, Utc::now(), &names);
        }
        assert_eq!(definitions.new.len(), MAX_NEW);
        assert!(definitions.pairs.len() + definitions.properties.len() <= MAX_NEW);
        // Those that were left out come again.
        definitions.new.clear();
        let last = Object::parse("{\"n19_8999\":1}").unwrap();
        let before = definitions.pairs.len();
        definitions.add(ProjectId(1), "e", None, Utc::now(), &last);
        assert_eq!(definitions.pairs.len(), before + 1);
    }

    #[test]
    fn collects_each_name_once() {
        let mut definitions = Definitions::default();
        let project = ProjectId(1);
        let at = Utc::now();
        let json = r#"{"a":null,"$group_0":"x","$groups":{},"$feature/f":true,"$set":{"b":1}}"#;
        let properties = Object::parse(json).unwrap();
        definitions.add(project, "e", None, at, &properties);
        definitions.add(
            project,
            "e",
            None,
            at,
            &Object::parse(r#"{"a":1}"#).unwrap(),
        );
        let names = definitions
            .properties
            .iter()
            .map(|((_, kind, _, name), t)| (*kind, &**name, *t));
        let names: Vec<_> = names.collect();
        let expected = [
            (1, "$feature/f", Some("String")),
            (1, "a", Some("Numeric")),
            (2, "b", Some("Numeric")),
        ];
        assert_eq!(names, expected);
        assert_eq!(definitions.pairs.len(), 1);
        assert_eq!(definitions.events.len(), 1);
    }
}
