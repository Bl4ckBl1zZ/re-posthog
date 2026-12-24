//! Creates and changes experiments. Everything that the flag needs happens in the same
//! transaction, so an experiment and its flag always fit together.

use std::sync::Arc;

use app_core::activity::{self, Entry};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::UserId;
use app_core::jobs::NewJob;
use app_core::teams::Team;
use app_flags::edit::{self, FlagChange};
use app_flags::record::Record as Flag;
use app_flags::store::store;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{Postgres, Transaction};
use utoipa::ToSchema;

use crate::holdouts::Holdout;
use crate::merge::merge;
use crate::messages::readers;
use crate::metric::{Criteria, Metric, check_list, is_legacy};
use crate::record::{
    Experiment, ExperimentView, State, baseline, cannot_freeze, is_frozen, show, variant_keys,
};
use crate::results::{Subject, participants};

/// Names of cohorts that only have the people of a frozen experiment start with this.
const SNAPSHOT: &str = "Exposure snapshot for experiment ";
const FROZEN: &str =
    "Added automatically when the experiment exposure was frozen to stop new enrollment.";

type Result<T> = std::result::Result<T, ApiError>;

/// Present and null is something else than absent.
fn given<'de, T, D>(deserializer: D) -> std::result::Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// What to change. What is absent stays as it is.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct ExperimentChange {
    pub name: Option<String>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub description: Option<Option<String>>,
    /// Only when creating. A flag with this key is used, or a new one is made.
    pub feature_flag_key: Option<String>,
    /// `filters` with variants, share, payloads and group type, and
    /// `ensure_experience_continuity`. For a new flag, and for the flag of a draft.
    #[schema(value_type = Option<Object>)]
    pub feature_flag: Option<Value>,
    /// Changes the flag of a running experiment too.
    pub update_feature_flag_params: bool,
    /// Setting it starts a draft.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub start_date: Option<Option<DateTime<Utc>>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub end_date: Option<Option<DateTime<Utc>>>,
    /// `product` or `web`. Only when creating.
    pub r#type: Option<String>,
    #[schema(value_type = Option<Object>)]
    pub parameters: Option<Value>,
    #[schema(value_type = Option<Object>)]
    pub running_time_calculation: Option<Value>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<String>>)]
    pub excluded_variants: Option<Option<Vec<String>>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    pub exposure_criteria: Option<Option<Value>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<Object>>)]
    pub metrics: Option<Option<Value>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<Object>>)]
    pub metrics_secondary: Option<Option<Value>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<String>>)]
    pub primary_metrics_ordered_uuids: Option<Option<Vec<String>>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<String>>)]
    pub secondary_metrics_ordered_uuids: Option<Option<Vec<String>>>,
    #[schema(value_type = Option<Object>)]
    pub stats_config: Option<Value>,
    #[schema(value_type = Option<Object>)]
    pub scheduling_config: Option<Value>,
    pub only_count_matured_users: Option<bool>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<i64>)]
    pub holdout_id: Option<Option<i64>>,
    /// Shared metrics, each with `id` and `metadata`, whose `type` is `primary` or
    /// `secondary`. The list replaces the stored one.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Vec<Object>>)]
    pub saved_metrics_ids: Option<Option<Vec<SavedLink>>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub conclusion: Option<Option<String>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    pub conclusion_comment: Option<Option<String>>,
    pub archived: Option<bool>,
    pub deleted: Option<bool>,
    pub tags: Option<Vec<String>>,
    /// People who get a mail when a metric becomes significant.
    pub notify_user_ids: Option<Vec<i64>>,
    /// Allows metrics on events that this project has not received yet.
    pub allow_unknown_events: bool,
    /// The version that was edited. If somebody changed the experiment since, both
    /// changes are merged. That needs `original_experiment`, and is refused if both
    /// changed the same.
    pub version: Option<i32>,
    /// The experiment as it was loaded, with `saved_metrics_ids`.
    #[schema(value_type = Option<Object>)]
    pub original_experiment: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SavedLink {
    pub id: i64,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub metadata: Value,
}

fn refused(detail: impl Into<String>) -> ApiError {
    ApiError::Invalid {
        code: "invalid_input",
        detail: detail.into(),
        attr: None,
    }
}

/// A change in progress: the transaction, and who makes it.
pub struct Work<'a> {
    pub context: &'a Context,
    pub team: &'a Team,
    pub user: Option<UserId>,
    pub db: Transaction<'static, Postgres>,
    /// Why a change was refused with [`ApiError::Conflict`], for clients.
    pub conflict: Option<Value>,
}

fn length(text: &str, most: usize, attr: &str) -> Result<()> {
    match text.chars().count() > most {
        true => {
            let detail = format!("Ensure this field has no more than {most} characters.");
            Err(ApiError::invalid(attr, detail))
        }
        false => Ok(()),
    }
}

/// As they are stored: small letters, sorted, each once.
pub fn tags(names: &[String]) -> Result<Vec<String>> {
    let tags = names.iter().map(|tag| tag.trim().to_lowercase());
    let mut tags: Vec<String> = tags.filter(|tag| !tag.is_empty()).collect();
    tags.sort();
    tags.dedup();
    if tags.len() > 100 || tags.iter().any(|tag| tag.chars().count() > 255) {
        let detail = "At most 100 tags with at most 255 characters each.";
        return Err(ApiError::invalid("tags", detail));
    }
    Ok(tags)
}

fn object(value: Value, attr: &str) -> Result<Value> {
    match value {
        Value::Null => Ok(json!({})),
        Value::Object(_) => Ok(value),
        _ => Err(ApiError::invalid(attr, "Must be an object.")),
    }
}

/// Between 2 and 20 variants, as in PostHog.
fn check_variants(filters: &Value) -> Result<Vec<String>> {
    let keys = variant_keys(filters);
    let detail = match keys.len() {
        0 | 1 => {
            "Feature flag must have at least 2 variants (a baseline and at least one test variant)"
        }
        2..=20 => return Ok(keys),
        _ => "Feature flag must have at most 20 variants",
    };
    Err(refused(detail))
}

/// Checks the settings that name variants, and writes down which one is the baseline if
/// that would otherwise depend on their order.
fn check_settings(next: &mut Experiment, current: &[String], variants: &[String]) -> Result<()> {
    let config = &next.stats_config;
    if let Some(method) = config.get("method").filter(|method| !method.is_null())
        && !matches!(method.as_str(), Some("bayesian" | "frequentist"))
    {
        let detail =
            format!("Invalid stats method: {method}. Must be one of: bayesian, frequentist");
        return Err(ApiError::invalid("stats_config", detail));
    }
    let chosen = baseline(config, current);
    let is_chosen = config["baseline_variant_key"]
        .as_str()
        .is_some_and(|key| !key.is_empty());
    if is_chosen && !variants.contains(&chosen) {
        let detail = format!(
            "Invalid baseline_variant_key: '{chosen}'. Must be one of: {}",
            variants.join(", ")
        );
        return Err(ApiError::invalid("stats_config", detail));
    }
    let has_control = variants.iter().any(|key| key == "control");
    if !is_chosen && !has_control && variants.contains(&chosen) {
        next.stats_config["baseline_variant_key"] = chosen.into();
    }
    if next.r#type == "web" && !has_control {
        return Err(refused(
            "Web experiments require a variant with key 'control'",
        ));
    }
    let excluded = &next.excluded_variants;
    if excluded.is_empty() {
        return Ok(());
    }
    let baseline = baseline(&next.stats_config, variants);
    let fail = |detail: String| Err(ApiError::invalid("excluded_variants", detail));
    if excluded.contains(&baseline) {
        return fail(format!(
            "baseline variant cannot be excluded ('{baseline}')"
        ));
    }
    if let Some(unknown) = excluded.iter().find(|key| !variants.contains(key)) {
        return fail(format!(
            "unknown variants for this experiment: ['{unknown}']"
        ));
    }
    let left = variants
        .iter()
        .filter(|key| !excluded.contains(key) && **key != baseline);
    if left.count() == 0 {
        return fail("at least one test variant must remain in analysis".into());
    }
    Ok(())
}

