//! Who gets what: how many a condition matches, and what one person gets.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::teams::Team;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::Row;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::api::{Input, Params, QueryOf, access};
use crate::evaluate::{self, Evaluation, Outcome, Selection, Stored, Subject};
use crate::model::{Definitions, FlagRow};
use crate::properties::{self, Properties, unreadable};
use crate::record::Record;
use crate::request::Place;
use crate::sdk::settings;
use crate::store::{self, Deadline, store};
use crate::{filters, matching, turns};

const TAG: &str = "feature_flags";
/// Of more persons or groups, only a sample is read.
const MAX_READ: i64 = 50_000;
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Deserialize, ToSchema)]
pub struct BlastRadiusRequest {
    /// A condition as in the `groups` of a flag. Only its `properties` count.
    #[schema(value_type = Object)]
    condition: Option<Map<String, Value>>,
    /// Counts groups of this type instead of persons.
    group_type_index: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BlastRadius {
    /// How many match. An estimate in large projects.
    affected: i64,
    total: i64,
}

/// Counts whom a condition matches. Conditions on other flags are ignored.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags/user_blast_radius",
    operation_id = "getFeatureFlagBlastRadius", tag = TAG, params(("team_id" = i64, Path)),
    request_body = BlastRadiusRequest, responses((status = 200, body = BlastRadius)))]
pub async fn user_blast_radius(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(request): Input<BlastRadiusRequest>,
) -> Result<Json<BlastRadius>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    let data = if request.group_type_index.is_some() {
        "group"
    } else {
        "person"
    };
    context
        .auth
        .team(&headers, access.team.id, Scope::read(data))
        .await?;
    let Some(condition) = request.condition else {
        let detail = "Missing condition for which to get blast radius";
        return Err(ApiError::invalid("condition", detail));
    };
    let condition = Map::from_iter([(
        "groups".to_owned(),
        json!([{
            "properties": condition.get("properties").cloned().unwrap_or(Value::Null),
            "aggregation_group_type_index": request.group_type_index,
        }]),
    )]);
    let filters = filters::check_apart(condition, None).await?;
    let count = count(&context, &access.team, filters, request.group_type_index);
    let result = tokio::time::timeout(TIMEOUT, count).await;
    let result = result.map_err(|_| ApiError::Unavailable("The count takes too long.".into()))?;
    Ok(Json(result?))
}

async fn count(
    context: &Context,
    team: &Team,
    mut filters: Value,
    group_type: Option<i32>,
) -> Result<BlastRadius, ApiError> {
    let postgres = &context.postgres;
    let total: i64 = match group_type {
        None => {
            sqlx::query_scalar("SELECT count(*) FROM persons WHERE team_id = $1")
                .bind(team.id)
                .fetch_one(postgres)
                .await?
        }
        Some(index) => {
            sqlx::query_scalar("SELECT count(*) FROM groups WHERE team_id = $1 AND type_index = $2")
                .bind(team.id)
                .bind(index)
                .fetch_one(postgres)
                .await?
        }
    };
    if let Some(Value::Array(properties)) = filters["groups"][0].get_mut("properties") {
        properties.retain(|property| property["type"] != "flag");
        if properties.is_empty() || total == 0 {
            return Ok(BlastRadius {
                affected: total,
                total,
            });
        }
    }

    // A flag with this condition only, so that the evaluator decides.
    let flag = FlagRow {
        id: 0,
        key: "condition".into(),
        name: String::new(),
        active: true,
        ensure_experience_continuity: false,
        version: 1,
        evaluation_runtime: "all".into(),
        bucketing_identifier: "distinct_id".into(),
        evaluation_contexts: vec![],
        has_encrypted_payloads: false,
        has_experiment: false,
        filters,
        undecodable: None,
    };
    let rows = store::load(context, team).await?;
    let filters = [&flag.filters].into_iter();
    let is_large = turns::are_large(filters.chain(rows.cohorts.iter().map(|row| &row.filters)));
    let turn = turns::build(is_large).await?;
    let build = move || {
        let (_turn, rows) = (turn, rows);
        Definitions::new(vec![flag], rows.cohorts, rows.group_types)
    };
    let definitions = tokio::task::spawn_blocking(build).await;
    let definitions = definitions.map_err(ApiError::internal)?;
    let settings = settings(team);
    let selection = Selection::default();
    let matches = |subject: &Subject, stored: &Stored| {
        let needs = evaluate::needs(&definitions, &selection, subject);
        let result =
            evaluate::evaluate(&definitions, &selection, subject, &needs, stored, settings);
        result.flags.iter().any(|(_, outcome)| outcome.enabled)
    };

    // Every nth, by the order in which they were made or by their hash.
    let step = total / MAX_READ + 1;
    let (mut read, mut affected) = (0, 0);
    match group_type {
        None => {
            let rows = sqlx::query(
                "SELECT p.properties::text, p.created_at, ARRAY(SELECT m.cohort_id \
                   FROM static_cohort_members m WHERE m.team_id = $1 AND m.person_uuid = p.uuid \
                   AND m.cohort_id = ANY($2)) AS cohorts \
                 FROM persons p WHERE p.team_id = $1 AND p.id % $3 = 0",
            );
            let rows = rows
                .bind(team.id)
                .bind(&definitions.static_cohorts)
                .bind(step);
            let mut rows = rows.fetch(postgres);
            while let Some(row) = rows.try_next().await? {
                let created_at: DateTime<Utc> = row.try_get("created_at")?;
                let (mut properties, place) =
                    read_one(row.try_get("properties")?, &definitions.used_keys)?;
                let key = matching::person_created_at_key();
                properties.insert(key, created_at.to_rfc3339().into());
                let stored = Stored {
                    person_properties: properties,
                    place,
                    static_cohorts: row.try_get::<Vec<i64>, _>("cohorts")?.into_iter().collect(),
                    ..Stored::default()
                };
                read += 1;
                affected += i64::from(matches(&Subject::default(), &stored));
            }
        }
        Some(index) => {
            let name = definitions.group_names.get(&index).cloned();
            let name = name.ok_or_else(|| {
                ApiError::invalid("group_type_index", "There is no such group type.")
            })?;
            let rows = sqlx::query(
                "SELECT group_key, properties::text FROM groups WHERE team_id = $1 AND type_index = $2 \
                 AND abs(hashtext(group_key)::bigint) % $3 = 0",
            );
            let mut rows = rows.bind(team.id).bind(index).bind(step).fetch(postgres);
            while let Some(row) = rows.try_next().await? {
                let key: String = row.try_get("group_key")?;
                let mut subject = Subject {
                    groups: Map::from_iter([(name.clone(), key.into())]),
                    ..Subject::default()
                };
                subject.complete();
                let (properties, place) =
                    read_one(row.try_get("properties")?, &definitions.used_keys)?;
                let stored = Stored {
                    group_properties: HashMap::from([(index, properties)]),
                    place,
                    ..Stored::default()
                };
                read += 1;
                affected += i64::from(matches(&subject, &stored));
            }
        }
    }
    let affected = match read {
        _ if step == 1 => affected,
        0 => 0,
        read => (affected as f64 / read as f64 * total as f64).round() as i64,
    };
    Ok(BlastRadius {
        affected: affected.min(total),
        total,
    })
}

