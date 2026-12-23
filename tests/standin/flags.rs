//! `/flags/`, `/decide/` and the definitions for local evaluation, as in
//! docs/compat/sdk/flags.md. Left out: cohorts, holdouts, dependencies, experience
//! continuity and most operators; a flag that needs one is reported as failed.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use app_tests::flag_hash;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{OriginalUri, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

use crate::{Failure, Shared, capture, query, web};

const FRESH: Duration = Duration::from_secs(2);

pub struct Team {
    pub id: i64,
    pub token: String,
    pub replay: bool,
    flags: Vec<Flag>,
    /// Name to index.
    groups: Map<String, Value>,
}

#[derive(sqlx::FromRow)]
struct Flag {
    id: i64,
    key: String,
    active: bool,
    version: i32,
    filters: sqlx::types::Json<Value>,
}

/// Old values are used while Postgres is away.
#[derive(Default)]
pub struct Cache(Mutex<HashMap<String, (Instant, Arc<Team>)>>);

pub async fn team(app: &Shared, token: &str) -> Result<Option<Arc<Team>>> {
    let cached = {
        let cache = app.flags.0.lock().unwrap_or_else(PoisonError::into_inner);
        cache.get(token).cloned()
    };
    if let Some((at, team)) = &cached
        && at.elapsed() < FRESH
    {
        return Ok(Some(team.clone()));
    }
    match (load(app, token).await, cached) {
        (Ok(Some(team)), _) => {
            let team = Arc::new(team);
            let mut cache = app.flags.0.lock().unwrap_or_else(PoisonError::into_inner);
            cache.insert(token.into(), (Instant::now(), team.clone()));
            Ok(Some(team))
        }
        (Ok(None), _) => Ok(None),
        (Err(_), Some((_, team))) => Ok(Some(team)),
        (Err(error), None) => Err(error),
    }
}

async fn load(app: &Shared, token: &str) -> Result<Option<Team>> {
    let team: Option<(i64, i64, bool)> =
        sqlx::query_as("SELECT id, project_id, replay_enabled FROM teams WHERE api_token = $1")
            .bind(token)
            .fetch_optional(&app.postgres)
            .await?;
    let Some((id, project, replay)) = team else {
        return Ok(None);
    };
    let flags = sqlx::query_as(
        "SELECT id, key, active, version, filters FROM feature_flags \
         WHERE team_id = $1 AND deleted_at IS NULL ORDER BY id",
    )
    .bind(id)
    .fetch_all(&app.postgres)
    .await?;
    let groups: Vec<(i16, String)> =
        sqlx::query_as("SELECT type_index, group_type FROM group_types WHERE project_id = $1")
            .bind(project)
            .fetch_all(&app.postgres)
            .await?;
    let groups = groups.into_iter().map(|(index, name)| (name, index.into()));
    Ok(Some(Team {
        id,
        token: token.into(),
        replay,
        flags,
        groups: groups.collect(),
    }))
}

