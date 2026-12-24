//! Two people changed an experiment at the same time. As in PostHog, the second change is
//! laid over the first one if both do not touch the same. For that a client sends what it
//! had loaded as `original_experiment`.

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use crate::change::{ExperimentChange, SavedLink};
use crate::record::Experiment;

/// What both have changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Clash {
    pub fields: Vec<&'static str>,
    pub metrics: Vec<String>,
}

enum Decision {
    Apply,
    /// Only the others changed it.
    Leave,
    Clash,
}

fn decide(mine: &Value, theirs: &Value, base: Option<&Value>) -> Decision {
    match base {
        _ if mine == theirs => Decision::Apply,
        Some(base) if base == theirs => Decision::Apply,
        Some(base) if base == mine => Decision::Leave,
        _ => Decision::Clash,
    }
}

/// Settings of the flag in `parameters` are shown, but not stored there.
const OF_FLAG: [&str; 6] = [
    "feature_flag_variants",
    "rollout_percentage",
    "aggregation_group_type_index",
    "feature_flag_payloads",
    "ensure_experience_continuity",
    "holdout",
];
/// What the page calculates and stores by itself.
const ESTIMATES: [&str; 2] = ["recommended_running_time", "recommended_sample_size"];

/// The same value in the same words, however it came.
fn view(field: &str, value: &Value) -> Value {
    let without = |names: &[&str]| match value {
        Value::Object(object) => {
            let kept = object.iter();
            let kept = kept.filter(|(name, _)| !names.contains(&name.as_str()));
            Value::Object(kept.map(|(k, v)| (k.clone(), v.clone())).collect())
        }
        _ => json!({}),
    };
    match field {
        "parameters" => without(&OF_FLAG),
        "running_time_calculation" => without(&ESTIMATES),
        "start_date" | "end_date" => {
            let time = value
                .as_str()
                .and_then(|text| text.parse::<DateTime<Utc>>().ok());
            time.map_or(Value::Null, |time| time.timestamp_micros().into())
        }
        _ => value.clone(),
    }
}

fn plain(metric: &Value) -> Value {
    let mut metric = metric.clone();
    if let Some(metric) = metric.as_object_mut() {
        metric.remove("fingerprint");
    }
    metric
}

/// Merges lists whose items have a key. Those without one are new.
fn lists(
    [base, theirs, mine]: [&Value; 3],
    key: fn(&Value) -> Option<String>,
    clashes: &mut Vec<String>,
) -> Vec<Value> {
    let items = |list: &Value| list.as_array().cloned().unwrap_or_default();
    let [base, theirs, mine] = [items(base), items(theirs), items(mine)];
    let find = |list: &[Value], wanted: &str| {
        let own = list
            .iter()
            .find(|item| key(item).as_deref() == Some(wanted));
        own.cloned()
    };
    let mut keys: Vec<String> = Vec::new();
    for id in theirs.iter().chain(&mine).filter_map(key) {
        if !keys.contains(&id) {
            keys.push(id);
        }
    }
    let mut merged = Vec::new();
    for id in keys {
        let [base, theirs, mine] = [&base, &theirs, &mine].map(|list| find(list, &id));
        let views = [&base, &theirs, &mine].map(|item| item.as_ref().map(plain));
        let survivor = if views[0] == views[1] || views[1] == views[2] {
            mine
        } else if views[0] == views[2] {
            theirs
        } else {
            clashes.push(id);
            continue;
        };
        merged.extend(survivor);
    }
    merged.extend(mine.into_iter().filter(|item| key(item).is_none()));
    merged
}

fn metric_key(metric: &Value) -> Option<String> {
    let id = metric["uuid"].as_str().filter(|id| !id.is_empty());
    id.map(str::to_owned)
}

fn link_key(link: &Value) -> Option<String> {
    link["id"].as_i64().map(|id| format!("saved_metric:{id}"))
}