/// The properties that are used, and the place for their memory.
fn read_one(text: &str, used: &HashSet<String>) -> Result<(Map<String, Value>, Place), ApiError> {
    let found = Properties::find(text, used).map_err(unreadable)?;
    let place = properties::place([&found])?;
    Ok((found.read().map_err(unreadable)?, place))
}

/// Evaluates enabled flags for someone, with what is stored about them. All flags
/// if `wanted` is `None`.
async fn evaluate_for(
    context: &Context,
    team: &Team,
    distinct_id: String,
    groups: Map<String, Value>,
    wanted: Option<&str>,
) -> Result<(std::sync::Arc<Definitions>, Evaluation), ApiError> {
    let deadline = Deadline::default();
    let definitions = store().definitions(context, team, deadline).await?;
    let flags = definitions.flags.iter().enumerate();
    let disabled: HashSet<usize> = flags
        .filter(|(_, flag)| !flag.active)
        .map(|(index, _)| index)
        .collect();
    let selection = Selection {
        wanted: wanted.map(|key| definitions.with_dependencies(&[key.to_owned()])),
        left_out: disabled,
    };
    let mut subject = Subject {
        distinct_id,
        groups,
        ..Subject::default()
    };
    subject.complete();
    let needs = evaluate::needs(&definitions, &selection, &subject);
    let postgres = &context.postgres;
    let stored =
        store::read_stored(postgres, team.id, &definitions, &subject, &needs, deadline).await;
    if let Some(unread) = stored.unread {
        return Err(unread.into());
    }
    if stored.properties_failed || stored.ids_failed {
        let detail = "The person cannot be read. Please try again.";
        return Err(ApiError::Unavailable(detail.into()));
    }
    let evaluation = evaluate::evaluate(
        &definitions,
        &selection,
        &subject,
        &needs,
        &stored,
        settings(team),
    );
    Ok((definitions, evaluation))
}