fn error(status: StatusCode, code: &str) -> Response {
    let body = json!({"type": "authentication_error", "code": code, "detail": code, "attr": null});
    (status, Json(body)).into_response()
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

struct Match {
    value: Value,
    code: &'static str,
    index: Option<usize>,
}

/// `None`: a feature this server does not have.
fn evaluate_flag(
    flag: &Flag,
    distinct_id: &str,
    person: &Map<String, Value>,
    groups: &Value,
    types: &Map<String, Value>,
) -> Option<Match> {
    let filters = &flag.filters.0;
    let none = |code| {
        Some(Match {
            value: false.into(),
            code,
            index: None,
        })
    };
    let group = &filters["aggregation_group_type_index"];
    let identifier = if group.is_null() {
        distinct_id.to_owned()
    } else {
        let name = types.iter().find(|(_, index)| *index == group);
        match name.map(|(name, _)| &groups[name]) {
            Some(key) if !key.is_null() => text(key),
            _ => return none("no_group_type"),
        }
    };
    let mut best = None;
    for (index, condition) in filters["groups"].as_array()?.iter().enumerate() {
        let mut all = true;
        for property in condition["properties"].as_array().into_iter().flatten() {
            all &= matches(property, person)?;
        }
        if !all {
            continue;
        }
        let rollout = condition["rollout_percentage"].as_f64().unwrap_or(100.0);
        if rollout < 100.0 && flag_hash(&flag.key, &identifier, "") > rollout / 100.0 {
            best = Some("out_of_rollout_bound");
            continue;
        }
        let variants = filters["multivariate"]["variants"].as_array();
        let pinned = condition["variant"].as_str().map(str::to_owned);
        let hash = flag_hash(&flag.key, &identifier, "variant");
        let mut end = 0.0;
        let hashed = variants.into_iter().flatten().find(|variant| {
            end += variant["rollout_percentage"].as_f64().unwrap_or(0.0) / 100.0;
            hash < end
        });
        let variant = pinned.or_else(|| Some(hashed?["key"].as_str()?.to_owned()));
        return Some(Match {
            value: variant.map_or(true.into(), Value::from),
            code: "condition_match",
            index: Some(index),
        });
    }
    none(best.unwrap_or("no_condition_match"))
}

fn matches(property: &Value, person: &Map<String, Value>) -> Option<bool> {
    if property["type"]
        .as_str()
        .is_some_and(|kind| kind != "person")
    {
        return None;
    }
    let stored = person.get(property["key"].as_str()?);
    let equal = |wanted: &Value| {
        stored.is_some_and(|stored| text(stored).to_lowercase() == text(wanted).to_lowercase())
    };
    let any = match &property["value"] {
        Value::Array(all) => all.iter().any(equal),
        one => equal(one),
    };
    match property["operator"].as_str().unwrap_or("exact") {
        "exact" => Some(any),
        "is_not" => Some(!any),
        "is_set" => Some(stored.is_some()),
        "is_not_set" => Some(stored.is_none()),
        _ => None,
    }
}

pub async fn evaluate(
    State(app): State<Shared>,
    method: Method,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Failure> {
    if method != Method::POST {
        return Ok(Json(json!({"supportedCompression": ["gzip", "gzip-js"]})).into_response());
    }
    let request = match capture::decode(&query, &headers, &body) {
        Ok(request) => request,
        Err(refused) => return Ok(refused.into_response()),
    };
    let token = ["token", "$token", "api_key"]
        .iter()
        .find_map(|name| request[*name].as_str());
    let Some(token) = token else {
        return Ok(error(StatusCode::UNAUTHORIZED, "not_authenticated"));
    };
    let Some(team) = team(&app, token).await? else {
        return Ok(error(StatusCode::UNAUTHORIZED, "authentication_failed"));
    };
    let distinct_id =
        ["distinct_id", "$distinct_id"]
            .iter()
            .find_map(|name| match &request[*name] {
                Value::String(id) => Some(id.clone()),
                Value::Number(id) => Some(id.to_string()),
                _ => None,
            });
    let Some(distinct_id) = distinct_id else {
        let text =
            "The distinct_id field is missing from the request. Please include a valid identifier.";
        return Ok((StatusCode::BAD_REQUEST, text).into_response());
    };
    let mut person = Map::new();
    let mut errors = false;
    let needs_person = |flag: &Flag| {
        let conditions = flag.filters.0["groups"].as_array().into_iter().flatten();
        let mut all = conditions.filter_map(|condition| condition["properties"].as_array());
        all.any(|properties| !properties.is_empty())
    };
    if team.flags.iter().any(needs_person) {
        type Row = (sqlx::types::Json<Map<String, Value>>,);
        let found: Result<Option<Row>, _> = sqlx::query_as(
            "SELECT p.properties FROM person_distinct_ids d \
             JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id \
             WHERE d.team_id = $1 AND d.distinct_id = $2",
        )
        .bind(team.id)
        .bind(&distinct_id)
        .fetch_optional(&app.postgres)
        .await;
        errors = found.is_err();
        person = found.ok().flatten().map(|row| row.0.0).unwrap_or_default();
    }
    for name in ["person_properties", "$properties"] {
        if let Some(given) = request[name].as_object() {
            person.extend(given.clone());
        }
    }
    person.insert("distinct_id".into(), distinct_id.clone().into());
    let groups = match &request["groups"] {
        Value::Null => &request["$groups"],
        groups => groups,
    };
    let wanted = request["flag_keys_to_evaluate"]
        .as_array()
        .or(request["flag_keys"].as_array());
    let mut values = Vec::new();
    for flag in team.flags.iter().filter(|flag| flag.active) {
        if wanted.is_some_and(|keys| !keys.contains(&flag.key.as_str().into())) {
            continue;
        }
        let mut result = evaluate_flag(flag, &distinct_id, &person, groups, &team.groups);
        if app.faults.wrong_flag.as_ref() == Some(&distinct_id)
            && let Some(result) = &mut result
        {
            result.value = (result.value == false).into();
        }
        errors |= result.is_none();
        values.push((flag, result));
    }
    let version = query.get("v").map(String::as_str);
    let decide = uri.path().starts_with("/decide");
    let mut answer = match (decide, version) {
        (true, None | Some("1")) => {
            let on = values.iter().filter(|(_, result)| enabled(result));
            json!({"featureFlags": on.map(|(flag, _)| &flag.key).collect::<Vec<_>>()})
        }
        (true, Some("2")) => {
            let on = values.iter().filter(|(_, result)| enabled(result));
            json!({"featureFlags": legacy(on)})
        }
        (true, Some("3")) | (false, Some("1")) => {
            let payloads = values.iter().filter_map(|(flag, result)| {
                Some((flag.key.clone(), payload(flag, result.as_ref()?)?.clone()))
            });
            let payloads: Map<_, _> = payloads.collect();
            json!({"featureFlags": legacy(values.iter()), "featureFlagPayloads": payloads})
        }
        _ => {
            let flags = values
                .iter()
                .map(|(flag, result)| (flag.key.clone(), current(flag, result.as_ref())));
            json!({"flags": flags.collect::<Map<_, _>>()})
        }
    };
    answer["errorsWhileComputingFlags"] = errors.into();
    answer["requestId"] = uuid::Uuid::new_v4().to_string().into();
    answer["evaluatedAt"] = chrono::Utc::now().timestamp_millis().into();
    let with_config = match query.get("config").map(String::as_str) {
        Some(value) => value == "true",
        None => decide || version.is_none(),
    };
    if with_config && let Value::Object(config) = web::remote_config(&team) {
        for (name, value) in config {
            answer[name] = value;
        }
    }
    Ok(Json(answer).into_response())
}

fn enabled(result: &Option<Match>) -> bool {
    result.as_ref().is_some_and(|result| result.value != false)
}

fn legacy<'a>(values: impl Iterator<Item = &'a (&'a Flag, Option<Match>)>) -> Map<String, Value> {
    values
        .filter_map(|(flag, result)| Some((flag.key.clone(), result.as_ref()?.value.clone())))
        .collect()
}

fn payload<'a>(flag: &'a Flag, result: &Match) -> Option<&'a Value> {
    let key = match &result.value {
        Value::Bool(true) => "true",
        Value::String(variant) => variant,
        _ => return None,
    };
    flag.filters.0["payloads"].get(key)
}

