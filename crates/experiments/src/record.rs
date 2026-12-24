//! Experiments as they are stored, and as the API shows them.

use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_flags::record::Record as Flag;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;

/// The id of a row as PostHog's user object.
macro_rules! user_json {
    ($id:literal) => {
        concat!(
            "(SELECT jsonb_build_object('id', u.id, 'uuid', u.uuid, 'distinct_id', u.uuid, ",
            "'first_name', u.name, 'last_name', '', 'email', u.email, ",
            "'is_email_verified', u.email_verified_at IS NOT NULL) ",
            "FROM users u WHERE u.id = ",
            $id,
            ") AS created_by"
        )
    };
}
pub(crate) use user_json;

pub const COLUMNS: &str = concat!(
    "id, feature_flag_id, holdout_id, name, description, type, parameters, ",
    "running_time_calculation, excluded_variants, exposure_criteria, metrics, ",
    "metrics_secondary, primary_metrics_ordered_uuids, secondary_metrics_ordered_uuids, ",
    "stats_config, scheduling_config, only_count_matured_users, start_date, end_date, ",
    "conclusion, conclusion_comment, archived, flag_archived_too, tags, version, created_at, ",
    "updated_at, deleted_at IS NOT NULL AS deleted, notify_user_ids, ",
    user_json!("experiments.created_by")
);

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Experiment {
    pub id: i64,
    pub feature_flag_id: i64,
    pub holdout_id: Option<i64>,
    pub name: String,
    pub description: Option<String>,
    pub r#type: String,
    pub parameters: Value,
    pub running_time_calculation: Value,
    pub excluded_variants: Vec<String>,
    pub exposure_criteria: Value,
    pub metrics: Value,
    pub metrics_secondary: Value,
    pub primary_metrics_ordered_uuids: Option<Value>,
    pub secondary_metrics_ordered_uuids: Option<Value>,
    pub stats_config: Value,
    pub scheduling_config: Value,
    pub only_count_matured_users: bool,
    pub start_date: Option<DateTime<Utc>>,
    pub end_date: Option<DateTime<Utc>>,
    pub conclusion: Option<String>,
    pub conclusion_comment: Option<String>,
    pub archived: bool,
    pub flag_archived_too: bool,
    pub tags: Vec<String>,
    pub version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub deleted: bool,
    /// Who gets a mail when a metric becomes significant.
    pub notify_user_ids: Vec<i64>,
    pub created_by: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Draft,
    Running,
    Stopped,
}

impl Experiment {
    pub fn state(&self) -> State {
        match (self.start_date, self.end_date) {
            (None, _) => State::Draft,
            (Some(_), None) => State::Running,
            (Some(_), Some(_)) => State::Stopped,
        }
    }

    /// Also deleted ones, so that they can be restored. `lock`: nobody else changes it
    /// until the transaction ends.
    pub async fn find(
        db: &mut PgConnection,
        team: TeamId,
        id: i64,
        lock: bool,
    ) -> Result<Self, ApiError> {
        let lock = if lock { " FOR UPDATE" } else { "" };
        let sql = format!("SELECT {COLUMNS} FROM experiments WHERE team_id = $1 AND id = $2{lock}");
        let found = sqlx::query_as(sqlx::AssertSqlSafe(sql));
        let found = found.bind(team).bind(id).fetch_optional(db).await?;
        found.ok_or(ApiError::NotFound)
    }