fn check_running_time(value: &Value) -> Result<()> {
    const NUMBERS: [&str; 3] = [
        "minimum_detectable_effect",
        "recommended_running_time",
        "recommended_sample_size",
    ];
    for (key, value) in value.as_object().into_iter().flatten() {
        let detail = match key.as_str() {
            key if NUMBERS.contains(&key) => match value.is_null() || value.is_number() {
                true => continue,
                false => format!("{key} must be a number"),
            },
            "exposure_estimate_config" => match value.is_null() || value.is_object() {
                true => continue,
                false => "exposure_estimate_config must be an object".into(),
            },
            key => format!("running_time_calculation got unknown keys: ['{key}']"),
        };
        return Err(ApiError::invalid("running_time_calculation", detail));
    }
    Ok(())
}

/// What an experiment says about its flag.
#[derive(Debug, Default)]
struct FlagConfig {
    variants: Option<Value>,
    rollout: Option<Value>,
    others: Map<String, Value>,
    continuity: Option<bool>,
}

impl FlagConfig {
    /// From `feature_flag`, or from `parameters` as old clients send it. Those are taken
    /// out of the parameters, since the flag has them.
    fn take(change: &mut ExperimentChange) -> Result<Option<Self>> {
        const OLD: [&str; 5] = [
            "feature_flag_variants",
            "rollout_percentage",
            "aggregation_group_type_index",
            "feature_flag_payloads",
            "ensure_experience_continuity",
        ];
        let mut old = Map::new();
        if let Some(Value::Object(parameters)) = &mut change.parameters {
            for key in OLD {
                if let Some(value) = parameters.remove(key) {
                    old.insert(key.into(), value);
                }
            }
        }
        let mut config = Self::default();
        if let Some(flag) = change.feature_flag.take().filter(|flag| !flag.is_null()) {
            let attr = "feature_flag";
            let mut filters = match object(flag["filters"].clone(), attr)? {
                Value::Object(filters) => filters,
                _ => Map::new(),
            };
            let multivariate = filters.remove("multivariate");
            let variants = multivariate.and_then(|value| value.get("variants").cloned());
            config.variants = variants.filter(|variants| !variants.is_null());
            let groups = filters.remove("groups");
            let rollout = groups.map(|groups| groups[0]["rollout_percentage"].clone());
            config.rollout = rollout.filter(|rollout| !rollout.is_null());
            // Only the holdout itself sets this.
            filters.remove("holdout");
            config.others = filters;
            config.continuity = flag["ensure_experience_continuity"].as_bool();
            return Ok(Some(config));
        }
        if old.is_empty() {
            return Ok(None);
        }
        let mut take = |key: &str| old.remove(key).filter(|value| !value.is_null());
        config.variants = take("feature_flag_variants");
        config.rollout = take("rollout_percentage");
        config.continuity = take("ensure_experience_continuity").and_then(|v| v.as_bool());
        if let Some(payloads) = take("feature_flag_payloads") {
            config.others.insert("payloads".into(), payloads);
        }
        if let Some(index) = old.remove("aggregation_group_type_index") {
            config
                .others
                .insert("aggregation_group_type_index".into(), index);
        }
        Ok(Some(config))
    }

    /// PostHog's clients send the share of a variant in `split_percent` as well.
    fn variants(&self) -> Result<Option<Value>> {
        let Some(variants) = &self.variants else {
            return Ok(None);
        };
        let Some(list) = variants.as_array() else {
            return Err(ApiError::invalid(
                "feature_flag",
                "The variants must be a list.",
            ));
        };
        let mut list = list.clone();
        for variant in &mut list {
            let Some(variant) = variant.as_object_mut() else {
                return Err(ApiError::invalid(
                    "feature_flag",
                    "A variant must be an object.",
                ));
            };
            if let Some(split) = variant.remove("split_percent").filter(|v| !v.is_null()) {
                variant.entry("rollout_percentage").or_insert(split);
            }
        }
        Ok(Some(list.into()))
    }
}

fn default_variants() -> Value {
    json!([
        {"key": "control", "name": "Control Group", "rollout_percentage": 50},
        {"key": "test", "name": "Test Variant", "rollout_percentage": 50},
    ])
}

fn holdout_filter(holdout: Option<&Holdout>) -> Value {
    let excluded = holdout.map(|holdout| &holdout.filters[0]["rollout_percentage"]);
    match (holdout, excluded.filter(|share| share.is_number())) {
        (Some(holdout), Some(share)) => json!({"id": holdout.id, "exclusion_percentage": share}),
        _ => Value::Null,
    }
}