fn value_of(outcome: &Outcome) -> Value {
    match &outcome.variant {
        Some(variant) => variant.as_str().into(),
        None => outcome.enabled.into(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TestRequest {
    /// Either this or `person_id`.
    distinct_id: Option<String>,
    /// UUID of a person.
    person_id: Option<Uuid>,
    /// Keys of the groups by their type.
    #[serde(default)]
    #[schema(value_type = Object)]
    groups: Option<Map<String, Value>>,
    /// Not supported: only the present can be tested.
    timestamp: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TestResult {
    flag_key: String,
    /// The variant, or whether the flag is on.
    #[schema(value_type = Object)]
    result: Value,
    reason: String,
    reason_description: Option<String>,
    condition_index: Option<usize>,
    #[schema(value_type = Option<Object>)]
    payload: Option<Value>,
    /// The person's properties that the flag reads.
    #[schema(value_type = Object)]
    person_properties: Map<String, Value>,
    evaluation_distinct_id: String,
}

/// What one person gets from a flag now, and why.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags/{id}/test_evaluation",
    operation_id = "testFeatureFlag", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    request_body = TestRequest, responses((status = 200, body = TestResult)))]
pub async fn test_evaluation(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(request): Input<TestRequest>,
) -> Result<Response, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    context
        .auth
        .team(&headers, access.team.id, Scope::read("person"))
        .await?;
    let team = &access.team;
    if request.timestamp.is_some() {
        return Err(ApiError::invalid(
            "timestamp",
            "Only the present can be tested.",
        ));
    }
    let flag = Record::find(&context.postgres, team.id, id).await?;
    let distinct_id = request.distinct_id.filter(|id| !id.is_empty());
    let found = sqlx::query(
        "SELECT d.distinct_id, p.properties::text FROM person_distinct_ids d \
         JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id \
         WHERE d.team_id = $1 AND (d.distinct_id = $2 OR p.uuid = $3) \
         ORDER BY d.distinct_id LIMIT 1",
    );
    let person = request.person_id;
    if distinct_id.is_some() == person.is_some() {
        let detail = "Either a distinct_id or a person_id is needed.";
        return Err(ApiError::invalid("distinct_id", detail));
    }
    let found = found.bind(team.id).bind(&distinct_id).bind(person);
    let found = found.fetch_optional(&context.postgres).await?;
    let (distinct_id, properties) = match (found, distinct_id) {
        (Some(row), _) => (
            row.try_get("distinct_id")?,
            row.try_get::<String, _>("properties")?,
        ),
        // Somebody who is not known yet gets a result as well.
        (None, Some(distinct_id)) => (distinct_id, "{}".to_owned()),
        (None, None) => return Err(ApiError::NotFound),
    };
    let groups = request.groups.unwrap_or_default();
    let evaluated = evaluate_for(&context, team, distinct_id.clone(), groups, Some(&flag.key));
    let (definitions, evaluation) = evaluated.await?;
    let position = definitions.by_id.get(&flag.id);
    let outcome = evaluation
        .flags
        .into_iter()
        .find(|(index, _)| Some(index) == position);
    let payload = outcome
        .as_ref()
        .and_then(|(index, outcome)| outcome.payload(&definitions.flags[*index]).cloned());
    let outcome = outcome.map(|(_, outcome)| outcome);
    let used = filters::properties(&flag.filters)
        .filter(|property| property["type"] == "person")
        .filter_map(|property| Some(property["key"].as_str()?.to_owned()))
        .collect();
    // After the evaluation, which needs the memory for them too. It is free again when the
    // answer is a text.
    let (person_properties, _place) = read_one(&properties, &used)?;
    let result = TestResult {
        flag_key: flag.key,
        result: outcome.as_ref().map_or(Value::Bool(false), value_of),
        reason: outcome
            .as_ref()
            .map_or("flag_not_found", |outcome| outcome.code)
            .into(),
        condition_index: outcome.as_ref().and_then(|outcome| outcome.condition_index),
        reason_description: outcome.map(|outcome| outcome.description),
        payload,
        person_properties,
        evaluation_distinct_id: distinct_id,
    };
    Ok(Json(result).into_response())
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReasonsQuery {
    distinct_id: String,
    /// Keys of the groups by their type, as a JSON object.
    groups: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FlagReason {
    /// The variant, or whether the flag is on.
    #[schema(value_type = Object)]
    value: Value,
    evaluation: Reason,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Reason {
    reason: String,
    condition_index: Option<usize>,
    description: Option<String>,
}

/// What one person gets from every flag, and why.
#[utoipa::path(get, path = "/api/projects/{team_id}/feature_flags/evaluation_reasons",
    operation_id = "getFeatureFlagReasons", tag = TAG,
    params(("team_id" = i64, Path), ReasonsQuery),
    responses((status = 200, body = BTreeMap<String, FlagReason>)))]
pub async fn evaluation_reasons(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<ReasonsQuery>,
    headers: HeaderMap,
) -> Result<Json<BTreeMap<String, FlagReason>>, ApiError> {
    let access = access(&context, &headers, team, false).await?;
    context
        .auth
        .team(&headers, TeamId(team), Scope::read("person"))
        .await?;
    if query.distinct_id.is_empty() {
        return Err(ApiError::invalid(
            "distinct_id",
            "This field may not be blank.",
        ));
    }
    let groups = query.groups.filter(|groups| !groups.is_empty());
    let groups = groups
        .map(|groups| serde_json::from_str(&groups))
        .transpose();
    let groups = groups.map_err(|_| ApiError::invalid("groups", "A JSON object is needed."))?;
    let groups = groups.unwrap_or_default();
    let evaluated = evaluate_for(&context, &access.team, query.distinct_id, groups, None);
    let (definitions, evaluation) = evaluated.await?;
    let reason = |(index, outcome): (usize, Outcome)| {
        let reason = FlagReason {
            value: value_of(&outcome),
            evaluation: Reason {
                reason: outcome.code.into(),
                condition_index: outcome.condition_index,
                description: Some(outcome.description),
            },
        };
        (definitions.flags[index].key.clone(), reason)
    };
    Ok(Json(evaluation.flags.into_iter().map(reason).collect()))
}
