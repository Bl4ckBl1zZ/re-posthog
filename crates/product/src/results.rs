//! Answers to the queries of insights.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_core::jobs::{JobError, JobHandler};
use app_core::query::{Freshness, QueryRequest};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::{Map, Value, json};
use sha2::{Digest as _, Sha256};
use tokio_util::sync::CancellationToken;

/// Larger answers are calculated each time.
const MAX_BYTES: usize = 2 << 20;

/// What the stored results of one dashboard may take in memory. The page asks for the rest one
/// by one, and events of strangers decide how large they are.
pub const ROOM: usize = 48 << 20;
/// The same for a single one. The largest that is stored takes about half of it.
pub const ALONE: usize = 96 << 20;

/// PostHog's `refresh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// Only what is there.
    Stored,
    /// What is there if it is recent.
    Allowed,
    Forced,
}

impl Refresh {
    /// Our queries always block, so the modes that do not are the same as those that do.
    pub fn read(mode: Option<&str>) -> Self {
        match mode.map(str::to_lowercase).as_deref() {
            None | Some("" | "false" | "0" | "force_cache") => Self::Stored,
            Some("true" | "1") => Self::Forced,
            Some(mode) if mode.starts_with("force") => Self::Forced,
            Some(_) => Self::Allowed,
        }
    }
}

pub struct Question<'a> {
    pub query: &'a Value,
    pub filters: Option<Value>,
    pub variables: Option<Value>,
    /// Who asks, if it is a member.
    pub user: Option<UserId>,
    /// What is left for stored results. More than that count as if they were not there.
    pub room: &'a AtomicUsize,
}

/// The conditions in a list, or in a group that wants all of them.
fn conditions(properties: &Value) -> Vec<Value> {
    match properties {
        Value::Null => Vec::new(),
        Value::Array(items) => items.iter().flat_map(conditions).collect(),
        group if group["values"].is_array() && group["type"] != "OR" => {
            conditions(&group["values"])
        }
        one => vec![one.clone()],
    }
}

/// Whether nothing can fit both: they want the same property to be different things.
fn exclude_each_other(one: &Value, other: &Value) -> bool {
    let values = |of: &Value| -> Option<Vec<String>> {
        let is_exact = of["operator"].is_null() || of["operator"] == "exact";
        let text = |value: &Value| value.as_str().map_or(value.to_string(), str::to_owned);
        match &of["value"] {
            _ if !is_exact || !of["key"].is_string() => None,
            Value::Null => None,
            Value::Array(all) if all.is_empty() => None,
            Value::Array(all) => Some(all.iter().map(text).collect()),
            value => Some(vec![text(value)]),
        }
    };
    let is_same = ["key", "type", "group_type_index"]
        .iter()
        .all(|name| one[name] == other[name]);
    match (values(one), values(other)) {
        (Some(one), Some(other)) if is_same => !one.iter().any(|value| other.contains(value)),
        _ => false,
    }
}

/// The filters of a dashboard with those of one tile on top. `None` if there are none.
/// Conditions of the tile come on top of those of the dashboard, and everything else takes
/// the place of what the dashboard has. Dates count as one thing. As in PostHog. The web app
/// has the same rule in `tileFilters`.
pub fn tile_filters(dashboard: &Value, tile: &Value) -> Option<Value> {
    let empty = Map::new();
    let tile = tile.as_object().unwrap_or(&empty);
    let mut filters = match tile.get("ignoreDashboardFilters") {
        Some(Value::Bool(true)) => Map::new(),
        _ => dashboard.as_object().cloned().unwrap_or_default(),
    };
    let given = |key: &str| tile.get(key).is_some_and(|value| !value.is_null());
    if given("date_from") || given("date_to") {
        for key in ["date_from", "date_to", "explicitDate"] {
            filters.remove(key);
        }
    }
    let own = conditions(tile.get("properties").unwrap_or(&Value::Null));
    if !own.is_empty() {
        let mut all = conditions(filters.get("properties").unwrap_or(&Value::Null));
        all.retain(|one| !own.iter().any(|other| exclude_each_other(one, other)));
        all.extend(own);
        filters.insert("properties".into(), all.into());
    }
    for (key, value) in tile {
        if !value.is_null() && !["ignoreDashboardFilters", "properties"].contains(&key.as_str()) {
            filters.insert(key.clone(), value.clone());
        }
    }
    filters.retain(|_, value| !value.is_null());
    (!filters.is_empty()).then(|| filters.into())
}