    /// For the log: what a change can change.
    pub fn fields(&self) -> Map<String, Value> {
        let fields = json!({
            "name": self.name,
            "description": self.description,
            "holdout": self.holdout_id,
            "parameters": self.parameters,
            "running_time_calculation": self.running_time_calculation,
            "excluded_variants": self.excluded_variants,
            "exposure_criteria": self.exposure_criteria,
            "metrics": self.metrics,
            "metrics_secondary": self.metrics_secondary,
            "primary_metrics_ordered_uuids": self.primary_metrics_ordered_uuids,
            "secondary_metrics_ordered_uuids": self.secondary_metrics_ordered_uuids,
            "stats_config": self.stats_config,
            "scheduling_config": self.scheduling_config,
            "only_count_matured_users": self.only_count_matured_users,
            "start_date": self.start_date,
            "end_date": self.end_date,
            "conclusion": self.conclusion,
            "conclusion_comment": self.conclusion_comment,
            "archived": self.archived,
            "deleted": self.deleted,
            "tags": self.tags,
            "notify_user_ids": self.notify_user_ids,
        });
        match fields {
            Value::Object(fields) => fields,
            _ => Map::new(),
        }
    }
}

/// Whether the flag only lets in people who take part already.
pub fn is_frozen(filters: &Value) -> bool {
    let groups = filters["groups"].as_array();
    groups.is_some_and(|groups| {
        !groups.is_empty() && groups.iter().all(|group| group["exposure_frozen"] == true)
    })
}

/// Keys of the variants of a flag, in their order.
pub fn variant_keys(filters: &Value) -> Vec<String> {
    let variants = filters["multivariate"]["variants"].as_array();
    let keys = variants.into_iter().flatten();
    keys.filter_map(|variant| variant["key"].as_str().map(str::to_owned))
        .collect()
}

/// What the others are compared with: the one that was chosen, `control`, or the first.
pub fn baseline(stats_config: &Value, variants: &[String]) -> String {
    let chosen = stats_config["baseline_variant_key"].as_str();
    if let Some(chosen) = chosen.filter(|key| !key.is_empty()) {
        return chosen.to_owned();
    }
    match variants.first() {
        Some(first) if !variants.iter().any(|key| key == "control") => first.clone(),
        _ => "control".into(),
    }
}

/// The flag of an experiment, as other objects show it.
#[derive(Debug, Serialize, ToSchema)]
pub struct FlagSummary {
    id: i64,
    team_id: i64,
    name: String,
    key: String,
    #[schema(value_type = Object)]
    filters: Value,
    deleted: bool,
    archived: bool,
    active: bool,
    ensure_experience_continuity: bool,
    has_encrypted_payloads: bool,
    version: i32,
    evaluation_runtime: String,
    bucketing_identifier: String,
    evaluation_contexts: Vec<String>,
}

impl FlagSummary {
    fn new(flag: &Flag) -> Self {
        Self {
            id: flag.id,
            team_id: flag.team_id,
            name: flag.name.clone(),
            key: flag.key.clone(),
            filters: flag.visible_filters(),
            deleted: flag.deleted,
            archived: flag.archived,
            active: flag.active,
            ensure_experience_continuity: flag.ensure_experience_continuity,
            has_encrypted_payloads: flag.has_encrypted_payloads,
            version: flag.version,
            evaluation_runtime: flag.evaluation_runtime.clone(),
            bucketing_identifier: flag.bucketing_identifier.clone(),
            evaluation_contexts: flag.evaluation_contexts.clone(),
        }
    }
}

