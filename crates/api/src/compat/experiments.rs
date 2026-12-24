//! Experiments: results as one run of all metrics, experiments made from versions of a prompt,
//! and what to know before one is made.

use axum::http::{Method, StatusCode};
use chrono::Utc;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Answer, Asked, encoded, invalid, only, refuse, rows};

type Refused = Box<axum::response::Response>;

/// Of events that are read before an experiment is made.
const DAYS: u32 = 14;
const LIBS: usize = 10;

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    /// Calculates all metrics again.
    Run(String),
    /// The results, from a run that has an id or none.
    Results(String, Option<String>),
    Templates,
    FromPrompt,
    Setup,
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    let ["experiments", rest @ ..] = rest else {
        return None;
    };
    Some(match (method.as_str(), rest) {
        ("GET", ["prompt_templates"]) => Plan::Templates,
        ("POST", ["create_from_prompt"]) => Plan::FromPrompt,
        ("POST", ["setup_context"]) => Plan::Setup,
        ("POST", [id, "metrics_recalculation"]) => Plan::Run((*id).into()),
        ("GET", [id, "metrics_recalculation", "latest"]) => Plan::Results((*id).into(), None),
        ("GET", [id, "metrics_recalculation", run]) => {
            Plan::Results((*id).into(), Some((*run).into()))
        }
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let base = format!("/api/projects/{team}");
    match plan {
        Plan::Run(id) => {
            let mut done = results(asked, team, &id, true).await?;
            if let Some(done) = done.as_object_mut() {
                // Whoever starts a run reads its results with the next request, as at PostHog.
                for name in ["results", "metric_retries", "active_run", "result_source"] {
                    done.remove(name);
                }
                done.insert("is_existing".into(), false.into());
            }
            Ok(done)
        }
        Plan::Results(id, run) => {
            let run = match run {
                Some(run) => {
                    let run = run.parse::<Uuid>().map_err(|_| super::not_found())?;
                    Some(run.to_string())
                }
                None => None,
            };
            let mut found = results(asked, team, &id, false).await?;
            if let Some(run) = run {
                found["id"] = run.into();
            }
            Ok(found)
        }
        Plan::Templates => {
            asked.get(&format!("{base}/experiments?limit=1")).await?;
            let templates = TEMPLATES.iter().map(
                |(key, label, about, _)| json!({"key": key, "label": label, "description": about}),
            );
            Ok(templates.collect())
        }
        Plan::FromPrompt => from_prompt(asked, &base).await,
        Plan::Setup => setup(asked, team).await,
    }
}

/// All metrics of an experiment, the first ones first. Shared ones have theirs in `query`.
fn metrics(experiment: &Value) -> Vec<&Value> {
    let lists = ["metrics", "metrics_secondary"];
    let own = lists.iter().flat_map(|name| experiment[*name].as_array());
    let shared = experiment["saved_metrics"].as_array().into_iter().flatten();
    let shared = shared.map(|one| &one["query"]);
    let all = own.flatten().chain(shared);
    all.filter(|metric| metric.is_object()).collect()
}

/// Here metrics are calculated when somebody asks, so each run is over with its answer.
/// `is_new`: does not take results that are kept.
async fn results(asked: &Asked, team: &str, id: &str, is_new: bool) -> Answer {
    let experiment = asked
        .get(&format!("/api/projects/{team}/experiments/{id}"))
        .await?;
    if experiment["start_date"].is_null() {
        let detail = "The experiment has not started, so there is nothing to calculate.";
        return Err(refuse(StatusCode::BAD_REQUEST, "invalid_input", detail));
    }
    let start = Utc::now();
    let path = format!("/api/environments/{team}/query/");
    let refresh = if is_new { "force_blocking" } else { "blocking" };
    let (mut results, mut errors) = (vec![], serde_json::Map::new());
    let mut latest = None;
    for metric in metrics(&experiment) {
        let node = json!({"kind": "ExperimentQuery", "experiment_id": experiment["id"],
            "metric": metric});
        let answer = asked.post(&path, json!({"query": node, "refresh": refresh}));
        let (status, result, error) = match answer.await {
            Ok(mut answer) => {
                latest = latest.max(answer["last_refresh"].as_str().map(str::to_owned));
                let result = answer["results"].take();
                ("completed", result, None)
            }
            Err(why) => {
                let why = super::query::detail(*why).await;
                ("failed", Value::Null, Some(why))
            }
        };
        if let Some(message) = &error {
            let key = metric["uuid"].as_str().unwrap_or_default();
            let error = json!({"step": "calculation", "message": message, "retriable": true});
            errors.insert(key.to_owned(), error);
        }
        results.push(json!({
            "configuration_status": "current",
            "metric_uuid": metric["uuid"],
            "metric_name": metric["name"],
            "status": status,
            "result": result,
            "error_message": error,
        }));
    }
    let failed = results
        .iter()
        .filter(|one| one["status"] == "failed")
        .count();
    Ok(json!({
        "id": Uuid::now_v7(),
        "experiment_id": experiment["id"],
        "status": "completed",
        "total_metrics": results.len(),
        "completed_metrics": results.len() - failed,
        "failed_metrics": failed,
        "metric_errors": errors,
        "metric_retries": {},
        "created_at": start,
        "started_at": start,
        "completed_at": Utc::now(),
        "query_to": latest,
        "results": results,
        "active_run": null,
        "result_source": "recalculation",
    }))
}

/// Key, name, what it says, and the property of `$ai_generation` that is summed up.
static TEMPLATES: [(&str, &str, &str, &str); 2] = [
    (
        "cost",
        "Cost",
        "Compares LLM cost per user across prompt versions.",
        "$ai_total_cost_usd",
    ),
    (
        "latency",
        "Latency",
        "Compares LLM response time per user across prompt versions.",
        "$ai_latency",
    ),
];

async fn from_prompt(asked: &Asked, base: &str) -> Answer {
    let body = &asked.body;
    let name = body["prompt_name"].as_str().unwrap_or_default();
    if name.is_empty() {
        return Err(invalid("prompt_name", "The name of a prompt is needed."));
    }
    let experiment = experiment_of(body).map_err(|(attr, why)| invalid(attr, why))?;
    // It says which version is not there.
    for version in body["versions"].as_array().into_iter().flatten() {
        let path = format!(
            "{base}/llm_prompts/name/{}/?version={version}",
            encoded(name)
        );
        asked.get(&format!("{path}&resolve=false")).await?;
    }
    asked.post(&format!("{base}/experiments"), experiment).await
}

/// One variant for each version of a prompt, which says in its payload which one it is.
fn experiment_of(body: &Value) -> Result<Value, (&'static str, &'static str)> {
    let prompt = body["prompt_name"].as_str().unwrap_or_default();
    let versions = body["versions"].as_array().into_iter().flatten();
    let versions: Option<Vec<u64>> = versions.map(Value::as_u64).collect();
    let versions = versions.unwrap_or_default();
    let is_twice = |(at, one): (usize, &u64)| versions[..at].contains(one);
    if !(2..=10).contains(&versions.len()) || versions.iter().enumerate().any(is_twice) {
        return Err(("versions", "Give 2 to 10 different versions."));
    }
    let templates = body["templates"].as_array().into_iter().flatten();
    let templates = templates.map(|key| TEMPLATES.iter().find(|one| *key == *one.0));
    let templates: Option<Vec<_>> = templates.collect();
    let templates = templates.filter(|all| !all.is_empty());
    let templates = templates.ok_or((
        "templates",
        "Use cost and latency. A rate of passed evaluations is not there.",
    ))?;

    let share = 100 / versions.len();
    let (mut variants, mut payloads) = (vec![], serde_json::Map::new());
    for (index, version) in versions.iter().enumerate() {
        let key = match index {
            0 => "control".to_owned(),
            1 if versions.len() == 2 => "test".to_owned(),
            index => format!("test-{index}"),
        };
        // The first gets what is left of 100.
        let share = if index == 0 {
            100 - share * (versions.len() - 1)
        } else {
            share
        };
        variants.push(json!({"key": key, "name": format!("v{version}"),
            "rollout_percentage": share}));
        let payload = json!({"prompt_name": prompt, "prompt_version": version});
        payloads.insert(key, payload.to_string().into());
    }
    let metrics = templates.iter().map(|(_, label, _, property)| {
        json!({
            "kind": "ExperimentMetric",
            "metric_type": "mean",
            "uuid": Uuid::new_v4(),
            "name": label,
            "goal": "decrease",
            "source": {"kind": "EventsNode", "event": "$ai_generation", "math": "sum",
                "math_property": property, "properties": [{"key": "$ai_prompt_name",
                    "type": "event", "operator": "exact", "value": prompt}]},
        })
    });
    let metrics: Vec<_> = metrics.collect();
    let numbers: Vec<_> = versions.iter().map(|one| format!("v{one}")).collect();
    let keys: Vec<_> = templates.iter().map(|one| one.0).collect();
    let usual = format!("{prompt}: {} ({})", numbers.join(", "), keys.join(", "));
    let text = |name: &str| body[name].as_str().filter(|text| !text.is_empty());
    let name = text("name").unwrap_or(&usual);
    let slug = slug(&usual);
    Ok(json!({
        "name": name,
        "description": text("description").unwrap_or_default(),
        "feature_flag_key": text("feature_flag_key").unwrap_or(&slug),
        "feature_flag": {"filters": {
            "multivariate": {"variants": variants},
            "groups": [{"properties": [], "rollout_percentage": 100}],
            "payloads": payloads,
        }},
        "parameters": {"prompt_metadata": {"name": prompt, "templates": keys,
            "versions": versions}},
        "metrics": metrics,
        // The first call with the prompt can come later.
        "allow_unknown_events": true,
    }))
}

fn slug(name: &str) -> String {
    let letters = name
        .chars()
        .map(|letter| match letter.is_ascii_alphanumeric() {
            true => letter.to_ascii_lowercase(),
            false => ' ',
        });
    let letters: String = letters.collect();
    let words: Vec<_> = letters.split_whitespace().collect();
    words.join("-").chars().take(200).collect()
}

/// The facts for a new experiment. A part that fails does not take the others along.
async fn setup(asked: &Asked, team: &str) -> Answer {
    let body = &asked.body;
    let text = |name: &str| body[name].as_str().filter(|text| !text.is_empty());
    let (target, metric) = (text("target_event"), text("metric_event"));
    let url = text("target_url_contains");
    if url.is_some() && target != Some("$pageview") {
        let detail = "This needs $pageview as target_event.";
        return Err(invalid("target_url_contains", detail));
    }
    if metric.is_some() && metric == target {
        return Err(invalid("metric_event", "This must be another event."));
    }
    let base = format!("/api/projects/{team}");
    let place = asked.get(&format!("/api/environments/{team}/")).await?;
    // Whoever may not see experiments gets nothing.
    let limit = body["previous_experiments_limit"].as_u64().unwrap_or(10);
    let path = format!("{base}/experiments?limit={}", limit.clamp(1, 50));
    let previous = rows(asked.get(&path).await?);

    let is_filtered = place["settings"]["test_account_filters_default_checked"] != false;
    let surface = async {
        match target {
            Some(event) => Some(target_surface(asked, team, event, url, is_filtered).await),
            None => None,
        }
    };
    let candidate = async {
        match metric {
            Some(event) => {
                let target = target.map(|target| (target, url));
                Some(candidate_metric(asked, team, event, target, is_filtered).await)
            }
            None => None,
        }
    };
    let shared = format!("{base}/experiment_saved_metrics");
    let (sdks, surface, candidate, shared) = tokio::join!(
        sdk_profile(asked, team),
        surface,
        candidate,
        asked.all(&shared),
    );
    let shared = shared.map(|all| {
        let limit = body["shared_metrics_limit"].as_u64().unwrap_or(10);
        shared_metrics(&all, metric, limit.clamp(1, 50) as usize)
    });
    Ok(json!({
        "team_defaults": section(Some(Ok(team_defaults(&place, is_filtered)))).await,
        "sdk_profile": section(Some(sdks)).await,
        "target_surface": section(surface).await,
        "candidate_metric": section(candidate).await,
        "previous_experiments": section(Some(Ok(previous_experiments(&previous)))).await,
        "shared_metrics": section(Some(shared)).await,
    }))
}

async fn section(data: Option<Answer>) -> Value {
    match data {
        None => json!({"status": "skipped", "data": null}),
        Some(Ok(data)) => json!({"status": "ok", "data": data}),
        Some(Err(why)) => {
            let why = super::query::detail(*why).await;
            json!({"status": "error", "data": null, "detail": why})
        }
    }
}

fn team_defaults(place: &Value, is_filtered: bool) -> Value {
    let settings = &place["settings"];
    let is_on = |name: &str| settings[name] == true;
    json!({
        "stats_method": settings["default_experiment_stats_method"],
        "confidence_level": settings["default_experiment_confidence_level"],
        "minimum_detectable_effect": null,
        "product_default_minimum_detectable_effect": 30,
        "product_default_stats_method": "bayesian",
        "product_default_confidence_level": 0.95,
        "only_count_matured_users": is_on("default_only_count_matured_users"),
        "cuped_enabled": false,
        "sequential_testing_enabled": false,
        "flags_persistence_default": is_on("flags_persistence_default"),
        "test_account_filter_count": place["test_account_filters"].as_array().map_or(0, Vec::len),
        "new_experiments_filter_test_accounts": is_filtered,
        "default_exposure_event": "$feature_flag_called",
    })
}

/// Where a library runs.
fn category(lib: &str) -> &'static str {
    match lib {
        "web" | "js" => "web",
        "posthog-ios" | "posthog-android" | "posthog-react-native" | "posthog-flutter" => "mobile",
        "posthog-node" | "posthog-edge" | "posthog-python" | "posthog-ruby" | "posthog-php"
        | "posthog-go" | "posthog-java" | "posthog-server" | "posthog-dotnet"
        | "posthog-elixir" | "posthog-rs" => "server",
        _ => "other",
    }
}