impl<'a> Work<'a> {
    pub async fn start(
        context: &'a Context,
        team: &'a Team,
        user: Option<UserId>,
    ) -> Result<Work<'a>> {
        let db = context.postgres.begin().await?;
        Ok(Self {
            context,
            team,
            user,
            db,
            conflict: None,
        })
    }

    /// Ends the change, and gives the experiment as it is now.
    pub async fn finish(mut self, id: i64) -> Result<ExperimentView> {
        let experiment = Experiment::find(&mut self.db, self.team.id, id, false).await?;
        let mut shown = show(&mut self.db, self.team.id, vec![experiment]).await?;
        self.db.commit().await?;
        store().changed(self.team.id);
        shown.pop().ok_or(ApiError::NotFound)
    }

    /// For changes of many, whose new state nobody asks for.
    pub async fn commit(self) -> Result<()> {
        self.db.commit().await?;
        store().changed(self.team.id);
        Ok(())
    }

    pub async fn experiment(&mut self, id: i64) -> Result<Experiment> {
        Experiment::find(&mut self.db, self.team.id, id, true).await
    }

    /// The flag, which nobody else changes meanwhile.
    async fn flag(&mut self, id: i64) -> Result<Flag> {
        edit::lock_flag(&mut self.db, self.team, id).await
    }

    async fn change_flag(&mut self, id: i64, change: FlagChange) -> Result<Flag> {
        edit::update(&mut self.db, self.context, self.team, self.user, id, change).await
    }

    async fn holdout(&mut self, id: Option<i64>) -> Result<Option<Holdout>> {
        let Some(id) = id else { return Ok(None) };
        let found = crate::holdouts::find_many(&mut self.db, self.team.id, &[id]).await?;
        let detail = format!("Invalid pk \"{id}\" - object does not exist.");
        let found = found.into_iter().next();
        found
            .map(Some)
            .ok_or_else(|| ApiError::invalid("holdout_id", detail))
    }

    async fn log(&mut self, id: i64, action: &str, detail: Value) -> Result<()> {
        let entry = Entry {
            organization: self.team.organization_id,
            team: Some(self.team.id),
            user: self.user,
            scope: "Experiment",
            item: &id.to_string(),
            action,
            detail,
        };
        Ok(activity::record(&mut self.db, entry).await?)
    }

    /// Stores the new state, with one version more.
    async fn write(&mut self, next: &Experiment) -> Result<()> {
        if let (Some(start), Some(end)) = (next.start_date, next.end_date)
            && start >= end
        {
            return Err(ApiError::invalid(
                "end_date",
                "End date must be after start date",
            ));
        }
        sqlx::query(
            "UPDATE experiments SET holdout_id = $3, name = $4, description = $5, \
             parameters = $6, running_time_calculation = $7, excluded_variants = $8, \
             exposure_criteria = $9, metrics = $10, metrics_secondary = $11, \
             primary_metrics_ordered_uuids = $12, secondary_metrics_ordered_uuids = $13, \
             stats_config = $14, scheduling_config = $15, only_count_matured_users = $16, \
             start_date = $17, end_date = $18, conclusion = $19, conclusion_comment = $20, \
             archived = $21, flag_archived_too = $22, tags = $23, notify_user_ids = $25, \
             told_significant = CASE WHEN $17::timestamptz IS NULL THEN '{}' \
                ELSE told_significant END, \
             deleted_at = CASE WHEN $24 THEN coalesce(deleted_at, now()) END, \
             version = version + 1, updated_at = now() WHERE team_id = $1 AND id = $2",
        )
        .bind(self.team.id)
        .bind(next.id)
        .bind(next.holdout_id)
        .bind(&next.name)
        .bind(&next.description)
        .bind(&next.parameters)
        .bind(&next.running_time_calculation)
        .bind(&next.excluded_variants)
        .bind(&next.exposure_criteria)
        .bind(&next.metrics)
        .bind(&next.metrics_secondary)
        .bind(&next.primary_metrics_ordered_uuids)
        .bind(&next.secondary_metrics_ordered_uuids)
        .bind(&next.stats_config)
        .bind(&next.scheduling_config)
        .bind(next.only_count_matured_users)
        .bind(next.start_date)
        .bind(next.end_date)
        .bind(&next.conclusion)
        .bind(&next.conclusion_comment)
        .bind(next.archived)
        .bind(next.flag_archived_too)
        .bind(&next.tags)
        .bind(next.deleted)
        .bind(&next.notify_user_ids)
        .execute(&mut *self.db)
        .await?;
        Ok(())
    }

    /// Stores the new state, and logs which fields changed.
    pub async fn save(&mut self, before: &Experiment, next: &Experiment) -> Result<()> {
        self.write(next).await?;
        let (old, new) = (before.fields(), next.fields());
        let changed = new
            .into_iter()
            .filter(|(field, value)| old[field] != *value);
        let changes: Vec<Value> = changed
            .map(|(field, _)| json!({"type": "Experiment", "action": "changed", "field": field}))
            .collect();
        let action = match (before.deleted, next.deleted) {
            (false, true) => "deleted",
            (true, false) => "restored",
            _ => "updated",
        };
        self.log(
            next.id,
            action,
            json!({"name": next.name, "changes": changes}),
        )
        .await
    }

    /// Events that never arrived are most likely mistyped.
    async fn check_events(&mut self, metrics: &[&Value], known: &[&Value]) -> Result<()> {
        let names = |lists: &[&Value]| -> Vec<String> {
            let metrics = lists.iter().filter_map(|list| list.as_array()).flatten();
            let metrics = metrics.filter_map(|metric| Metric::parse(metric).ok());
            metrics
                .flat_map(|metric| {
                    let names = metric.events().into_iter().map(str::to_owned);
                    names.collect::<Vec<_>>()
                })
                .collect()
        };
        let known = names(known);
        let mut wanted = names(metrics);
        wanted.retain(|name| !known.contains(name));
        wanted.sort();
        wanted.dedup();
        let unknown: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM unnest($2::text[]) AS name WHERE NOT EXISTS (\
             SELECT FROM event_definitions d WHERE d.project_id = $1 AND d.name = name.name) \
             ORDER BY name",
        )
        .bind(self.team.project_id)
        .bind(&wanted)
        .fetch_all(&mut *self.db)
        .await?;
        if unknown.is_empty() {
            return Ok(());
        }
        Err(ApiError::invalid(
            "metrics",
            format!(
                "Event(s) '{}' not found. No events with these names have been ingested by this \
                 project. If you meant a different event, please correct it. To use an event that \
                 you will send later, call again with allow_unknown_events=True.",
                unknown.join("', '")
            ),
        ))
    }

    async fn check_actions(&mut self, metrics: &[&Value], criteria: &Criteria) -> Result<()> {
        let metrics = metrics.iter().filter_map(|list| list.as_array()).flatten();
        let metrics = metrics.filter_map(|metric| Metric::parse(metric).ok());
        let mut ids: Vec<i64> = metrics.flat_map(|metric| metric.action_ids()).collect();
        ids.extend(criteria.action_ids());
        let missing: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM unnest($2::bigint[]) AS id WHERE NOT EXISTS (SELECT FROM actions a \
             WHERE a.project_id = $1 AND a.id = id.id AND a.deleted_at IS NULL) LIMIT 1",
        )
        .bind(self.team.project_id)
        .bind(&ids)
        .fetch_optional(&mut *self.db)
        .await?;
        match missing {
            None => Ok(()),
            Some(id) => Err(ApiError::invalid(
                "metrics",
                format!(
                    "Action(s) with ID {id} not found or deleted. Each ActionsNode must \
                     reference an existing action belonging to this project."
                ),
            )),
        }
    }

    /// Lays the change over `next`, except for the dates, the flag and shared metrics.
    async fn apply(&mut self, next: &mut Experiment, change: &ExperimentChange) -> Result<()> {
        let before = next.clone();
        if let Some(name) = &change.name {
            if name.trim().is_empty() {
                return Err(ApiError::invalid("name", "This field may not be blank."));
            }
            length(name, 400, "name")?;
            next.name = name.clone();
        }
        if let Some(description) = &change.description {
            length(description.as_deref().unwrap_or(""), 3000, "description")?;
            next.description = description.clone();
        }
        if let Some(parameters) = &change.parameters {
            next.parameters = object(parameters.clone(), "parameters")?;
        }
        if let Some(value) = &change.running_time_calculation {
            next.running_time_calculation = object(value.clone(), "running_time_calculation")?;
            check_running_time(&next.running_time_calculation)?;
        }
        if let Some(variants) = &change.excluded_variants {
            next.excluded_variants = variants.clone().unwrap_or_default();
        }
        if let Some(criteria) = &change.exposure_criteria {
            next.exposure_criteria = criteria.clone().unwrap_or_else(|| json!({}));
        }
        let criteria = Criteria::parse(&next.exposure_criteria);
        let criteria = criteria.map_err(|error| ApiError::invalid("exposure_criteria", error))?;
        // An id belongs to one metric, also over both lists and the shared ones.
        let mut seen: Vec<String> = match &change.saved_metrics_ids {
            Some(links) => {
                let ids: Vec<i64> = links.iter().flatten().map(|link| link.id).collect();
                sqlx::query_scalar(
                    "SELECT query ->> 'uuid' FROM experiment_saved_metrics \
                     WHERE team_id = $1 AND id = ANY($2) AND query ->> 'uuid' IS NOT NULL",
                )
                .bind(self.team.id)
                .bind(ids)
            }
            None => sqlx::query_scalar(
                "SELECT m.query ->> 'uuid' FROM experiment_saved_metrics m \
                 JOIN experiment_saved_metric_links l ON l.saved_metric_id = m.id \
                 WHERE m.team_id = $1 AND l.experiment_id = $2 AND m.query ->> 'uuid' IS NOT NULL",
            )
            .bind(self.team.id)
            .bind(next.id),
        }
        .fetch_all(&mut *self.db)
        .await?;
        let ids = |list: &Value| -> Vec<String> {
            let ids = list.as_array().into_iter().flatten();
            ids.filter_map(|metric| metric["uuid"].as_str().map(str::to_owned))
                .collect()
        };
        if change.metrics.is_none() {
            seen.extend(ids(&next.metrics));
        }
        if change.metrics_secondary.is_none() {
            seen.extend(ids(&next.metrics_secondary));
        }
        let known = [&before.metrics, &before.metrics_secondary];
        if let Some(metrics) = &change.metrics {
            let metrics = metrics.clone().unwrap_or_else(|| json!([]));
            next.metrics = check_list(&metrics, &known, "metrics", &mut seen)?;
        }
        if let Some(metrics) = &change.metrics_secondary {
            let metrics = metrics.clone().unwrap_or_else(|| json!([]));
            next.metrics_secondary = check_list(&metrics, &known, "metrics_secondary", &mut seen)?;
        }
        if change.metrics.is_some() || change.metrics_secondary.is_some() {
            let metrics = [&next.metrics, &next.metrics_secondary];
            if !change.allow_unknown_events {
                self.check_events(&metrics, &known).await?;
            }
            self.check_actions(&metrics, &criteria).await?;
        } else if change.exposure_criteria.is_some() {
            self.check_actions(&[], &criteria).await?;
        }
        if let Some(order) = &change.primary_metrics_ordered_uuids {
            next.primary_metrics_ordered_uuids = order.as_ref().map(|order| json!(order));
        }
        if let Some(order) = &change.secondary_metrics_ordered_uuids {
            next.secondary_metrics_ordered_uuids = order.as_ref().map(|order| json!(order));
        }
        if let Some(config) = &change.stats_config {
            next.stats_config = object(config.clone(), "stats_config")?;
        }
        if let Some(config) = &change.scheduling_config {
            next.scheduling_config = object(config.clone(), "scheduling_config")?;
        }
        next.only_count_matured_users = change
            .only_count_matured_users
            .unwrap_or(next.only_count_matured_users);
        if let Some(conclusion) = &change.conclusion {
            next.conclusion = conclusion.clone().filter(|text| !text.is_empty());
        }
        if let Some(comment) = &change.conclusion_comment {
            next.conclusion_comment = comment.clone();
        }
        check_conclusion(&next.conclusion, &next.conclusion_comment)?;
        if let Some(tags) = &change.tags {
            next.tags = self::tags(tags)?;
        }
        if let Some(users) = &change.notify_user_ids {
            let mut users = users.clone();
            users.sort_unstable();
            users.dedup();
            let known = &next.notify_user_ids;
            let new: Vec<i64> = users
                .iter()
                .filter(|id| !known.contains(id))
                .copied()
                .collect();
            // Not from the pool: this change has a connection already, and many at once would all
            // wait for a second one.
            let readers = readers(&mut *self.db, self.team.id, &new).await?;
            if users.len() > 50 || readers.len() != new.len() {
                let detail = "Choose at most 50 people who can see the project.";
                return Err(ApiError::invalid("notify_user_ids", detail));
            }
            next.notify_user_ids = users;
        }
        Ok(())
    }

    async fn link(&mut self, experiment: i64, links: &[SavedLink]) -> Result<()> {
        let fail = |detail: &str| Err(ApiError::invalid("saved_metrics_ids", detail));
        let mut ids = Vec::new();
        for link in links {
            let metadata = &link.metadata;
            if !metadata.is_null() && !metadata.is_object() {
                return fail("Metadata must be an object");
            }
            if metadata.is_object()
                && !matches!(metadata["type"].as_str(), Some("primary" | "secondary"))
            {
                return fail("Metadata must have a type, which is 'primary' or 'secondary'");
            }
            if ids.contains(&link.id) {
                return fail("A shared metric can only be added once");
            }
            ids.push(link.id);
        }
        sqlx::query(
            "DELETE FROM experiment_saved_metric_links \
             WHERE team_id = $1 AND experiment_id = $2 AND saved_metric_id <> ALL($3)",
        )
        .bind(self.team.id)
        .bind(experiment)
        .bind(&ids)
        .execute(&mut *self.db)
        .await?;
        for link in links {
            let metadata = match &link.metadata {
                Value::Null => json!({"type": "primary"}),
                metadata => metadata.clone(),
            };
            let result = sqlx::query(
                "INSERT INTO experiment_saved_metric_links \
                 (team_id, experiment_id, saved_metric_id, metadata) \
                 SELECT team_id, $2, id, $4 FROM experiment_saved_metrics \
                 WHERE team_id = $1 AND id = $3 \
                 ON CONFLICT (experiment_id, saved_metric_id) \
                 DO UPDATE SET metadata = excluded.metadata",
            )
            .bind(self.team.id)
            .bind(experiment)
            .bind(link.id)
            .bind(metadata)
            .execute(&mut *self.db)
            .await?;
            if result.rows_affected() == 0 {
                return fail("Saved metric does not exist or does not belong to this project");
            }
        }
        Ok(())
    }

    /// The flag with this key, or a new one with the variants that were asked for.
    async fn flag_for(
        &mut self,
        key: &str,
        name: &str,
        config: Option<FlagConfig>,
        holdout: Option<&Holdout>,
        is_draft: bool,
    ) -> Result<Flag> {
        let existing: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM feature_flags WHERE team_id = $1 AND key = $2 AND deleted_at IS NULL",
        )
        .bind(self.team.id)
        .bind(key)
        .fetch_optional(&mut *self.db)
        .await?;
        if let Some(id) = existing {
            let flag = self.flag(id).await?;
            check_variants(&flag.filters)?;
            let mut change = FlagChange::default();
            if let Some(holdout) = holdout {
                let filters = Map::from_iter([("holdout".into(), holdout_filter(Some(holdout)))]);
                change.filters = Some(filters);
            }
            if !is_draft && !flag.active {
                change.active = Some(true);
            }
            return match change.filters.is_some() || change.active.is_some() {
                true => self.change_flag(id, change).await,
                false => Ok(flag),
            };
        }
        let config = config.unwrap_or_default();
        let variants = config.variants()?.unwrap_or_else(default_variants);
        let rollout = config.rollout.unwrap_or_else(|| json!(100));
        let mut filters = config.others;
        filters.insert(
            "groups".into(),
            json!([{"properties": [], "rollout_percentage": rollout}]),
        );
        filters.insert("multivariate".into(), json!({"variants": variants}));
        filters.insert("holdout".into(), holdout_filter(holdout));
        check_variants(&json!(filters))?;
        let default = self.team.settings["flags_persistence_default"].as_bool();
        let change = FlagChange {
            key: Some(key.to_owned()),
            name: Some(format!("Feature Flag for Experiment {name}")),
            filters: Some(filters),
            active: Some(!is_draft),
            ensure_experience_continuity: config.continuity.or(default),
            ..FlagChange::default()
        };
        edit::create(&mut self.db, self.context, self.team, self.user, change).await
    }

    pub async fn create(&mut self, mut change: ExperimentChange) -> Result<i64> {
        let config = FlagConfig::take(&mut change)?;
        let required = |attr: &str| ApiError::Invalid {
            code: "required",
            detail: "This field is required.".into(),
            attr: Some(attr.into()),
        };
        let name = change.name.clone().ok_or_else(|| required("name"))?;
        let key = change
            .feature_flag_key
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_owned();
        if key.is_empty() {
            return Err(required("feature_flag_key"));
        }
        let kind = change.r#type.clone().unwrap_or_else(|| "product".into());
        if !matches!(kind.as_str(), "product" | "web") {
            let detail = format!("\"{kind}\" is not a valid choice.");
            return Err(ApiError::invalid("type", detail));
        }
        let now = Utc::now();
        let start_date = change.start_date.flatten();
        let mut next = Experiment {
            id: 0,
            feature_flag_id: 0,
            holdout_id: change.holdout_id.flatten(),
            name: String::new(),
            description: None,
            r#type: kind,
            parameters: json!({}),
            running_time_calculation: json!({}),
            excluded_variants: vec![],
            exposure_criteria: json!({}),
            metrics: json!([]),
            metrics_secondary: json!([]),
            primary_metrics_ordered_uuids: None,
            secondary_metrics_ordered_uuids: None,
            stats_config: json!({}),
            scheduling_config: json!({}),
            only_count_matured_users: false,
            start_date,
            end_date: change.end_date.flatten(),
            conclusion: None,
            conclusion_comment: None,
            archived: false,
            flag_archived_too: false,
            tags: vec![],
            version: 0,
            created_at: now,
            updated_at: now,
            deleted: false,
            notify_user_ids: vec![],
            created_by: None,
        };
        if next.end_date.is_some() && start_date.is_none() {
            let detail = "An experiment that has not started cannot have an end.";
            return Err(ApiError::invalid("end_date", detail));
        }
        // Before the flag, so that a wrong experiment does not hold the lock on flags.
        self.apply(&mut next, &change).await?;
        let criteria = &mut next.exposure_criteria;
        if criteria["filterTestAccounts"].is_null() {
            criteria["filterTestAccounts"] = true.into();
        }
        if next.stats_config["method"]
            .as_str()
            .unwrap_or("")
            .is_empty()
        {
            let default = self.team.settings["default_experiment_stats_method"].as_str();
            let method = default.filter(|method| *method == "frequentist");
            next.stats_config["method"] = method.unwrap_or("bayesian").into();
        }
        let level = &self.team.settings["default_experiment_confidence_level"];
        let level = level.as_f64().or_else(|| level.as_str()?.parse().ok());
        if let Some(level) = level.filter(|level| (0.5..1.0).contains(level)) {
            // Without the last digits that subtracting leaves.
            let alpha = ((1.0 - level) * 1e6).round() / 1e6;
            for (method, name, value) in [
                ("bayesian", "ci_level", level),
                ("frequentist", "alpha", alpha),
            ] {
                let own = &next.stats_config[method];
                if own.is_null() || own.is_object() && own[name].is_null() {
                    next.stats_config[method][name] = value.into();
                }
            }
        }
        if change.only_count_matured_users.is_none() {
            let default = &self.team.settings["default_only_count_matured_users"];
            next.only_count_matured_users = default == true;
        }
        let holdout = self.holdout(next.holdout_id).await?;
        let is_draft = start_date.is_none();
        let flag = self
            .flag_for(&key, &name, config, holdout.as_ref(), is_draft)
            .await?;
        let variants = variant_keys(&flag.filters);
        check_settings(&mut next, &variants, &variants)?;

        let id: i64 = sqlx::query_scalar(
            "INSERT INTO experiments (team_id, feature_flag_id, name, type, created_by, version) \
             VALUES ($1, $2, $3, $4, $5, -1) RETURNING id",
        )
        .bind(self.team.id)
        .bind(flag.id)
        .bind(&next.name)
        .bind(&next.r#type)
        .bind(self.user)
        .fetch_one(&mut *self.db)
        .await?;
        next.id = id;
        if let Some(links) = &change.saved_metrics_ids {
            self.link(id, links.as_deref().unwrap_or_default()).await?;
        }
        self.write(&next).await?;
        self.log(id, "created", json!({"name": next.name, "changes": []}))
            .await?;
        Ok(id)
    }
}