/// An experiment, in the format of PostHog's API.
#[derive(Debug, Serialize, ToSchema)]
pub struct ExperimentView {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    /// `draft`, `running`, `paused`, `exposure_frozen` or `stopped`.
    pub status: String,
    pub r#type: String,
    pub start_date: Option<DateTime<Utc>>,
    pub end_date: Option<DateTime<Utc>>,
    pub feature_flag_key: String,
    pub feature_flag: FlagSummary,
    #[schema(value_type = Option<Object>)]
    pub holdout: Option<Value>,
    pub holdout_id: Option<i64>,
    exposure_cohort: Option<i64>,
    /// Also has the variants and the share of the flag, for old clients.
    #[schema(value_type = Object)]
    pub parameters: Value,
    #[schema(value_type = Object)]
    pub running_time_calculation: Value,
    pub excluded_variants: Vec<String>,
    #[schema(value_type = Object)]
    pub exposure_criteria: Value,
    #[schema(value_type = Vec<Object>)]
    pub metrics: Value,
    #[schema(value_type = Vec<Object>)]
    pub metrics_secondary: Value,
    #[schema(value_type = Vec<Object>)]
    secondary_metrics: [Value; 0],
    #[schema(value_type = Vec<Object>)]
    pub saved_metrics: Vec<Value>,
    #[schema(value_type = Object)]
    filters: Value,
    pub primary_metrics_ordered_uuids: Option<Vec<String>>,
    pub secondary_metrics_ordered_uuids: Option<Vec<String>>,
    #[schema(value_type = Object)]
    pub stats_config: Value,
    #[schema(value_type = Object)]
    pub scheduling_config: Value,
    pub only_count_matured_users: bool,
    pub conclusion: Option<String>,
    pub conclusion_comment: Option<String>,
    pub archived: bool,
    pub deleted: bool,
    pub tags: Vec<String>,
    pub version: i32,
    #[schema(value_type = Option<Object>)]
    pub created_by: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Has metrics of a kind that PostHog had first. They give no results.
    pub is_legacy: bool,
    pub can_freeze_exposure: bool,
    /// Who gets a mail when a metric becomes significant.
    pub notify_user_ids: Vec<i64>,
    pub user_access_level: String,
}

/// Holdouts and shared metrics belong to a list of experiments, so they are read at once.
pub async fn show(
    db: &mut PgConnection,
    team: TeamId,
    experiments: Vec<Experiment>,
) -> Result<Vec<ExperimentView>, ApiError> {
    let flags: Vec<i64> = experiments.iter().map(|one| one.feature_flag_id).collect();
    let flags = Flag::find_many(db, team, &flags).await?;
    let holdouts: Vec<i64> = experiments
        .iter()
        .filter_map(|one| one.holdout_id)
        .collect();
    let holdouts: Vec<crate::holdouts::Holdout> =
        crate::holdouts::find_many(db, team, &holdouts).await?;
    let ids: Vec<i64> = experiments.iter().map(|one| one.id).collect();
    let links: Vec<(i64, Value)> = sqlx::query_as(
        "SELECT l.experiment_id, jsonb_build_object('id', l.id, 'experiment', l.experiment_id, \
         'saved_metric', l.saved_metric_id, 'metadata', l.metadata, 'created_at', l.created_at, \
         'query', m.query, 'name', m.name) FROM experiment_saved_metric_links l \
         JOIN experiment_saved_metrics m ON m.id = l.saved_metric_id \
         WHERE l.team_id = $1 AND l.experiment_id = ANY($2) ORDER BY l.id",
    )
    .bind(team)
    .bind(&ids)
    .fetch_all(&mut *db)
    .await?;
    let mut views = Vec::with_capacity(experiments.len());
    for one in experiments {
        let flag = flags.iter().find(|flag| flag.id == one.feature_flag_id);
        let flag = flag.ok_or(ApiError::NotFound)?;
        let holdout = holdouts.iter().find(|h| Some(h.id) == one.holdout_id);
        let own = links.iter().filter(|(experiment, _)| *experiment == one.id);
        let saved = own.map(|(_, link)| {
            let mut link = link.clone();
            link["effective_query"] = crate::metric::with_link(&link["query"], &link["metadata"]);
            link
        });
        let saved_metrics: Vec<Value> = saved.collect();
        let own = [&one.metrics, &one.metrics_secondary];
        let own = own.into_iter().filter_map(Value::as_array).flatten();
        let shared = saved_metrics.iter().map(|link| &link["query"]);
        let is_legacy = own.chain(shared).any(crate::metric::is_legacy);
        let status = match one.state() {
            State::Draft => "draft",
            State::Running if !flag.active => "paused",
            State::Running if is_frozen(&flag.filters) => "exposure_frozen",
            State::Running => "running",
            State::Stopped => "stopped",
        };
        let list = |value: Option<Value>| value.and_then(|v| serde_json::from_value(v).ok());
        views.push(ExperimentView {
            id: one.id,
            status: status.into(),
            feature_flag_key: flag.key.clone(),
            feature_flag: FlagSummary::new(flag),
            holdout: holdout.map(|holdout| json!(holdout)),
            holdout_id: one.holdout_id,
            exposure_cohort: None,
            parameters: with_flag(one.parameters, flag),
            running_time_calculation: one.running_time_calculation,
            name: one.name,
            description: one.description,
            r#type: one.r#type,
            start_date: one.start_date,
            end_date: one.end_date,
            excluded_variants: one.excluded_variants,
            exposure_criteria: one.exposure_criteria,
            metrics: one.metrics,
            metrics_secondary: one.metrics_secondary,
            secondary_metrics: [],
            saved_metrics,
            filters: json!({}),
            primary_metrics_ordered_uuids: list(one.primary_metrics_ordered_uuids),
            secondary_metrics_ordered_uuids: list(one.secondary_metrics_ordered_uuids),
            stats_config: one.stats_config,
            scheduling_config: one.scheduling_config,
            only_count_matured_users: one.only_count_matured_users,
            conclusion: one.conclusion,
            conclusion_comment: one.conclusion_comment,
            archived: one.archived,
            deleted: one.deleted,
            tags: one.tags,
            version: one.version,
            created_by: one.created_by,
            created_at: one.created_at,
            updated_at: one.updated_at,
            is_legacy,
            can_freeze_exposure: status == "running"
                && cannot_freeze(one.holdout_id, flag).is_none(),
            notify_user_ids: one.notify_user_ids,
            user_access_level: "editor".into(),
        });
    }
    Ok(views)
}

