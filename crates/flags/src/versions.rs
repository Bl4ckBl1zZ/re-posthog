//! What a flag was after each change: for old and new values in its history, to bring an
//! earlier version back, and to test what somebody got at a time in the past.

use std::collections::HashMap;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::teams::Team;
use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use futures::TryStreamExt;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::api::{Input, Params, access};
use crate::edit::{self, FlagChange};
use crate::record::{Activity, FeatureFlag, Record};
use crate::sdk::REDACTED;
use crate::store::store;

const TAG: &str = "feature_flags";
/// Of one flag. Older ones go.
const KEPT: i32 = 200;
/// A larger state is not kept, so its history has only the names of the fields.
const MOST_KEPT: usize = 512 << 10;
/// Of the values in one page of the history.
const MOST_SHOWN: usize = 8 << 20;

/// Keeps the state after a change, in its transaction. The one before is kept too if it is
/// from a time when versions were not kept.
pub async fn keep(
    connection: &mut PgConnection,
    before: Option<&Record>,
    after: &Record,
) -> Result<(), ApiError> {
    if after.has_encrypted_payloads && before.is_some_and(|flag| !flag.has_encrypted_payloads) {
        // They are secret from now on, also in the past.
        sqlx::query(
            "UPDATE feature_flag_versions SET state = state #- '{filters,payloads}' \
             WHERE flag_id = $1",
        )
        .bind(after.id)
        .execute(&mut *connection)
        .await?;
    }
    for flag in before.into_iter().chain([after]) {
        let mut state = Value::Object(flag.fields());
        if after.has_encrypted_payloads
            && !flag.has_encrypted_payloads
            && let Some(filters) = state["filters"].as_object_mut()
        {
            filters.remove("payloads");
        }
        if state.to_string().len() > MOST_KEPT {
            continue;
        }
        sqlx::query(
            "INSERT INTO feature_flag_versions (flag_id, version, state, created_at) \
             VALUES ($1, $2, $3, $4) ON CONFLICT (flag_id, version) DO NOTHING",
        )
        .bind(flag.id)
        .bind(flag.version)
        .bind(state)
        .bind(flag.updated_at)
        .execute(&mut *connection)
        .await?;
    }
    sqlx::query("DELETE FROM feature_flag_versions WHERE flag_id = $1 AND version <= $2")
        .bind(after.id)
        .bind(after.version - KEPT)
        .execute(connection)
        .await?;
    Ok(())
}

/// Adds `before` and `after` to the changes of a page of the history, where they are kept.
/// Only for those who may read flags.
pub async fn add_values(
    context: &Context,
    team: TeamId,
    entries: &mut [Activity],
) -> Result<(), ApiError> {
    let key = |entry: &Activity| -> Option<(i64, i32)> {
        let version = i32::try_from(entry.detail["version"].as_i64()?).ok()?;
        Some((entry.item_id.parse().ok()?, version))
    };
    let (mut flags, mut versions) = (Vec::new(), Vec::new());
    for (flag, version) in entries.iter().filter_map(key) {
        flags.extend([flag, flag]);
        versions.extend([version, version - 1]);
    }
    if flags.is_empty() {
        return Ok(());
    }
    let mut rows = sqlx::query_as::<_, (i64, i32, String)>(
        "SELECT v.flag_id, v.version, v.state::text FROM feature_flag_versions v \
         JOIN feature_flags f ON f.id = v.flag_id \
         WHERE f.team_id = $1 AND (v.flag_id, v.version) IN \
           (SELECT * FROM unnest($2::bigint[], $3::integer[])) \
         ORDER BY v.created_at DESC, v.version DESC",
    )
    .bind(team)
    .bind(&flags)
    .bind(&versions)
    .fetch(&context.postgres);
    let mut states: HashMap<(i64, i32), Value> = HashMap::new();
    let mut size = 0;
    while let Some((flag, version, state)) = rows.try_next().await? {
        size += state.len();
        if size > MOST_SHOWN {
            break;
        }
        if let Ok(state) = serde_json::from_str(&state) {
            states.insert((flag, version), state);
        }
    }
    drop(rows);
    for entry in entries {
        let Some((flag, version)) = key(entry) else {
            continue;
        };
        let (Some(before), Some(after)) = (
            states.get(&(flag, version - 1)),
            states.get(&(flag, version)),
        ) else {
            continue;
        };
        let Some(changes) = entry.detail.get_mut("changes") else {
            continue;
        };
        for change in changes.as_array_mut().into_iter().flatten() {
            let Some(field) = change["field"].as_str().map(str::to_owned) else {
                continue;
            };
            change["before"] = before[&field].clone();
            change["after"] = after[&field].clone();
        }
    }
    Ok(())
}