/// `None` if there is nothing to divide by.
fn share(part: &Value, all: &Value) -> Option<f64> {
    let (part, all) = (part.as_f64()?, all.as_f64()?);
    (all > 0.0).then(|| part / all)
}

fn lib_of(row: &[Value]) -> (Value, &'static str) {
    let lib = row.first().cloned().unwrap_or_default();
    let category = category(lib.as_str().unwrap_or_default());
    (lib, category)
}

async fn sdk_profile(asked: &Asked, team: &str) -> Answer {
    let none = json!({});
    let calls = "event = '$feature_flag_called' AND timestamp > now() - INTERVAL 14 DAY
        AND toString(properties.$feature_flag_response) NOT IN ('true', 'false')";
    let query = format!(
        "SELECT properties.$lib AS lib, count() AS calls, uniq(distinct_id),
             countIf(notEmpty(toString(properties.$device_id))),
             countIf(toString(properties.locally_evaluated) = 'true'),
             countIf(toString(properties.locally_evaluated) IN ('true', 'false')),
             countIf(toString(properties.$is_identified) = 'false'),
             countIf(toString(properties.$is_identified) IN ('true', 'false'))
         FROM events WHERE {calls} GROUP BY lib ORDER BY calls DESC LIMIT {}",
        LIBS + 1
    );
    let libs = asked.sql(team, &query, none.clone(), none.clone()).await?;
    let query = format!(
        "SELECT properties.$feature_flag AS flag, groupUniqArray(toString(properties.$lib))
         FROM events WHERE {calls} GROUP BY flag LIMIT 5000"
    );
    let flags = asked.sql(team, &query, none.clone(), none.clone()).await?;
    let is_on_both = |row: &&Vec<Value>| {
        let libs = row.get(1).and_then(Value::as_array).into_iter().flatten();
        let places: Vec<_> = libs.filter_map(Value::as_str).map(category).collect();
        places.contains(&"web") && places.contains(&"server")
    };
    let both = flags.iter().filter(is_on_both).count();
    let any = match libs.is_empty() {
        true => {
            let query = "SELECT properties.$lib AS lib, count() AS sent, uniq(distinct_id)
                FROM events WHERE timestamp > now() - INTERVAL 1 DAY
                GROUP BY lib ORDER BY sent DESC LIMIT 11";
            Some(asked.sql(team, query, none.clone(), none).await?)
        }
        false => None,
    };
    let is_cut = |list: &[Vec<Value>]| list.len() > LIBS;
    let cell = |row: &[Value], at: usize| row.get(at).cloned().unwrap_or_default();
    let shown = libs.iter().take(LIBS).map(|row| {
        let (lib, category) = lib_of(row);
        json!({
            "lib": lib,
            "category": category,
            "calls": cell(row, 1),
            "distinct_ids": cell(row, 2),
            "device_id_share": share(&cell(row, 3), &cell(row, 1)),
            "locally_evaluated_share": share(&cell(row, 4), &cell(row, 5)),
            "anonymous_share": share(&cell(row, 6), &cell(row, 7)),
        })
    });
    let seen = any.as_ref().map(|any| {
        let seen = any.iter().take(LIBS).map(|row| {
            let (lib, category) = lib_of(row);
            json!({"lib": lib, "category": category, "events": cell(row, 1),
                "distinct_ids": cell(row, 2)})
        });
        seen.collect::<Vec<_>>()
    });
    Ok(json!({
        "window_days": DAYS,
        "source_event": "$feature_flag_called",
        "computed_at": Utc::now(),
        "libs": shown.collect::<Vec<_>>(),
        "libs_truncated": is_cut(&libs),
        "flags_seen": flags.len(),
        "flags_evaluated_on_server_and_web": both,
        "evaluated_on_server_and_web": both > 0,
        "libs_on_any_event": seen,
        "libs_on_any_event_truncated": any.as_deref().is_some_and(is_cut),
    }))
}