/// Why the flag cannot be closed for new people.
pub fn cannot_freeze(holdout: Option<i64>, flag: &Flag) -> Option<&'static str> {
    let is_empty = |value: &Value| match value {
        Value::Null => true,
        Value::Array(items) => items.is_empty(),
        _ => false,
    };
    let filters = &flag.filters;
    let groups = filters["groups"].as_array();
    let for_groups = |filters: &Value| filters["aggregation_group_type_index"].is_number();
    if flag.deleted {
        Some("Experiment's feature flag has been deleted.")
    } else if for_groups(filters) || groups.is_some_and(|groups| groups.iter().any(for_groups)) {
        Some("Group-aggregated experiments cannot have their exposure frozen.")
    } else if holdout.is_some()
        || !filters["holdout"].is_null()
        || !is_empty(&filters["holdout_groups"])
    {
        Some(
            "Experiments in a holdout cannot have their exposure frozen: holdout assignment is \
             evaluated before release conditions, so new users would keep entering the holdout.",
        )
    } else if !is_empty(&filters["super_groups"]) || filters["feature_enrollment"] == true {
        Some(
            "This experiment's feature flag has early access conditions, which are evaluated \
             before release conditions, so freezing cannot stop new enrollment.",
        )
    } else if groups.is_none_or(Vec::is_empty) {
        Some("Experiment's feature flag has no release conditions to freeze.")
    } else {
        None
    }
}

/// Settings of the flag that were part of the experiment in earlier versions of PostHog.
fn with_flag(parameters: Value, flag: &Flag) -> Value {
    let filters = flag.visible_filters();
    let mut parameters = match parameters {
        Value::Object(parameters) => parameters,
        _ => Map::new(),
    };
    let mut set = |key: &str, value: &Value| {
        parameters.insert(key.into(), value.clone());
    };
    set(
        "feature_flag_variants",
        &filters["multivariate"]["variants"],
    );
    set(
        "rollout_percentage",
        &filters["groups"][0]["rollout_percentage"],
    );
    set(
        "aggregation_group_type_index",
        &filters["aggregation_group_type_index"],
    );
    if !filters["payloads"].is_null() {
        set("feature_flag_payloads", &filters["payloads"]);
    }
    let continuity = json!(flag.ensure_experience_continuity);
    set("ensure_experience_continuity", &continuity);
    parameters.into()
}
