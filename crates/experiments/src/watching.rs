//! Recordings that are worth a look: what the people of one variant did more than the others,
//! with sessions where they did it. The answer has PostHog's shape.

use std::collections::{BTreeMap, HashSet};

use app_core::context::Context;
use app_core::error::ApiError;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};

use crate::metric::{FLAG_CALLED, Metric};
use crate::query::{MULTIPLE, text, time};
use crate::record::baseline;
use crate::results::{Subject, criteria_of};

/// The people who came last. More would take long to compare.
const PEOPLE: usize = 5000;
/// Of a variant. The behavior of fewer is chance.
const ENOUGH: u64 = 20;
const CARDS: usize = 12;
/// Recordings of one card.
const RECORDINGS: usize = 20;
/// Names that say that something went wrong.
const FRICTION: [&str; 3] = ["$rageclick", "$dead_click", "$exception"];
/// What programs send by themselves, not because of what somebody did.
const NOISE: [&str; 7] = [
    FLAG_CALLED,
    "$experiment_exposure",
    "$feature_flag",
    "$identify",
    "$set",
    "$groupidentify",
    "$web_vitals",
];

/// Sessions with an event, by variant.
type Seen = BTreeMap<String, BTreeMap<String, (u64, Vec<String>)>>;

struct Card {
    variant: String,
    event: String,
    strength: &'static str,
    /// To sort by: how unlikely chance is.
    score: f64,
    sessions: Vec<String>,
}

/// How much more often `one` of its people did it than `rest` of theirs, if that is no chance.
fn strength(one: (u64, u64), rest: (u64, u64)) -> Option<(&'static str, f64)> {
    let share = |(some, all): (u64, u64)| some as f64 / all.max(1) as f64;
    let (a, b) = (share(one), share(rest));
    let whole = (one.0 + rest.0) as f64 / (one.1 + rest.1).max(1) as f64;
    let spread = whole * (1.0 - whole) * (1.0 / one.1.max(1) as f64 + 1.0 / rest.1.max(1) as f64);
    let score = (a - b) / spread.sqrt();
    // Many events are compared, so some would be far apart by chance alone.
    if !score.is_finite() || score < 3.0 {
        return None;
    }
    let name = match a / b {
        _ if rest.0 == 0 => "only",
        ratio if ratio >= 3.0 => "far_more",
        ratio if ratio >= 1.5 => "more",
        _ => "slightly_more",
    };
    Some((name, score))
}

fn cards(seen: &Seen, people: &BTreeMap<String, u64>) -> Vec<Card> {
    let mut all = vec![];
    for (event, variants) in seen {
        for (variant, (count, sessions)) in variants {
            let own = people.get(variant).copied().unwrap_or(0);
            let others = variants.iter().filter(|(other, _)| *other != variant);
            let others: u64 = others.map(|(_, (count, _))| count).sum();
            let rest: u64 = people.values().sum::<u64>().saturating_sub(own);
            if own < ENOUGH || rest < ENOUGH {
                continue;
            }
            if let Some((strength, score)) = strength((*count, own), (others, rest)) {
                all.push(Card {
                    variant: variant.clone(),
                    event: event.clone(),
                    strength,
                    score,
                    sessions: sessions.clone(),
                });
            }
        }
    }
    all.sort_by(|a, b| b.score.total_cmp(&a.score));
    all
}

async fn rows(context: &Context, subject: &Subject, sql: &str) -> Result<Vec<Value>, ApiError> {
    match subject.run(context, sql).await?.results {
        Value::Array(rows) => Ok(rows),
        _ => Ok(vec![]),
    }
}

fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn word(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn words(value: &Value) -> Vec<String> {
    let all = value.as_array().into_iter().flatten();
    all.map(word).collect()
}

/// Which of these have a recording.
async fn recorded(
    context: &Context,
    subject: &Subject,
    ids: &HashSet<&str>,
    since: DateTime<Utc>,
) -> Result<HashSet<String>, ApiError> {
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let list: Vec<_> = ids.iter().map(|id| text(id)).collect();
    let sql = format!(
        "SELECT DISTINCT session_id FROM session_replay_events \
         WHERE start_time >= {} AND session_id IN ({}) LIMIT 50000",
        time(since - Duration::days(1)),
        list.join(", ")
    );
    let found = rows(context, subject, &sql).await?;
    Ok(found.iter().map(|row| word(&row[0])).collect())
}

/// Compares what the people of the variants did in the 24 hours after they saw theirs.
pub async fn deltas(context: &Context, subject: &mut Subject) -> Result<Value, ApiError> {
    let criteria = criteria_of(&subject.experiment)?;
    let Some(start) = subject.experiment.start_date else {
        let detail = "Experiment has not been launched yet.";
        return Err(ApiError::invalid("id", detail));
    };
    subject
        .load_actions(context, &criteria.action_ids())
        .await?;
    let plan = subject.plan(&criteria, start, None);
    let Some(exposures) = plan.exposures_of_people()? else {
        let detail = "This works only for experiments on people, not on groups.";
        return Err(ApiError::invalid("id", detail));
    };
    let multiple = text(MULTIPLE);
    let counted = format!(
        "WITH {exposures} SELECT variant, count() AS people, min(first_time) AS first, \
         max(first_time) AS last FROM exposures GROUP BY variant ORDER BY variant LIMIT 1000"
    );
    let counted = rows(context, subject, &counted).await?;
    let total: u64 = counted.iter().map(|row| number(&row[1])).sum();
    let several = counted.iter().find(|row| row[0] == MULTIPLE);
    let several = several.map_or(0, |row| number(&row[1]));
    let people = format!(
        "{exposures}, people AS (SELECT entity_id, variant, first_time FROM exposures \
         WHERE variant != {multiple} ORDER BY first_time DESC LIMIT {PEOPLE})"
    );
    let sql = format!(
        "WITH {people} SELECT people.variant AS variant, uniqExact(people.entity_id) AS persons, \
         uniqExact(events.$session_id) AS sessions, toString(min(people.first_time)) AS first, \
         toString(max(people.first_time)) AS last \
         FROM events INNER JOIN people ON events.person_id = people.entity_id \
         WHERE {} GROUP BY people.variant LIMIT 1000",
        plan.first_day()
    );
    let population = rows(context, subject, &sql).await?;
    let sizes: BTreeMap<String, u64> = population
        .iter()
        .map(|row| (word(&row[0]), number(&row[1])))
        .collect();
    let enough = sizes.values().filter(|count| **count >= ENOUGH).count();
    let is_early = enough < 2;

    const EVENTS: usize = 5000;
    let mut seen = Seen::new();
    let mut are_all = true;
    if !is_early {
        let noise: Vec<_> = NOISE.iter().map(|name| text(name)).collect();
        let sql = format!(
            "WITH {people} SELECT events.event AS event, people.variant AS variant, \
             uniqExact(events.person_id) AS persons, \
             arraySlice(arrayReverseSort(groupUniqArray(200)(events.$session_id)), 1, 60) \
             AS sessions \
             FROM events INNER JOIN people ON events.person_id = people.entity_id \
             WHERE {} AND events.event NOT IN ({}) \
             GROUP BY events.event, people.variant ORDER BY persons DESC LIMIT {EVENTS}",
            plan.first_day(),
            noise.join(", ")
        );
        let found = rows(context, subject, &sql).await?;
        are_all = found.len() < EVENTS;
        for row in &found {
            let of_event = seen.entry(word(&row[0])).or_default();
            of_event.insert(word(&row[1]), (number(&row[2]), words(&row[3])));
        }
    }
    let mut metrics: BTreeMap<String, String> = BTreeMap::new();
    let experiment = &subject.experiment;
    for metric in [&experiment.metrics, &experiment.metrics_secondary] {
        for one in metric.as_array().into_iter().flatten() {
            let name = one["name"].as_str().unwrap_or("Metric").to_owned();
            if let Ok(metric) = Metric::parse(one) {
                for event in metric.events() {
                    metrics.entry(event.to_owned()).or_insert(name.clone());
                }
            }
        }
    }

    let mut found = cards(&seen, &sizes);
    let is_different = !found.is_empty();
    found.truncate(CARDS * 2);
    let ids = found.iter().flat_map(|card| &card.sessions);
    let ids: HashSet<&str> = ids.map(String::as_str).collect();
    let has = recorded(context, subject, &ids, start).await?;
    let mut shown: Vec<Value> = vec![];
    let mut known: HashSet<Vec<String>> = HashSet::new();
    let mut dropped = 0;
    for card in found {
        let mut sessions = card.sessions;
        sessions.retain(|id| has.contains(id));
        sessions.truncate(RECORDINGS);
        if sessions.is_empty() || shown.len() == CARDS {
            continue;
        }
        if !known.insert(sessions.clone()) {
            dropped += 1;
            continue;
        }
        let kind = match (FRICTION.contains(&card.event.as_str()), card.strength) {
            (true, _) => "friction",
            (_, "only") => "variant_only",
            _ => "behavior",
        };
        let highlights = sessions.iter().take(3).map(|id| {
            let reason = format!("One of the latest with {}", card.event);
            json!({"session_id": id, "reason": reason})
        });
        shown.push(json!({
            "kind": kind,
            "event": card.event,
            "variant": card.variant,
            "strength": card.strength,
            "metric_name": metrics.get(&card.event),
            "recording_count": sessions.len(),
            "session_ids": sessions,
            "highlights": highlights.collect::<Vec<_>>(),
        }));
    }
    let reason = if !shown.is_empty() {
        None
    } else if population.is_empty() && total > 0 {
        Some("no_session_linked_exposures")
    } else if is_early {
        Some("too_early")
    } else if is_different {
        Some("no_recordings")
    } else {
        Some("no_separation")
    };
    let sessions = |key: &String| {
        let row = population.iter().find(|row| row[0] == *key);
        row.map_or(0, |row| number(&row[2]))
    };
    let variants = subject.variants.iter().map(|key| {
        json!({"key": key, "persons": sizes.get(key).copied().unwrap_or(0),
            "sessions": sessions(key)})
    });
    let first = population.iter().filter_map(|row| row[3].as_str()).min();
    let last = population.iter().filter_map(|row| row[4].as_str()).max();
    Ok(json!({
        "cards": shown,
        "variants": variants.collect::<Vec<_>>(),
        "control": baseline(&subject.experiment.stats_config, &subject.variants),
        "multiple_variant_persons": several,
        "multiple_variant_handling": if criteria.first_seen { "first_seen" } else { "exclude" },
        "metric_events": metrics.keys().collect::<Vec<_>>(),
        "date_from": first.map_or_else(|| json!(start), |time| json!(time)),
        "date_to": last.map_or_else(|| json!(Utc::now()), |time| json!(time)),
        "filter_test_accounts": criteria.without_test_accounts,
        "used_exposure_fallback": false,
        "sessions_truncated": total.saturating_sub(several) > PEOPLE as u64,
        "events_truncated": !are_all,
        "min_variant_persons": ENOUGH,
        "max_card_recordings": RECORDINGS,
        "dropped_duplicate_cards": dropped,
        "too_early": is_early,
        "empty_reason": reason,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_far_apart_they_are() {
        let name = |one, rest| strength(one, rest).map(|(name, _)| name);
        assert_eq!(name((40, 100), (0, 100)), Some("only"));
        assert_eq!(name((40, 100), (10, 100)), Some("far_more"));
        assert_eq!(name((40, 100), (18, 100)), Some("more"));
        assert_eq!(name((600, 1000), (450, 1000)), Some("slightly_more"));
        // Chance, less, and nobody at all.
        assert_eq!(name((12, 100), (10, 100)), None);
        assert_eq!(name((10, 100), (40, 100)), None);
        assert_eq!(name((0, 0), (0, 0)), None);
    }

    #[test]
    fn compares_only_with_enough_people() {
        let one = |variant: &str, count| (variant.to_owned(), (count, vec!["s".to_owned()]));
        let mut seen = Seen::new();
        seen.insert("buy".into(), [one("control", 1), one("test", 30)].into());
        let people = |test| [("control".to_owned(), 100), ("test".to_owned(), test)].into();
        let found = cards(&seen, &people(100));
        assert_eq!(found.len(), 1);
        assert_eq!(
            (&*found[0].variant, found[0].strength),
            ("test", "far_more")
        );
        assert!(cards(&seen, &people(ENOUGH - 1)).is_empty());
    }
}