/// The fields of an insight that hold its result. An error of the query is in them too.
pub async fn answer(
    context: &Context,
    team: TeamId,
    question: Question<'_>,
    refresh: Refresh,
) -> Result<Map<String, Value>, ApiError> {
    let Question {
        query,
        filters,
        variables,
        user,
        room,
    } = question;
    let blank = |value: &Option<Value>| {
        value
            .as_ref()
            .and_then(Value::as_object)
            .is_none_or(Map::is_empty)
    };
    let filters = filters.filter(|filters| !blank(&Some(filters.clone())));
    let variables = variables.filter(|variables| !blank(&Some(variables.clone())));
    // Keys are in order, so the same question has the same text.
    let key = json!([query, filters, variables]).to_string();
    let key = Sha256::digest(key.as_bytes()).to_vec();
    if refresh == Refresh::Stored {
        let found = sqlx::query_scalar(
            "SELECT answer::text FROM insight_results WHERE team_id = $1 AND key = $2",
        );
        let found: Option<String> = found
            .bind(team)
            .bind(&key)
            .fetch_optional(&context.postgres)
            .await?;
        let found = found.filter(|text| {
            let left = |room: usize| room.checked_sub(app_core::json::weight(text));
            let left = room.try_update(Ordering::Relaxed, Ordering::Relaxed, left);
            left.is_ok()
        });
        let found = found.and_then(|text| serde_json::from_str(&text).ok());
        return Ok(match found {
            Some(Value::Object(mut answer)) => {
                answer.insert("is_cached".into(), true.into());
                answer
            }
            _ => fields(json!({"result": null, "last_refresh": null, "is_cached": false})),
        });
    }
    let request = QueryRequest {
        query: query.clone(),
        filters_override: filters,
        variables_override: variables,
        freshness: match refresh {
            Refresh::Forced => Freshness::Recalculate,
            _ => Freshness::CacheAllowed,
        },
    };
    let response = match context.query.run_for(team, user, request).await {
        Ok(response) => response,
        // The insight itself can still be shown.
        Err(ApiError::Invalid { code, detail, .. }) => {
            return Ok(fields(
                json!({"result": null, "last_refresh": null, "is_cached": false,
                "query_error": {"code": code, "detail": detail}}),
            ));
        }
        Err(ApiError::Unavailable(detail)) => {
            return Ok(fields(
                json!({"result": null, "last_refresh": null, "is_cached": false,
                "query_error": {"code": "unavailable", "detail": detail}}),
            ));
        }
        Err(other) => return Err(other),
    };
    let types = response
        .columns
        .iter()
        .flatten()
        .zip(response.types.iter().flatten());
    let types: Vec<_> = types.map(|(name, kind)| json!([name, kind])).collect();
    let mut answer = fields(json!({
        "result": response.results,
        "columns": response.columns,
        "types": types,
        "hasMore": response.has_more,
        "last_refresh": response.calculated_at,
    }));
    let stored = serde_json::to_string(&answer).map_err(ApiError::internal)?;
    if stored.len() <= MAX_BYTES {
        let insert = sqlx::query(
            "INSERT INTO insight_results (team_id, key, answer, calculated_at)
             VALUES ($1, $2, $3::jsonb, $4) ON CONFLICT (team_id, key)
             DO UPDATE SET answer = excluded.answer, calculated_at = excluded.calculated_at
             WHERE insight_results.calculated_at < excluded.calculated_at",
        );
        let insert = insert
            .bind(team)
            .bind(&key)
            .bind(stored)
            .bind(response.calculated_at);
        if let Err(error) = insert.execute(&context.postgres).await {
            tracing::warn!(%error, "a result could not be kept");
        }
    }
    answer.insert("is_cached".into(), response.is_cached.into());
    Ok(answer)
}

fn fields(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// Deletes results that nobody has asked for in a while.
pub struct CleanUp;

#[async_trait]
impl JobHandler for CleanUp {
    fn kind(&self) -> &'static str {
        "insight_results_clean_up"
    }

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(24 * 3600))
    }

    async fn run(
        &self,
        context: &Context,
        _payload: Value,
        _stop: CancellationToken,
    ) -> Result<(), JobError> {
        let old = Utc::now() - chrono::Duration::days(14);
        sqlx::query("DELETE FROM insight_results WHERE calculated_at < $1")
            .bind(old)
            .execute(&context.postgres)
            .await
            .map(|_| ())
            .map_err(|error| JobError::Retry(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_of_a_tile_win() {
        let dashboard = json!({"date_from": "-7d", "properties": [1], "interval": null});
        let merged = tile_filters(&dashboard, &json!({"date_from": "-1d", "date_to": null}));
        assert_eq!(merged, Some(json!({"date_from": "-1d", "properties": [1]})));
        let own = json!({"ignoreDashboardFilters": true, "date_from": "-1d"});
        assert_eq!(
            tile_filters(&dashboard, &own),
            Some(json!({"date_from": "-1d"}))
        );
        assert_eq!(tile_filters(&json!({}), &json!({})), None);
        // The end of another range would make no sense.
        let range =
            json!({"date_from": "2026-01-01", "date_to": "2026-02-01", "explicitDate": true});
        assert_eq!(
            tile_filters(&range, &json!({"date_from": "-1d"})),
            Some(json!({"date_from": "-1d"}))
        );
    }

    #[test]
    fn conditions_of_a_tile_come_on_top() {
        let is = |key: &str, value: Value| json!({"key": key, "type": "event", "value": value});
        let dashboard =
            json!({"properties": [is("country", json!("DE")), is("plan", json!(["pro", "team"]))]});
        let merged = |tile: Value| tile_filters(&dashboard, &tile).unwrap()["properties"].clone();
        assert_eq!(
            merged(json!({"properties": [is("browser", json!("Safari"))]})),
            json!([
                is("country", json!("DE")),
                is("plan", json!(["pro", "team"])),
                is("browser", json!("Safari"))
            ])
        );
        // Both together would never fit, so that of the tile counts.
        assert_eq!(
            merged(
                json!({"properties": {"type": "AND", "values": [is("country", json!("FR")), is("plan", json!("pro"))]}})
            ),
            json!([
                is("plan", json!(["pro", "team"])),
                is("country", json!("FR")),
                is("plan", json!("pro"))
            ])
        );
        assert_eq!(merged(json!({"properties": []})), dashboard["properties"]);
    }

    #[test]
    fn refresh_modes() {
        for (mode, expected) in [
            (None, Refresh::Stored),
            (Some("force_cache"), Refresh::Stored),
            (Some("blocking"), Refresh::Allowed),
            (Some("async_except_on_cache_miss"), Refresh::Allowed),
            (Some("force_blocking"), Refresh::Forced),
            (Some("true"), Refresh::Forced),
        ] {
            assert_eq!(Refresh::read(mode), expected, "{mode:?}");
        }
    }
}