pub fn check_conclusion(conclusion: &Option<String>, comment: &Option<String>) -> Result<()> {
    const CHOICES: [&str; 5] = ["won", "lost", "inconclusive", "stopped_early", "invalid"];
    if let Some(conclusion) = conclusion
        && !CHOICES.contains(&conclusion.as_str())
    {
        let detail = format!("\"{conclusion}\" is not a valid choice.");
        return Err(ApiError::invalid("conclusion", detail));
    }
    length(comment.as_deref().unwrap_or(""), 4000, "conclusion_comment")
}

impl Work<'_> {
    pub async fn update(&mut self, id: i64, mut change: ExperimentChange) -> Result<()> {
        let before = self.experiment(id).await?;
        let flag = self.flag(before.feature_flag_id).await?;
        if change
            .version
            .is_some_and(|version| version != before.version)
        {
            let links: Value = sqlx::query_scalar(
                "SELECT coalesce(jsonb_agg(jsonb_build_object('id', saved_metric_id, \
                 'metadata', metadata) ORDER BY id), '[]') FROM experiment_saved_metric_links \
                 WHERE team_id = $1 AND experiment_id = $2",
            )
            .bind(self.team.id)
            .bind(id)
            .fetch_one(&mut *self.db)
            .await?;
            if let Err(clash) = merge(&mut change, &before, &links, flag.version) {
                let detail = match (clash.fields.is_empty(), clash.metrics.is_empty()) {
                    (false, _) => format!(
                        "This experiment changed since you loaded it, and your update changes \
                         fields that can't be merged ({}). Review the latest changes and try \
                         again.",
                        clash.fields.join(", ")
                    ),
                    (_, false) => "A metric on this experiment changed since you loaded it. \
                                   Review the latest changes and try again."
                        .into(),
                    _ => "This experiment changed since you loaded it. Review the latest \
                          changes and try again."
                        .into(),
                };
                let mut body = json!({
                    "type": "validation_error", "code": "conflict", "detail": detail,
                    "attr": null, "current_version": before.version,
                });
                if !clash.fields.is_empty() {
                    body["conflicting_fields"] = json!(clash.fields);
                }
                if !clash.metrics.is_empty() {
                    body["conflicting_metric_uuids"] = json!(clash.metrics);
                }
                self.conflict = Some(body);
                return Err(ApiError::Conflict(detail));
            }
        }
        let config = FlagConfig::take(&mut change)?;
        if change
            .feature_flag_key
            .as_ref()
            .is_some_and(|key| *key != flag.key)
        {
            let detail = "Can't update keys: feature_flag_key on Experiment";
            return Err(ApiError::invalid("feature_flag_key", detail));
        }
        if change
            .r#type
            .as_ref()
            .is_some_and(|kind| *kind != before.r#type)
        {
            let detail = "Can't update keys: type on Experiment";
            return Err(ApiError::invalid("type", detail));
        }
        let mut next = before.clone();
        self.apply(&mut next, &change).await?;
        next.start_date = change.start_date.unwrap_or(next.start_date);
        next.end_date = change.end_date.unwrap_or(next.end_date);
        next.archived = change.archived.unwrap_or(next.archived);
        next.deleted = change.deleted.unwrap_or(next.deleted);
        next.holdout_id = change.holdout_id.unwrap_or(next.holdout_id);
        let is_draft = before.state() == State::Draft;
        let launches = is_draft && next.start_date.is_some();
        if next.start_date.is_none() && (next.end_date.is_some() || !is_draft) {
            let detail = "Reset the experiment to make it a draft again.";
            return Err(ApiError::invalid("start_date", detail));
        }
        let new_holdout = next.holdout_id != before.holdout_id;
        if new_holdout && !is_draft {
            return Err(ApiError::invalid(
                "holdout_id",
                "Can't update holdout on running Experiment",
            ));
        }
        let holdout = self.holdout(next.holdout_id).await?;

        // The flag of a running experiment only changes when this was meant.
        let config = config.filter(|_| is_draft || change.update_feature_flag_params);
        let variants = variant_keys(&flag.filters);
        let mut flag_change = FlagChange::default();
        let mut filters = Map::new();
        if let Some(config) = config {
            if let Some(new) = config.variants()? {
                let mut keys = check_variants(&json!({"multivariate": {"variants": new}}))?;
                let mut old = variants.clone();
                keys.sort();
                old.sort();
                if !is_draft && keys != old {
                    let detail = "Can't update feature_flag_variants on Experiment";
                    return Err(ApiError::invalid("feature_flag", detail));
                }
                filters.insert("multivariate".into(), json!({"variants": new}));
            }
            if let Some(rollout) = config.rollout {
                let mut groups = flag.filters["groups"].clone();
                if groups[0].is_object() {
                    groups[0]["rollout_percentage"] = rollout;
                    filters.insert("groups".into(), groups);
                }
            }
            filters.extend(config.others);
            flag_change.ensure_experience_continuity = config.continuity;
        }
        if new_holdout {
            filters.insert("holdout".into(), holdout_filter(holdout.as_ref()));
        }
        if launches {
            flag_change.active = Some(true);
        }
        let has_filters = !filters.is_empty();
        flag_change.filters = has_filters.then_some(filters);
        let changes_flag = has_filters
            || launches && !flag.active
            || flag_change
                .ensure_experience_continuity
                .is_some_and(|continuity| continuity != flag.ensure_experience_continuity);
        let returns = before.deleted && !next.deleted;
        if (launches || returns) && flag.deleted {
            return Err(refused(
                "The feature flag of this experiment has been deleted. Restore the flag first.",
            ));
        }
        let flag = match changes_flag {
            true => self.change_flag(flag.id, flag_change).await?,
            false => flag,
        };
        let now = variant_keys(&flag.filters);
        if launches {
            check_variants(&flag.filters)?;
        }
        if launches
            || now != variants
            || change.stats_config.is_some()
            || change.excluded_variants.is_some()
        {
            check_settings(&mut next, &variants, &now)?;
        }
        if let Some(links) = &change.saved_metrics_ids {
            self.link(id, links.as_deref().unwrap_or_default()).await?;
        }
        self.save(&before, &next).await
    }

    pub async fn launch(&mut self, id: i64) -> Result<()> {
        let before = self.experiment(id).await?;
        if before.state() != State::Draft {
            return Err(refused("Experiment has already been launched."));
        }
        let change = ExperimentChange {
            start_date: Some(Some(Utc::now())),
            ..ExperimentChange::default()
        };
        self.update(id, change).await
    }

    fn check_running(experiment: &Experiment) -> Result<()> {
        match experiment.state() {
            State::Draft => Err(refused("Experiment has not been launched yet.")),
            State::Running => Ok(()),
            State::Stopped => Err(refused("Experiment has already ended.")),
        }
    }

    /// Pauses by disabling the flag, and resumes by enabling it.
    pub async fn pause(&mut self, id: i64, pause: bool) -> Result<()> {
        let experiment = self.experiment(id).await?;
        Self::check_running(&experiment)?;
        let flag = self.flag(experiment.feature_flag_id).await?;
        if flag.active != pause {
            return Err(refused(match pause {
                true => "Experiment is already paused.",
                false => "Experiment is not paused.",
            }));
        }
        let change = FlagChange {
            active: Some(!pause),
            ..FlagChange::default()
        };
        self.change_flag(flag.id, change).await?;
        let action = if pause { "paused" } else { "resumed" };
        let detail = json!({"name": experiment.name, "changes": []});
        self.log(id, action, detail).await
    }

    /// Why nobody can be kept out now.
    async fn check_freezing(&mut self, id: i64) -> Result<(Experiment, Flag)> {
        let experiment = self.experiment(id).await?;
        Self::check_running(&experiment)?;
        let flag = self.flag(experiment.feature_flag_id).await?;
        if !flag.active {
            return Err(refused(
                "Cannot freeze a paused experiment. Resume it first.",
            ));
        }
        if is_frozen(&flag.filters) {
            return Err(refused("Experiment exposure is already frozen."));
        }
        match cannot_freeze(experiment.holdout_id, &flag) {
            Some(detail) => Err(refused(detail)),
            None => Ok((experiment, flag)),
        }
    }

    /// Nobody new comes in, and those who take part keep their variants: every condition
    /// of the flag also asks for a static cohort with them. The list is made before the
    /// flag is locked, since that takes a while.
    pub async fn freeze(
        context: &Context,
        team: &Arc<Team>,
        user: Option<UserId>,
        id: i64,
    ) -> Result<()> {
        let mut work = Work::start(context, team, user).await?;
        work.check_freezing(id).await?;
        drop(work);
        let mut subject = Subject::load(context, team, id).await?;
        let people = participants(context, &mut subject).await?;
        let known: Vec<uuid::Uuid> =
            sqlx::query_scalar("SELECT uuid FROM persons WHERE team_id = $1 AND uuid = ANY($2)")
                .bind(team.id)
                .bind(&people)
                .fetch_all(&context.postgres)
                .await?;
        if people.is_empty() {
            return Err(refused(
                "No users have been exposed to this experiment yet, so freezing would stop it for \
                 everyone. Wait until the experiment has recorded exposures.",
            ));
        }
        let unknown = people.len() - known.len();
        if unknown * 20 > people.len() {
            return Err(refused(format!(
                "{unknown} of this experiment's {} exposed users are anonymous or deleted, so they \
                 have no person profile and cannot be held in a cohort. Freezing would remove \
                 their variant. Freezing exposure requires an experiment whose exposed users are \
                 identified.",
                people.len()
            )));
        }

        let mut work = Work::start(context, team, user).await?;
        let (experiment, flag) = work.check_freezing(id).await?;
        let name: String = format!("{SNAPSHOT}\"{}\"", experiment.name)
            .chars()
            .take(400)
            .collect();
        let cohort: i64 = sqlx::query_scalar(
            "INSERT INTO cohorts (project_id, name, is_static, created_by) \
             VALUES ($1, $2, true, $3) RETURNING id",
        )
        .bind(team.project_id)
        .bind(name)
        .bind(user)
        .fetch_one(&mut *work.db)
        .await?;
        sqlx::query(
            "INSERT INTO static_cohort_members (cohort_id, team_id, person_uuid) \
             SELECT $1, $2, uuid FROM unnest($3::uuid[]) AS uuid",
        )
        .bind(cohort)
        .bind(team.id)
        .bind(&known)
        .execute(&mut *work.db)
        .await?;
        // Counts its members, for queries and for the list of cohorts.
        let mut count = NewJob::new(
            "cohort_calculate",
            json!({"cohort": cohort, "team": team.id}),
        );
        count.unique_key = Some(format!("{cohort}:{}", team.id));
        count.max_attempts = 5;
        context.jobs.enqueue_in(&mut work.db, count).await?;

        let mut groups = flag.filters["groups"].clone();
        for group in groups.as_array_mut().into_iter().flatten() {
            let own = json!({"key": "id", "type": "cohort", "value": cohort, "operator": "in"});
            let mut properties = group["properties"].as_array().cloned().unwrap_or_default();
            properties.push(own);
            group["properties"] = properties.into();
            group["exposure_frozen"] = true.into();
            group["exposure_frozen_cohort"] = cohort.into();
            let before = group["description"].as_str().unwrap_or_default();
            group["description"] = format!("{FROZEN} {before}").trim_end().into();
        }
        work.set_groups(&flag, groups).await?;
        let detail = json!({"name": experiment.name, "changes": []});
        work.log(id, "exposure_frozen", detail).await?;
        work.commit().await
    }

    async fn set_groups(&mut self, flag: &Flag, groups: Value) -> Result<()> {
        let change = FlagChange {
            filters: Some(Map::from_iter([("groups".into(), groups)])),
            ..FlagChange::default()
        };
        self.change_flag(flag.id, change).await.map(|_| ())
    }

    /// Lets new people in again. What was changed in the conditions meanwhile stays.
    pub async fn unfreeze(&mut self, id: i64) -> Result<()> {
        let experiment = self.experiment(id).await?;
        Self::check_running(&experiment)?;
        let flag = self.flag(experiment.feature_flag_id).await?;
        if !is_frozen(&flag.filters) {
            return Err(refused("Experiment exposure is not frozen."));
        }
        self.thaw(&flag).await?;
        let detail = json!({"name": experiment.name, "changes": []});
        self.log(id, "exposure_unfrozen", detail).await
    }

    async fn thaw(&mut self, flag: &Flag) -> Result<()> {
        let mut groups = flag.filters["groups"].clone();
        let mut cohorts = Vec::new();
        for group in groups.as_array_mut().into_iter().flatten() {
            let Some(group) = group.as_object_mut() else {
                continue;
            };
            if group.remove("exposure_frozen") != Some(true.into()) {
                continue;
            }
            let cohort = group.remove("exposure_frozen_cohort");
            if let Some(cohort) = cohort.and_then(|cohort| cohort.as_i64()) {
                cohorts.push(cohort);
                let properties = group.get_mut("properties").and_then(Value::as_array_mut);
                if let Some(properties) = properties {
                    properties
                        .retain(|filter| filter["type"] != "cohort" || filter["value"] != cohort);
                }
            }
            let text = group.get("description").and_then(Value::as_str);
            let text = text.map(|text| text.replace(FROZEN, "").trim().to_owned());
            match text {
                Some(text) if !text.is_empty() => {
                    group.insert("description".into(), text.into());
                }
                _ => {
                    group.remove("description");
                }
            }
        }
        self.set_groups(flag, groups).await?;
        // Only the lists that were made for this, and that no other flag uses.
        sqlx::query(
            "UPDATE cohorts c SET deleted_at = now() WHERE c.project_id = $1 AND c.id = ANY($2) \
             AND starts_with(c.name, $3) AND c.deleted_at IS NULL AND NOT EXISTS (\
                SELECT FROM feature_flags f WHERE f.team_id = $4 AND f.deleted_at IS NULL \
                AND f.filters @? format('$.groups[*].properties[*] ? \
                    (@.type == \"cohort\" && @.value == %s)', c.id)::jsonpath)",
        )
        .bind(self.team.project_id)
        .bind(&cohorts)
        .bind(SNAPSHOT)
        .bind(self.team.id)
        .execute(&mut *self.db)
        .await?;
        Ok(())
    }

    /// People keep the variant that they have: the flag does not change.
    pub async fn end(&mut self, id: i64, ending: Ending) -> Result<()> {
        let before = self.experiment(id).await?;
        Self::check_running(&before)?;
        check_conclusion(&ending.conclusion, &ending.conclusion_comment)?;
        let next = Experiment {
            end_date: Some(Utc::now()),
            conclusion: ending.conclusion,
            conclusion_comment: ending.conclusion_comment,
            ..before.clone()
        };
        self.save(&before, &next).await
    }

    /// Everybody whom the flag has a variant for gets this one. Ends the experiment.
    pub async fn ship(&mut self, id: i64, shipping: Shipping) -> Result<()> {
        let before = self.experiment(id).await?;
        if before.state() == State::Draft {
            return Err(refused("Experiment has not been launched yet."));
        }
        check_conclusion(&shipping.conclusion, &shipping.conclusion_comment)?;
        let flag = self.flag(before.feature_flag_id).await?;
        let key = &shipping.variant_key;
        if !variant_keys(&flag.filters).contains(key) {
            let detail = format!("Variant '{key}' not found on feature flag.");
            return Err(ApiError::invalid("variant_key", detail));
        }
        let mut variants = flag.filters["multivariate"]["variants"].clone();
        for variant in variants.as_array_mut().into_iter().flatten() {
            let share = if variant["key"] == *key { 100 } else { 0 };
            variant["rollout_percentage"] = share.into();
        }
        let mut filters = Map::new();
        filters.insert("multivariate".into(), json!({"variants": variants}));
        if shipping.release_to_everyone {
            let mut groups = vec![json!({
                "properties": [], "rollout_percentage": 100,
                "description": "Added automatically when the experiment was ended to keep only \
                                one variant.",
            })];
            groups.extend(
                flag.filters["groups"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            filters.insert("groups".into(), groups.into());
        }
        let change = FlagChange {
            filters: Some(filters),
            ..FlagChange::default()
        };
        self.change_flag(flag.id, change).await?;
        let next = Experiment {
            end_date: before.end_date.or_else(|| Some(Utc::now())),
            conclusion: shipping.conclusion.or(before.conclusion.clone()),
            conclusion_comment: shipping
                .conclusion_comment
                .or(before.conclusion_comment.clone()),
            ..before.clone()
        };
        self.save(&before, &next).await?;
        let field = json!({"type": "Experiment", "action": "created", "field": "shipped_variant"});
        let detail = json!({"name": next.name, "changes": [field]});
        self.log(id, "variant_shipped", detail).await
    }

    /// The flag goes with it if it is disabled, or if this was asked for, unless another
    /// experiment uses it.
    pub async fn archive(&mut self, id: i64, disable_flag: bool) -> Result<()> {
        let before = self.experiment(id).await?;
        if before.archived {
            return Err(refused("Experiment is already archived."));
        }
        if before.state() != State::Stopped {
            return Err(refused(
                "Experiment must be ended before it can be archived.",
            ));
        }
        let mut next = before.clone();
        next.archived = true;
        let flag = self.flag(before.feature_flag_id).await?;
        let is_shared: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM experiments WHERE feature_flag_id = $1 AND id <> $2 \
             AND NOT archived AND deleted_at IS NULL)",
        )
        .bind(flag.id)
        .bind(id)
        .fetch_one(&mut *self.db)
        .await?;
        let can_archive = !flag.deleted && !flag.archived && !is_shared;
        if can_archive && (disable_flag || !flag.active) {
            let change = FlagChange {
                active: Some(false),
                archived: Some(true),
                ..FlagChange::default()
            };
            self.change_flag(flag.id, change).await?;
            next.flag_archived_too = true;
        }
        self.save(&before, &next).await
    }

    /// The flag comes back too if it went together with the experiment. It stays disabled.
    pub async fn unarchive(&mut self, id: i64) -> Result<()> {
        let before = self.experiment(id).await?;
        if !before.archived {
            return Err(refused("Experiment is not archived."));
        }
        let mut next = before.clone();
        next.archived = false;
        next.flag_archived_too = false;
        let flag = self.flag(before.feature_flag_id).await?;
        if before.flag_archived_too && flag.archived && !flag.deleted {
            let change = FlagChange {
                archived: Some(false),
                ..FlagChange::default()
            };
            self.change_flag(flag.id, change).await?;
        }
        self.save(&before, &next).await
    }

    /// The copy of a web experiment changes the same on the page.
    async fn keep_page(&mut self, source: i64, copy: i64) -> Result<()> {
        sqlx::query(
            "UPDATE experiments e SET variants = s.variants FROM experiments s \
             WHERE s.id = $1 AND e.id = $2 AND s.variants IS NOT NULL",
        )
        .bind(source)
        .bind(copy)
        .execute(&mut *self.db)
        .await?;
        Ok(())
    }

    /// Back to a draft. The flag stays as it is, so people keep their variants.
    pub async fn reset(&mut self, id: i64) -> Result<()> {
        let before = self.experiment(id).await?;
        if before.state() == State::Draft {
            return Err(refused("Experiment is already in draft state."));
        }
        let next = Experiment {
            start_date: None,
            end_date: None,
            archived: false,
            conclusion: None,
            conclusion_comment: None,
            ..before.clone()
        };
        // A new start is for everybody again.
        let flag = self.flag(before.feature_flag_id).await?;
        if is_frozen(&flag.filters) && !flag.deleted {
            self.thaw(&flag).await?;
        }
        self.save(&before, &next).await
    }

    /// A new draft with the same settings. `target` is another project, which the caller
    /// may write to. Shared metrics stay behind then.
    pub async fn copy(&mut self, id: i64, copy: Copying, target: &Team) -> Result<i64> {
        let source = self.experiment(id).await?;
        let own = [&source.metrics, &source.metrics_secondary];
        if own
            .into_iter()
            .filter_map(Value::as_array)
            .flatten()
            .any(is_legacy)
        {
            let detail = "Experiments with metrics of an older version of PostHog cannot be \
                          copied. Replace or remove these metrics first.";
            return Err(ApiError::invalid("metrics", detail));
        }
        let flag = self.flag(source.feature_flag_id).await?;
        let is_other = target.id != self.team.id;
        let key = copy.feature_flag_key.filter(|key| !key.trim().is_empty());
        let name = match copy.name.filter(|name| !name.trim().is_empty()) {
            Some(name) => name,
            None => {
                let base = format!("{} (Copy)", source.name);
                let taken: Vec<String> = sqlx::query_scalar(
                    "SELECT name FROM experiments WHERE team_id = $1 AND deleted_at IS NULL \
                     AND starts_with(name, $2)",
                )
                .bind(target.id)
                .bind(&base)
                .fetch_all(&mut *self.db)
                .await?;
                let numbered = (1..).map(|number| format!("{base} {number}"));
                let mut names = std::iter::once(base.clone()).chain(numbered);
                names.find(|name| !taken.contains(name)).unwrap_or(base)
            }
        };
        let filters = flag.visible_filters();
        let mut config = json!({
            "filters": {
                "multivariate": filters["multivariate"],
                "aggregation_group_type_index": filters["aggregation_group_type_index"],
                "groups": [{"rollout_percentage": filters["groups"][0]["rollout_percentage"]}],
            },
            "ensure_experience_continuity": flag.ensure_experience_continuity,
        });
        if filters["payloads"].is_object() && !flag.has_encrypted_payloads {
            config["filters"]["payloads"] = filters["payloads"].clone();
        }
        // Results are kept by the id of the metric, so the copy gets its own.
        let mut renamed = Vec::new();
        let mut own_ids = |metrics: &Value| {
            let mut metrics = metrics.clone();
            for metric in metrics.as_array_mut().into_iter().flatten() {
                let id = uuid::Uuid::new_v4().to_string();
                if let Some(old) = metric["uuid"].as_str() {
                    renamed.push((old.to_owned(), id.clone()));
                }
                metric["uuid"] = id.into();
            }
            Some(Some(metrics))
        };
        let metrics = own_ids(&source.metrics);
        let metrics_secondary = own_ids(&source.metrics_secondary);
        let order = |order: &Option<Value>| {
            let list: Vec<String> = serde_json::from_value(order.clone()?).ok()?;
            let new = |id: String| {
                let found = renamed.iter().find(|(old, _)| *old == id);
                found.map_or(id, |(_, new)| new.clone())
            };
            Some(list.into_iter().map(new).collect::<Vec<_>>())
        };
        let mut saved_metrics_ids = None;
        if !is_other {
            let links: Vec<(i64, Value)> = sqlx::query_as(
                "SELECT saved_metric_id, metadata FROM experiment_saved_metric_links \
                 WHERE team_id = $1 AND experiment_id = $2 ORDER BY id",
            )
            .bind(self.team.id)
            .bind(id)
            .fetch_all(&mut *self.db)
            .await?;
            let links = links
                .into_iter()
                .map(|(id, metadata)| SavedLink { id, metadata });
            saved_metrics_ids = Some(Some(links.collect()));
        }
        let change = ExperimentChange {
            name: Some(name),
            description: Some(source.description.clone()),
            feature_flag_key: Some(key.unwrap_or_else(|| flag.key.clone())),
            feature_flag: Some(config),
            r#type: Some(source.r#type.clone()),
            parameters: Some(source.parameters.clone()),
            running_time_calculation: Some(source.running_time_calculation.clone()),
            exposure_criteria: Some(Some(source.exposure_criteria.clone())),
            primary_metrics_ordered_uuids: Some(order(&source.primary_metrics_ordered_uuids)),
            secondary_metrics_ordered_uuids: Some(order(&source.secondary_metrics_ordered_uuids)),
            metrics,
            metrics_secondary,
            stats_config: Some(source.stats_config.clone()),
            scheduling_config: Some(source.scheduling_config.clone()),
            only_count_matured_users: Some(source.only_count_matured_users),
            saved_metrics_ids,
            allow_unknown_events: true,
            ..ExperimentChange::default()
        };
        if !is_other {
            let copy = self.create(change).await?;
            self.keep_page(source.id, copy).await?;
            return Ok(copy);
        }
        let mut other = Work::start(self.context, target, self.user).await?;
        let id = other.create(change).await?;
        other.keep_page(source.id, id).await?;
        other.db.commit().await?;
        store().changed(target.id);
        Ok(id)
    }
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct Ending {
    /// `won`, `lost`, `inconclusive`, `stopped_early` or `invalid`.
    pub conclusion: Option<String>,
    pub conclusion_comment: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct Shipping {
    pub variant_key: String,
    /// Also for people who do not meet the conditions of the flag.
    #[serde(default)]
    pub release_to_everyone: bool,
    #[serde(default)]
    pub conclusion: Option<String>,
    #[serde(default)]
    pub conclusion_comment: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct Copying {
    pub name: Option<String>,
    /// Without one, both experiments use the same flag.
    pub feature_flag_key: Option<String>,
}