fn filters(properties: &Value, is_filtered: bool) -> Value {
    let properties = match properties.is_array() {
        true => properties.clone(),
        false => json!([]),
    };
    json!({"properties": properties, "filterTestAccounts": is_filtered})
}

async fn target_surface(
    asked: &Asked,
    team: &str,
    event: &str,
    url: Option<&str>,
    is_filtered: bool,
) -> Answer {
    let numbers = "count(), uniq(person_id) AS people,
        countIf(notEmpty(toString(properties.$device_id))),
        uniqIf(distinct_id, toString(properties.$is_identified) = 'false'),
        uniqIf(distinct_id, toString(properties.$is_identified) IN ('true', 'false'))";
    let from = "FROM events WHERE event = {event} AND timestamp > now() - INTERVAL 14 DAY
        AND positionCaseInsensitive(coalesce(toString(properties.$current_url), ''), {url}) > 0
        AND {filters}";
    // Every text has the empty one at its start.
    let values = json!({"event": event, "url": url.unwrap_or_default()});
    let filters = filters(&asked.body["target_properties"], is_filtered);
    let query = format!("SELECT {numbers} {from}");
    let all = asked.sql(team, &query, values.clone(), filters.clone());
    let query = format!(
        "SELECT properties.$lib AS lib, {numbers} {from} GROUP BY lib ORDER BY people DESC LIMIT 6"
    );
    let libs = asked.sql(team, &query, values, filters);
    let (all, libs) = tokio::try_join!(all, libs)?;
    let all = all.into_iter().next().unwrap_or_default();
    let cell = |row: &[Value], at: usize| row.get(at).cloned().unwrap_or_default();
    let shown = libs.iter().take(5).map(|row| {
        let (lib, category) = lib_of(row);
        json!({
            "lib": lib,
            "category": category,
            "unique_persons": cell(row, 2),
            "anonymous_share": share(&cell(row, 4), &cell(row, 5)),
            "device_id_share": share(&cell(row, 3), &cell(row, 1)),
        })
    });
    let people = cell(&all, 1).as_f64().unwrap_or(0.0);
    Ok(json!({
        "window_days": DAYS,
        "source_event": event,
        "target_url_contains": url,
        "target_properties": asked.body["target_properties"].as_array().cloned()
            .unwrap_or_default(),
        "computed_at": Utc::now(),
        "test_accounts_filtered": is_filtered,
        "unique_persons": cell(&all, 1),
        "exposures_per_day_estimate": people / f64::from(DAYS),
        "libs": shown.collect::<Vec<_>>(),
        "libs_truncated": libs.len() > 5,
        "anonymous_share": share(&cell(&all, 3), &cell(&all, 4)),
        "device_id_share": share(&cell(&all, 2), &cell(&all, 0)),
    }))
}