/// Takes out of `change` what others changed meanwhile, or says what cannot be merged.
/// `links` are the shared metrics as they are now.
pub fn merge(
    change: &mut ExperimentChange,
    current: &Experiment,
    links: &Value,
    flag_version: i32,
) -> Result<(), Clash> {
    let Some(original) = change.original_experiment.take() else {
        return Err(Clash::default());
    };
    let mut clash = Clash::default();
    let now: Map<String, Value> = current.fields();
    macro_rules! fields {
        ($($name:ident $field:literal $shown:literal),* $(,)?) => {
            $(if let Some(mine) = &change.$name {
                let mine = view($field, &json!(mine));
                let theirs = view($field, &now[$field]);
                let base = original.get($shown).map(|base| view($field, base));
                match decide(&mine, &theirs, base.as_ref()) {
                    Decision::Apply => {}
                    Decision::Leave => change.$name = None,
                    Decision::Clash => clash.fields.push($shown),
                }
            })*
        };
    }
    fields!(
        name "name" "name",
        description "description" "description",
        start_date "start_date" "start_date",
        end_date "end_date" "end_date",
        parameters "parameters" "parameters",
        running_time_calculation "running_time_calculation" "running_time_calculation",
        excluded_variants "excluded_variants" "excluded_variants",
        exposure_criteria "exposure_criteria" "exposure_criteria",
        stats_config "stats_config" "stats_config",
        scheduling_config "scheduling_config" "scheduling_config",
        only_count_matured_users "only_count_matured_users" "only_count_matured_users",
        holdout_id "holdout" "holdout_id",
        conclusion "conclusion" "conclusion",
        conclusion_comment "conclusion_comment" "conclusion_comment",
        archived "archived" "archived",
        deleted "deleted" "deleted",
        tags "tags" "tags",
        notify_user_ids "notify_user_ids" "notify_user_ids",
    );
    let known_flag = original["feature_flag"]["version"].as_i64();
    if change.feature_flag.is_some() && known_flag != Some(i64::from(flag_version)) {
        clash.fields.push("feature_flag");
    }
    if !clash.fields.is_empty() {
        return Err(clash);
    }
    macro_rules! metrics {
        ($($name:ident),*) => {
            $(if let Some(mine) = &change.$name {
                let mine = mine.clone().unwrap_or_default();
                let base = &original[stringify!($name)];
                let all = [base, &current.$name, &mine];
                let merged = lists(all, metric_key, &mut clash.metrics);
                change.$name = Some(Some(merged.into()));
            })*
        };
    }
    metrics!(metrics, metrics_secondary);
    if let Some(mine) = &change.saved_metrics_ids {
        let all = [&original["saved_metrics_ids"], links, &json!(mine)];
        let merged = lists(all, link_key, &mut clash.metrics);
        let merged = merged.into_iter().filter_map(|link| {
            Some(SavedLink {
                id: link["id"].as_i64()?,
                metadata: link["metadata"].clone(),
            })
        });
        change.saved_metrics_ids = Some(Some(merged.collect()));
    }
    match clash.metrics.is_empty() {
        true => Ok(()),
        false => Err(clash),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_by_id() {
        let metric = |id: &str, name: &str| json!({"uuid": id, "name": name});
        let base = json!([metric("a", "1"), metric("b", "1"), metric("c", "1")]);
        // They changed a and removed c; I changed b, and added one.
        let theirs = json!([
            {"uuid": "a", "name": "2", "fingerprint": "x"},
            {"uuid": "b", "name": "1", "fingerprint": "x"},
        ]);
        let mine = json!([metric("a", "1"), metric("b", "3"), metric("c", "1"), {"name": "new"}]);
        let mut clashes = vec![];
        let merged = lists([&base, &theirs, &mine], metric_key, &mut clashes);
        assert!(clashes.is_empty());
        let names: Vec<&Value> = merged.iter().map(|metric| &metric["name"]).collect();
        assert_eq!(names, ["2", "3", "new"]);
        // Both changed a, and I changed what they removed.
        let mine = json!([metric("a", "5"), metric("b", "1"), metric("c", "5")]);
        lists([&base, &theirs, &mine], metric_key, &mut clashes);
        assert_eq!(clashes, ["a", "c"]);
    }

    #[test]
    fn views() {
        let time = |text: &str| view("start_date", &json!(text));
        assert_eq!(
            time("2026-01-01T00:00:00Z"),
            time("2026-01-01T01:00:00+01:00")
        );
        assert_eq!(view("end_date", &Value::Null), Value::Null);
        assert_eq!(
            view("parameters", &json!({"rollout_percentage": 5, "a": 1})),
            json!({"a": 1})
        );
        assert_eq!(view("parameters", &Value::Null), json!({}));
    }
}
