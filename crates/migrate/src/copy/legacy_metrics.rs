//! Metrics of experiments in PostHog's older forms. PostHog calculates them no more, and
//! neither do we: they become `ExperimentMetric`, as with the button "migrate" there. That one
//! drops what it does not know. Here a metric stays as it was if that would count something
//! else. The old definition stays in `converted_from`.

use serde_json::{Map, Value, json};

use super::row::sha256;
use super::tables::is_blank;
use crate::convert::{Outcome, convert_insight};

const TRENDS: &str = "ExperimentTrendsQuery";
const FUNNELS: &str = "ExperimentFunnelsQuery";
/// Holds the metric as it was at the source.
pub const FROM: &str = "converted_from";

pub fn is_legacy(metric: &Value) -> bool {
    [TRENDS, FUNNELS].iter().any(|kind| metric["kind"] == *kind)
}

/// Whether the old metric left out test accounts. The new form has that for the whole
/// experiment.
pub fn without_tests(metric: &Value) -> bool {
    let of = |name: &str| metric[name]["filterTestAccounts"] == true;
    of("count_query") || of("funnels_query")
}

fn has(value: &Value, name: &str) -> bool {
    !is_blank(&value[name])
}

/// The events and actions of a metric, without what the new form does not know.
fn nodes(series: &[Value]) -> Option<Vec<Map<String, Value>>> {
    let nodes = series.iter().map(|node| {
        let is_known = node["kind"] == "EventsNode" || node["kind"] == "ActionsNode";
        node.as_object().filter(|_| is_known).cloned()
    });
    nodes.collect()
}

/// None: nothing in the new form asks the same question.
pub fn converted(metric: &Value) -> Option<Value> {
    let mut made = if metric["kind"] == TRENDS {
        trends(metric)?
    } else if metric["kind"] == FUNNELS {
        funnel(metric)?
    } else {
        return None;
    };
    if let Some(name) = metric["name"].as_str().filter(|name| !name.is_empty()) {
        made["name"] = json!(name);
    }
    Some(made)
}

fn trends(metric: &Value) -> Option<Value> {
    let query = &metric["count_query"];
    if has(metric, "exposure_query")
        || has(query, "properties")
        || !is_blank(&query["breakdownFilter"]["breakdown"])
        || !is_blank(&query["breakdownFilter"]["breakdowns"])
        || !is_blank(&query["trendsFilter"]["formula"])
        || !is_blank(&query["trendsFilter"]["formulas"])
        || !is_blank(&query["trendsFilter"]["formulaNodes"])
    {
        return None;
    }
    let mut nodes = nodes(query["series"].as_array()?)?;
    let mut source = nodes.pop().filter(|_| nodes.is_empty())?;
    let math = source.get("math").filter(|math| !math.is_null());
    // The old engine made a sum of an average, the lowest and the highest value.
    let known = ["total", "sum", "dau", "unique_session"];
    if math.is_some_and(|math| !known.iter().any(|known| math == known)) {
        return None;
    }
    source.remove("math_property_type");
    if !source.contains_key("math") {
        source.remove("name");
    }
    Some(json!({"kind": "ExperimentMetric", "metric_type": "mean", "source": source}))
}

fn funnel(metric: &Value) -> Option<Value> {
    let query = &metric["funnels_query"];
    let filter = &query["funnelsFilter"];
    let by_group =
        query["aggregation_group_type_index"].is_number() || has(filter, "funnelAggregateByHogQL");
    if by_group
        || has(query, "properties")
        || has(filter, "exclusions")
        || !is_blank(&query["breakdownFilter"]["breakdown"])
        || !is_blank(&query["breakdownFilter"]["breakdowns"])
    {
        return None;
    }
    let mut series = nodes(query["series"].as_array()?)?;
    if series.is_empty() {
        return None;
    }
    for node in &mut series {
        node.remove("name");
    }
    let mut made = json!({"kind": "ExperimentMetric", "metric_type": "funnel", "series": series});
    if let Some(order @ ("unordered" | "strict")) = filter["funnelOrderType"].as_str() {
        made["funnel_order_type"] = json!(order);
    }
    Some(made)
}

/// The filters of an insight, from the time before there were metrics, as a metric of the next
/// form.
fn of_filters(filters: &Value) -> Option<Value> {
    let found = convert_insight(None, Some(filters));
    if found.outcome != Outcome::Ready {
        return None;
    }
    let query = found.value.get("source").unwrap_or(&found.value);
    match query["kind"].as_str()? {
        "TrendsQuery" => Some(json!({"kind": TRENDS, "count_query": query})),
        "FunnelsQuery" => Some(json!({"kind": FUNNELS, "funnels_query": query})),
        _ => None,
    }
}