fn current(flag: &Flag, result: Option<&Match>) -> Value {
    let Some(result) = result else {
        return json!({"key": flag.key, "enabled": false, "variant": null, "failed": true,
            "reason": {"code": "unsupported"}, "metadata": {"id": flag.id, "version": flag.version}});
    };
    let description = match result.index {
        Some(index) => format!("Matched condition set {}", index + 1),
        None => String::new(),
    };
    json!({
        "key": flag.key,
        "enabled": result.value != false,
        "variant": result.value.as_str(),
        "reason": {"code": result.code, "condition_index": result.index, "description": description},
        "metadata": {"id": flag.id, "version": flag.version, "description": null,
            "payload": payload(flag, result), "has_experiment": false},
    })
}

pub async fn definitions(
    State(app): State<Shared>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Result<Response, Failure> {
    let Some(key) = query::bearer(&headers) else {
        return Ok(error(StatusCode::UNAUTHORIZED, "not_authenticated"));
    };
    let hash = query::key_hash(key);
    let token: Option<(String,)> = if key.starts_with("phs_") {
        sqlx::query_as(
            "SELECT t.api_token FROM team_secret_keys k JOIN teams t ON t.id = k.team_id \
             WHERE k.secure_value = $1 AND k.revoked_at IS NULL",
        )
        .bind(hash)
        .fetch_optional(&app.postgres)
        .await?
    } else {
        // A personal key does not say which project.
        let Some(token) = query.get("token") else {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        };
        sqlx::query_as("SELECT $2 FROM personal_api_keys WHERE secure_value = $1")
            .bind(hash)
            .bind(token)
            .fetch_optional(&app.postgres)
            .await?
    };
    let Some((token,)) = token else {
        return Ok(error(StatusCode::UNAUTHORIZED, "authentication_failed"));
    };
    let Some(team) = team(&app, &token).await? else {
        return Ok(error(StatusCode::UNAUTHORIZED, "authentication_failed"));
    };
    let flags: Vec<_> = team
        .flags
        .iter()
        .map(|flag| {
            json!({
                "id": flag.id, "team_id": team.id, "name": "", "key": flag.key,
                "active": flag.active, "deleted": false, "ensure_experience_continuity": false,
                "version": flag.version, "evaluation_runtime": "all", "bucketing_identifier": null,
                "evaluation_contexts": [], "has_experiment": false, "filters": flag.filters.0,
            })
        })
        .collect();
    let types: Map<_, _> = team
        .groups
        .iter()
        .map(|(name, index)| (index.to_string(), name.clone().into()))
        .collect();
    let body = json!({
        "flags": flags, "group_type_mapping": types, "cohorts": {},
        "minimal_flag_called_events": false, "property_matching_version": 1,
        "null_counts_as_not_set": false, "timezone": "UTC",
    });
    let mut hasher = DefaultHasher::new();
    body.to_string().hash(&mut hasher);
    let tag = format!("W/\"{:x}\"", hasher.finish());
    let same = headers
        .get("if-none-match")
        .is_some_and(|old| old == tag.as_str());
    let headers = [
        ("etag", tag),
        ("cache-control", "private, must-revalidate".into()),
    ];
    if same {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    Ok((headers, Json(body)).into_response())
}