/// `target`: the event before it, and what its address has in it.
async fn candidate_metric(
    asked: &Asked,
    team: &str,
    event: &str,
    target: Option<(&str, Option<&str>)>,
    is_filtered: bool,
) -> Answer {
    let own = &asked.body["metric_properties"];
    let mut out = json!({
        "window_days": DAYS,
        "source_event": event,
        "metric_properties": own.as_array().cloned().unwrap_or_default(),
        "target_event": target.map(|target| target.0),
        "computed_at": Utc::now(),
        "test_accounts_filtered": is_filtered,
    });
    let Some((target, url)) = target else {
        let query = "SELECT count(), uniq(person_id) FROM events
            WHERE event = {event} AND timestamp > now() - INTERVAL 14 DAY AND {filters}";
        let values = json!({"event": event});
        let found = asked.sql(team, query, values, filters(own, is_filtered));
        let found = found.await?.into_iter().next().unwrap_or_default();
        out["event_volume"] = found.first().cloned().unwrap_or_default();
        out["unique_persons"] = found.get(1).cloned().unwrap_or_default();
        out["note"] =
            "Without target_event there is no baseline, only how often it happens.".into();
        return Ok(out);
    };
    let mut before = asked.body["target_properties"].as_array().cloned();
    if let Some(url) = url {
        before
            .get_or_insert_default()
            .push(json!({"key": "$current_url", "type": "event",
            "operator": "icontains", "value": url}));
    }
    let step = |event: &str, properties: &Value| json!({"kind": "EventsNode", "event": event, "properties": properties});
    let query = json!({
        "kind": "FunnelsQuery",
        "series": [step(target, &json!(before.unwrap_or_default())),
            step(event, &out["metric_properties"])],
        "dateRange": {"date_from": format!("-{DAYS}d")},
        "filterTestAccounts": is_filtered,
        "funnelsFilter": {"funnelVizType": "steps", "funnelOrderType": "ordered",
            "funnelWindowInterval": DAYS, "funnelWindowIntervalUnit": "day"},
    });
    let path = format!("/api/environments/{team}/query/");
    let steps = asked.post(&path, json!({"query": query})).await?;
    let count = |step: usize| steps["results"][step]["count"].as_u64().unwrap_or(0);
    let (reached, converted) = (count(0), count(1));
    out["persons_reached"] = reached.into();
    out["persons_converted"] = converted.into();
    out["conversion_rate"] = json!(share(&json!(converted), &json!(reached)));
    out["funnel_baseline_stats"] = json!({"number_of_samples": reached, "sum": converted,
        "step_counts": [converted]});
    out["note"] = "Counts people who did the metric event after the target event within 14 days. \
        For a mean, ask with SQL for the sum and the sum of squares per person."
        .into();
    Ok(out)
}