/// The same at each copy, since results of each day belong to it.
fn uuid(seed: &str) -> String {
    let hash = sha256(seed);
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

/// What became of the metrics of an experiment.
#[derive(Debug, Default)]
pub struct Metrics {
    pub list: Vec<Value>,
    pub converted: usize,
    /// Those that stay as they were and give no result.
    pub stay: usize,
}

impl Metrics {
    /// `seed` names the list.
    pub fn read(list: &[Value], seed: &str) -> Self {
        let mut all = Self::default();
        for (n, old) in list.iter().enumerate() {
            let new = is_legacy(old).then(|| converted(old)).flatten();
            all.add(old.clone(), new, &format!("{seed}:{n}"));
        }
        all
    }

    /// From the time before there were metrics: `{"name", "filters"}`.
    pub fn oldest<'a>(list: impl Iterator<Item = &'a Value>, seed: &str) -> Self {
        let mut all = Self::default();
        for (n, old) in list.enumerate() {
            let filters = &old["filters"];
            let has_series = ["events", "actions"].iter().any(|name| has(filters, name));
            if !has_series {
                continue;
            }
            let mut new = of_filters(filters).and_then(|metric| converted(&metric));
            if let (Some(new), Some(name)) = (&mut new, old["name"].as_str())
                && !name.is_empty()
            {
                new["name"] = json!(name);
            }
            // As an old metric it has a note on the page if it stays.
            let kind = if filters["insight"] == "FUNNELS" {
                FUNNELS
            } else {
                TRENDS
            };
            let before = json!({"kind": kind, "name": old["name"], "filters": filters});
            all.add(before, new, &format!("{seed}:{n}"));
        }
        all
    }

    fn add(&mut self, old: Value, new: Option<Value>, seed: &str) {
        let new = new.filter(app_experiments::knows_metric);
        let mut metric = match new {
            Some(mut new) => {
                self.converted += 1;
                new[FROM] = old.clone();
                new
            }
            None => {
                self.stay += usize::from(!app_experiments::knows_metric(&old));
                old.clone()
            }
        };
        if let Some(metric) = metric.as_object_mut() {
            let known = old.get("uuid").filter(|uuid| uuid.is_string()).cloned();
            metric.insert("uuid".into(), known.unwrap_or_else(|| json!(uuid(seed))));
        }
        self.list.push(metric);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `posthog` was made by PostHog's own code, see `generate.py` next to the file.
    #[test]
    fn converts_as_posthog_does_or_not_at_all() {
        let file = include_str!("../../../../fixtures/migration/experiments/metrics.json");
        let cases: Vec<Value> = serde_json::from_str(file).unwrap_or_default();
        assert_eq!(cases.len(), 22);
        for case in &cases {
            let ours = converted(&case["old"]);
            let name = &case["name"];
            match case["ours"].as_str().unwrap_or_default() {
                "stays" => assert_eq!(ours, None, "{name}"),
                rule => {
                    let mut ours = ours.unwrap_or_default();
                    assert!(app_experiments::knows_metric(&ours), "{name}: {ours}");
                    if let Some(more) = rule.strip_prefix("same and ") {
                        let ours = ours.as_object_mut().and_then(|ours| ours.remove(more));
                        assert!(ours.is_some(), "{name}");
                    }
                    assert_eq!(ours, case["posthog"], "{name}");
                }
            }
        }
    }

    #[test]
    fn the_old_definition_stays_next_to_the_new_one() {
        let old = json!({"kind": TRENDS, "name": "Buys",
            "count_query": {"series": [{"kind": "EventsNode", "event": "purchase"}]}});
        let odd = json!({"kind": TRENDS, "count_query": {"series": []}});
        let made = Metrics::read(&[old.clone(), odd.clone()], "4:primary");
        assert_eq!((made.converted, made.stay), (1, 1));
        assert_eq!(made.list[0][FROM], old);
        assert_eq!(made.list[1]["kind"], TRENDS);
        assert_eq!(made.list[1]["count_query"], odd["count_query"]);
        let again = Metrics::read(&[old, odd], "4:primary");
        assert_eq!(again.list, made.list);
        assert_ne!(made.list[0]["uuid"], made.list[1]["uuid"]);
    }

    #[test]
    fn filters_of_an_insight_become_a_metric() {
        let old = json!({"name": "Checkout", "filters": {"insight": "FUNNELS", "events": [
            {"id": "$pageview", "type": "events", "order": 0},
            {"id": "purchase", "type": "events", "order": 1}]}});
        let empty = json!({"name": "", "filters": {}});
        let made = Metrics::oldest([&old, &empty].into_iter(), "5:primary");
        assert_eq!((made.list.len(), made.converted), (1, 1), "{:?}", made.list);
        assert_eq!(made.list[0]["metric_type"], "funnel");
        assert_eq!(made.list[0]["name"], "Checkout");
        assert_eq!(made.list[0][FROM]["filters"], old["filters"]);
        // One that cannot be converted is still there, for the note on the page.
        let paths =
            json!({"name": "Ways", "filters": {"insight": "PATHS", "events": [{"id": "a"}]}});
        let made = Metrics::oldest([&paths].into_iter(), "5:secondary");
        assert_eq!((made.converted, made.stay), (0, 1));
        assert!(is_legacy(&made.list[0]));
        assert_eq!(made.list[0]["filters"], paths["filters"]);
    }
}