/// The state of a flag at a time. `None` if nobody kept it.
pub async fn at(
    context: &Context,
    flag: &Record,
    time: DateTime<Utc>,
) -> Result<Option<Value>, ApiError> {
    if time >= flag.updated_at {
        return Ok(Some(Value::Object(flag.fields())));
    }
    let state = sqlx::query_scalar(
        "SELECT state FROM feature_flag_versions WHERE flag_id = $1 AND created_at <= $2 \
         ORDER BY version DESC LIMIT 1",
    )
    .bind(flag.id)
    .bind(time)
    .fetch_optional(&context.postgres)
    .await?;
    Ok(state)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Restoring {
    /// Whose conditions, variants and payloads come back.
    version: i32,
}

/// The filters of an earlier version as a change. What belongs to other things stays: a
/// holdout, and who joined an early access feature.
fn filters_of(state: &Value) -> Map<String, Value> {
    let mut filters = Map::new();
    for name in [
        "groups",
        "multivariate",
        "payloads",
        "aggregation_group_type_index",
        "early_exit",
    ] {
        let value = state["filters"][name].clone();
        filters.insert(
            name.into(),
            match (name, value) {
                ("groups", Value::Null) => json!([]),
                (_, value) => value,
            },
        );
    }
    let is_secret = |payload: &Value| *payload == REDACTED;
    let payloads = filters["payloads"].as_object();
    if state["has_encrypted_payloads"] == true
        || payloads.is_some_and(|payloads| payloads.values().any(is_secret))
    {
        filters.remove("payloads");
    }
    filters
}

/// Brings the conditions, variants and payloads of an earlier version back, as a new one.
#[utoipa::path(post, path = "/api/projects/{team_id}/feature_flags/{id}/restore_version",
    operation_id = "restoreFeatureFlagVersion", tag = TAG,
    params(("team_id" = i64, Path), ("id" = i64, Path)),
    request_body = Restoring, responses((status = 200, body = FeatureFlag)))]
pub async fn restore(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, i64)>,
    headers: HeaderMap,
    Input(request): Input<Restoring>,
) -> Result<Json<FeatureFlag>, ApiError> {
    let access = access(&context, &headers, team, true).await?;
    let team: &Team = &access.team;
    let flag = Record::find(&context.postgres, team.id, id).await?;
    let state: Option<Value> = sqlx::query_scalar(
        "SELECT v.state FROM feature_flag_versions v JOIN feature_flags f ON f.id = v.flag_id \
         WHERE f.team_id = $1 AND v.flag_id = $2 AND v.version = $3",
    )
    .bind(team.id)
    .bind(id)
    .bind(request.version)
    .fetch_optional(&context.postgres)
    .await?;
    let state = state.filter(|state| state["filters"].is_object());
    let state = state
        .ok_or_else(|| ApiError::invalid("version", "The values of this version are gone."))?;
    let mut filters = filters_of(&state);
    if flag.has_encrypted_payloads {
        filters.remove("payloads");
    }
    let change = FlagChange {
        filters: Some(filters),
        ..FlagChange::default()
    };
    let mut transaction = context.postgres.begin().await?;
    let flag = edit::update(&mut transaction, &context, team, access.user_id, id, change).await?;
    transaction.commit().await?;
    store().changed(team.id);
    Ok(Json(flag.show(true)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_comes_back() {
        let groups = json!([{"properties": [], "rollout_percentage": 5}]);
        let state = json!({"filters": {"groups": groups, "holdout": {"id": 1},
            "feature_enrollment": true, "payloads": {"true": "1"}}});
        let filters = filters_of(&state);
        assert_eq!(filters["groups"], groups);
        assert_eq!(filters["payloads"], json!({"true": "1"}));
        // Null takes away what the version did not have.
        assert_eq!(filters["multivariate"], Value::Null);
        assert!(!filters.contains_key("holdout") && !filters.contains_key("feature_enrollment"));
        let secret = json!({"filters": {"payloads": {"true": REDACTED}}});
        assert!(!filters_of(&secret).contains_key("payloads"));
    }
}