/// The names of events and the ids of actions anywhere in a metric.
fn parts(metric: &Value, events: &mut Vec<String>, actions: &mut Vec<i64>) {
    match metric {
        Value::Object(fields) => {
            match (metric["kind"].as_str(), &metric["event"], &metric["id"]) {
                (Some("EventsNode"), Value::String(event), _) => {
                    if !events.contains(event) {
                        events.push(event.clone());
                    }
                }
                (Some("ActionsNode"), _, id) => {
                    let id = id.as_i64().filter(|id| !actions.contains(id));
                    actions.extend(id);
                }
                _ => {}
            }
            for field in fields.values() {
                parts(field, events, actions);
            }
        }
        Value::Array(list) => list.iter().for_each(|one| parts(one, events, actions)),
        _ => {}
    }
}

fn previous_experiments(all: &[Value]) -> Value {
    let shown = all.iter().map(|one| {
        let filters = &one["feature_flag"]["filters"];
        let variants = filters["multivariate"]["variants"].as_array();
        let shares = variants.into_iter().flatten();
        let shares: Vec<_> = shares
            .map(|one| one["rollout_percentage"].as_f64())
            .collect();
        let is_even = shares.windows(2).all(|two| match (two[0], two[1]) {
            (Some(one), Some(other)) => (one - other).abs() <= 1.0,
            _ => false,
        });
        let (mut events, mut actions) = (vec![], vec![]);
        parts(&one["metrics"], &mut events, &mut actions);
        let count = |name: &str| one[name].as_array().map_or(0, Vec::len);
        let kinds = one["metrics"].as_array().into_iter().flatten();
        let kinds: Vec<_> = kinds.map(|metric| metric["metric_type"].clone()).collect();
        let exposure = &one["exposure_criteria"];
        let mut out = only(
            one,
            &[
                "id",
                "name",
                "created_at",
                "start_date",
                "end_date",
                "conclusion",
                "feature_flag_key",
            ],
        );
        let more = json!({
            "state": one["status"],
            "variant_count": shares.len(),
            "split_even": is_even,
            "rollout_percentage": filters["groups"][0]["rollout_percentage"],
            "multiple_variant_handling": exposure["multiple_variant_handling"].as_str()
                .unwrap_or("exclude"),
            "multiple_variant_handling_set": !exposure["multiple_variant_handling"].is_null(),
            "ensure_experience_continuity":
                one["feature_flag"]["ensure_experience_continuity"] == true,
            "group_aggregation": !filters["aggregation_group_type_index"].is_null(),
            "custom_exposure_event": exposure["exposure_config"]["event"],
            "custom_exposure_action_id": exposure["exposure_config"]["id"],
            "filter_test_accounts": exposure["filterTestAccounts"] == true,
            "primary_metric_count": count("metrics"),
            "secondary_metric_count": count("metrics_secondary"),
            "shared_metric_count": count("saved_metrics"),
            "primary_metric_types": kinds,
            "primary_metric_events": events,
            "primary_metric_action_ids": actions,
            "minimum_detectable_effect":
                one["running_time_calculation"]["minimum_detectable_effect"],
            "stats_method": one["stats_config"]["method"].as_str().unwrap_or("bayesian"),
            "has_holdout": !one["holdout_id"].is_null(),
            // Results are calculated when somebody asks for them.
            "outcome": null,
        });
        if let Value::Object(more) = more {
            out.extend(more);
        }
        Value::Object(out)
    });
    let shown: Vec<_> = shown.collect();
    let count = |is_it: &dyn Fn(&Value) -> bool| shown.iter().filter(|one| is_it(one)).count();
    let launched = count(&|one| !one["start_date"].is_null());
    json!({
        "summary": {
            "total": shown.len(),
            "launched": launched,
            "launched_without_results": launched,
            "launched_with_unknown_analyzed_exposures": launched,
            "launched_with_zero_analyzed_exposures": 0,
            "launched_with_under_100_analyzed_exposures": 0,
            "using_persistence": count(&|one| one["ensure_experience_continuity"] == true),
            "using_custom_exposure": count(&|one| {
                !one["custom_exposure_event"].is_null()
                    || !one["custom_exposure_action_id"].is_null()
            }),
            "using_uneven_split": count(&|one| one["split_even"] == false),
        },
        "experiments": shown,
    })
}

fn shared_metrics(all: &[Value], event: Option<&str>, limit: usize) -> Value {
    let metrics = all.iter().map(|one| {
        let (mut events, mut actions) = (vec![], vec![]);
        parts(&one["query"], &mut events, &mut actions);
        let matches = event.map(|event| events.iter().any(|own| own == event));
        let used = one["linked_experiments"].as_array().map_or(0, Vec::len);
        let shown = json!({
            "id": one["id"],
            "name": one["name"],
            "metric_type": one["query"]["metric_type"],
            "events": events,
            "action_ids": actions,
            "used_in_experiments": used,
            "matches_metric_event": matches,
        });
        (matches == Some(true), used, shown)
    });
    let mut metrics: Vec<_> = metrics.collect();
    metrics.sort_by_key(|(matches, used, _)| std::cmp::Reverse((*matches, *used)));
    let metrics = metrics.into_iter().take(limit).map(|one| one.2);
    json!({
        "metric_event": event,
        "metric_event_match_truncated": false,
        "metrics": metrics.collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_from_versions_of_a_prompt() {
        let body = json!({"prompt_name": "Support bot", "versions": [3, 5, 6],
            "templates": ["cost", "latency"]});
        let made = experiment_of(&body).unwrap_or_default();
        assert_eq!(made["name"], "Support bot: v3, v5, v6 (cost, latency)");
        assert_eq!(
            made["feature_flag_key"],
            "support-bot-v3-v5-v6-cost-latency"
        );
        let filters = &made["feature_flag"]["filters"];
        let variants = filters["multivariate"]["variants"].as_array();
        let variants = variants.into_iter().flatten();
        let shares = variants.filter_map(|one| one["rollout_percentage"].as_u64());
        assert_eq!(shares.sum::<u64>(), 100);
        let payload = filters["payloads"]["test-2"].as_str().unwrap_or_default();
        let payload: Value = serde_json::from_str(payload).unwrap_or_default();
        assert_eq!(
            payload,
            json!({"prompt_name": "Support bot", "prompt_version": 6})
        );
        assert_eq!(made["metrics"][1]["source"]["math_property"], "$ai_latency");
        for wrong in [
            json!({"versions": [1], "templates": ["cost"]}),
            json!({"versions": [1, 1], "templates": ["cost"]}),
            json!({"versions": [1, 2], "templates": []}),
            json!({"versions": [1, 2], "templates": ["eval_pass_rate"]}),
            json!({"versions": [1, "2"], "templates": ["cost"]}),
        ] {
            assert!(experiment_of(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn knows_all_metrics() {
        let node = |event: &str| json!({"kind": "EventsNode", "event": event});
        let one = json!({"metrics": [{"source": node("a")}], "metrics_secondary": [],
            "saved_metrics": [{"id": 1, "query": {"series": [node("b"), node("a"),
                {"kind": "ActionsNode", "id": 7}]}}]});
        assert_eq!(metrics(&one).len(), 2);
        let (mut events, mut actions) = (vec![], vec![]);
        parts(&one, &mut events, &mut actions);
        events.sort();
        assert_eq!(
            (events, actions),
            (vec!["a".to_owned(), "b".to_owned()], vec![7])
        );
        let shared = [
            json!({"id": 1, "query": {"source": node("x")}, "linked_experiments": [{}, {}]}),
            json!({"id": 2, "query": {"source": node("y")}, "linked_experiments": []}),
        ];
        assert_eq!(shared_metrics(&shared, None, 5)["metrics"][0]["id"], 1);
        assert_eq!(shared_metrics(&shared, Some("y"), 5)["metrics"][0]["id"], 2);
    }

    #[test]
    fn sums_up_earlier_ones() {
        let variants = json!([{"rollout_percentage": 90}, {"rollout_percentage": 10}]);
        let one = json!({"id": 1, "status": "running", "start_date": "2026-01-01T00:00:00Z",
            "feature_flag": {"filters": {"multivariate": {"variants": variants}}}});
        let found = previous_experiments(&[one, json!({"id": 2, "status": "draft"})]);
        assert_eq!(found["summary"]["launched"], 1);
        assert_eq!(found["summary"]["using_uneven_split"], 1);
        assert_eq!(found["experiments"][0]["variant_count"], 2);
    }
}
