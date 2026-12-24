//! A flag as the API shows it, and the log of its changes.

use app_core::activity::{self, Entry};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_core::teams::Team;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::types::Json;
use sqlx::{PgConnection, PgExecutor};
use utoipa::{IntoParams, ToSchema};

use crate::model::{self, Flag};
use crate::sdk::REDACTED;
use crate::versions;

const STALE_AFTER_DAYS: i64 = 30;
pub const SCOPE: &str = "FeatureFlag";

/// For `created_by` and `user` in answers.
macro_rules! user_json {
    ($id:literal) => {
        concat!(
            "(SELECT jsonb_build_object('id', u.id, 'uuid', u.uuid, 'distinct_id', u.uuid, ",
            "'first_name', u.name, 'last_name', '', 'email', u.email, ",
            "'is_email_verified', u.email_verified_at IS NOT NULL) ",
            "FROM users u WHERE u.id = ",
            $id,
            ")"
        )
    };
}
pub(crate) use user_json;

/// The columns of [`Record`], after `SELECT` or `RETURNING`.
macro_rules! columns {
    () => {
        concat!(
            "id, team_id, key, name, filters, active, ensure_experience_continuity, ",
            "evaluation_runtime, bucketing_identifier, is_remote_configuration, ",
            "has_encrypted_payloads, evaluation_contexts, tags, version, created_at, updated_at, ",
            "archived_at IS NOT NULL AS archived, deleted_at IS NOT NULL AS deleted, ",
            crate::record::user_json!("feature_flags.created_by"),
            " AS created_by, ",
            "ARRAY(SELECT jsonb_build_object('id', e.id, 'name', e.name, 'stage', e.stage) ",
            "FROM early_access_features e WHERE e.flag_id = feature_flags.id) AS features, ",
            "(SELECT coalesce(jsonb_agg(jsonb_build_object('id', e.id, 'name', e.name, ",
            "'running', e.start_date IS NOT NULL AND e.end_date IS NULL) ORDER BY e.id), '[]') ",
            "FROM experiments e WHERE e.feature_flag_id = feature_flags.id ",
            "AND e.deleted_at IS NULL) AS experiments, ",
            "ARRAY(SELECT jsonb_build_object('id', s.id, 'name', s.name) FROM surveys s ",
            "WHERE s.linked_flag_id = feature_flags.id AND s.deleted_at IS NULL ",
            "ORDER BY s.name, s.id) AS surveys"
        )
    };
}
pub(crate) use columns;

/// Stored JSON, or null if serde cannot hold it: a number is out of range, or it is nested
/// too deeply. One such document must not block all others.
#[derive(Debug)]
pub struct Document(pub Value);

impl From<Document> for Value {
    fn from(document: Document) -> Self {
        document.0
    }
}

impl sqlx::Type<sqlx::Postgres> for Document {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <Json<Value> as sqlx::Type<sqlx::Postgres>>::type_info()
    }

    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <Json<Value> as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for Document {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let decoded = <Json<Value> as sqlx::Decode<sqlx::Postgres>>::decode(value);
        Ok(Self(decoded.map_or(Value::Null, |Json(value)| value)))
    }
}

/// A row of `feature_flags`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Record {
    pub id: i64,
    pub team_id: i64,
    pub key: String,
    pub name: String,
    #[sqlx(try_from = "Document")]
    pub filters: Value,
    pub active: bool,
    pub ensure_experience_continuity: bool,
    pub evaluation_runtime: String,
    pub bucketing_identifier: String,
    pub is_remote_configuration: bool,
    pub has_encrypted_payloads: bool,
    pub evaluation_contexts: Vec<String>,
    pub tags: Vec<String>,
    pub version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub archived: bool,
    pub deleted: bool,
    pub created_by: Option<Value>,
    /// Early access features: `id`, `name` and `stage`.
    pub features: Vec<Value>,
    /// Id, name and whether it is running.
    pub experiments: Value,
    /// Surveys that only people with this flag see: `id` and `name`.
    pub surveys: Vec<Value>,
}

/// A feature flag, in the format of PostHog's API.
#[derive(Debug, Serialize, ToSchema)]
pub struct FeatureFlag {
    pub id: i64,
    /// Description for people.
    pub name: String,
    pub key: String,
    /// Conditions, variants and payloads. Encrypted payloads are never shown.
    #[schema(value_type = Object)]
    pub filters: Value,
    /// The stored filters cannot be read, so the flag gives no answer. It can be disabled
    /// or get new ones.
    pub broken: bool,
    pub active: bool,
    pub archived: bool,
    pub deleted: bool,
    pub version: i32,
    #[schema(value_type = Option<Object>)]
    pub created_by: Option<Value>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub ensure_experience_continuity: bool,
    /// `all`, `client` or `server`.
    pub evaluation_runtime: String,
    /// `distinct_id` or `device_id`.
    pub bucketing_identifier: String,
    pub evaluation_contexts: Vec<String>,
    pub tags: Vec<String>,
    pub is_remote_configuration: bool,
    pub has_encrypted_payloads: bool,
    /// `ACTIVE`, `STALE`, `ARCHIVED` or `DELETED`.
    pub status: String,
    pub can_edit: bool,
    pub user_access_level: String,
    /// Ids of the experiments on this flag.
    experiment_set: Vec<i64>,
    /// Their ids and names, and whether they are `running`.
    #[schema(value_type = Vec<Object>)]
    experiment_set_metadata: Vec<Value>,
    /// Surveys that only people with this flag see: `id` and `name`.
    #[schema(value_type = Vec<Object>)]
    surveys: Vec<Value>,
    /// Early access features: `id`, `name` and `stage`.
    #[schema(value_type = Vec<Object>)]
    features: Vec<Value>,
    #[schema(value_type = Vec<Object>)]
    analytics_dashboards: [Value; 0],
    usage_dashboard: Option<i64>,
    has_enriched_analytics: bool,
    #[schema(value_type = Option<Object>)]
    last_modified_by: Option<Value>,
    last_called_at: Option<DateTime<Utc>>,
}

impl Record {
    pub async fn find(db: impl PgExecutor<'_>, team: TeamId, id: i64) -> Result<Self, ApiError> {
        const FIND: &str = concat!(
            "SELECT ",
            columns!(),
            " FROM feature_flags WHERE team_id = $1 AND id = $2"
        );
        let found = sqlx::query_as(FIND)
            .bind(team)
            .bind(id)
            .fetch_optional(db)
            .await?;
        found.ok_or(ApiError::NotFound)
    }

    pub async fn find_many(
        db: &mut PgConnection,
        team: TeamId,
        ids: &[i64],
    ) -> Result<Vec<Self>, ApiError> {
        const FIND: &str = concat!(
            "SELECT ",
            columns!(),
            " FROM feature_flags WHERE team_id = $1 AND id = ANY($2)"
        );
        let found = sqlx::query_as(FIND).bind(team).bind(ids);
        Ok(found.fetch_all(db).await?)
    }

    /// The filters without secrets.
    pub fn visible_filters(&self) -> Value {
        let mut filters = self.filters.clone();
        if self.has_encrypted_payloads
            && let Some(Value::Object(payloads)) = filters.get_mut("payloads")
        {
            payloads
                .values_mut()
                .for_each(|payload| *payload = REDACTED.into());
        }
        filters
    }

    fn status(&self) -> &'static str {
        let is_old = (Utc::now() - self.created_at).num_days() >= STALE_AFTER_DAYS;
        match () {
            () if self.deleted => "DELETED",
            () if self.archived => "ARCHIVED",
            () if self.active && is_old && self.has_one_result() => "STALE",
            () => "ACTIVE",
        }
    }

    /// Whether everybody gets the same.
    fn has_one_result(&self) -> bool {
        let Some(filters) = model::read_filters(&self.filters) else {
            return false;
        };
        if filters.groups.is_empty() {
            return !self.filters["multivariate"]["variants"].is_array();
        }
        let flag = Flag::with_filters(filters);
        let conditions = &flag.filters.groups;
        let target = flag.aggregation(&conditions[0]);
        let mixed = conditions
            .iter()
            .any(|condition| flag.aggregation(condition) != target);
        let decides = conditions.iter().position(|condition| {
            condition.rollout() >= 100.0
                && condition.properties.is_empty()
                && !(mixed && flag.aggregation(condition).is_some())
        });
        let Some(last) = decides else {
            return false;
        };
        let mut reachable = flag
            .variants()
            .iter()
            .filter(|v| v.rollout_percentage > 0.0);
        let shared = reachable.next().filter(|v| v.rollout_percentage >= 100.0);
        let shared = shared.map(|variant| variant.key.as_str());
        let used = conditions[..=last]
            .iter()
            .filter(|condition| condition.rollout() > 0.0);
        let mut results = used.map(|condition| flag.pinned_variant(condition).or(shared));
        let first = results.next().flatten();
        flag.variants().is_empty() || (first.is_some() && results.all(|other| other == first))
    }

    /// Experiments on this flag, with id, name and `running`.
    fn experiments(&self) -> impl Iterator<Item = &Value> {
        self.experiments.as_array().into_iter().flatten()
    }

    /// Running experiments, for messages.
    pub fn running_experiments(&self) -> Option<String> {
        let running = self.experiments().filter(|one| one["running"] == true);
        let names = running.map(|one| format!("{} (ID: {})", one["name"], one["id"]));
        let names: Vec<String> = names.collect();
        (!names.is_empty()).then(|| names.join(", "))
    }

    pub fn show(self, can_edit: bool) -> FeatureFlag {
        FeatureFlag {
            experiment_set: self
                .experiments()
                .filter_map(|one| one["id"].as_i64())
                .collect(),
            experiment_set_metadata: self.experiments().cloned().collect(),
            status: self.status().into(),
            broken: model::read_filters(&self.filters).is_none(),
            filters: self.visible_filters(),
            id: self.id,
            name: self.name,
            key: self.key,
            active: self.active,
            archived: self.archived,
            deleted: self.deleted,
            version: self.version,
            created_by: self.created_by,
            created_at: self.created_at,
            updated_at: self.updated_at,
            ensure_experience_continuity: self.ensure_experience_continuity,
            evaluation_runtime: self.evaluation_runtime,
            bucketing_identifier: self.bucketing_identifier,
            evaluation_contexts: self.evaluation_contexts,
            tags: self.tags,
            is_remote_configuration: self.is_remote_configuration,
            has_encrypted_payloads: self.has_encrypted_payloads,
            can_edit,
            user_access_level: if can_edit { "editor" } else { "viewer" }.into(),
            surveys: self.surveys,
            features: self.features,
            analytics_dashboards: [],
            usage_dashboard: None,
            has_enriched_analytics: false,
            last_modified_by: None,
            last_called_at: None,
        }
    }

    /// What a change can change, for comparisons.
    pub fn fields(&self) -> Map<String, Value> {
        let fields = json!({
            "key": self.key,
            "name": self.name,
            "filters": self.visible_filters(),
            "active": self.active,
            "archived": self.archived,
            "deleted": self.deleted,
            "ensure_experience_continuity": self.ensure_experience_continuity,
            "evaluation_runtime": self.evaluation_runtime,
            "bucketing_identifier": self.bucketing_identifier,
            "evaluation_contexts": self.evaluation_contexts,
            "tags": self.tags,
            "is_remote_configuration": self.is_remote_configuration,
            "has_encrypted_payloads": self.has_encrypted_payloads,
        });
        match fields {
            Value::Object(fields) => fields,
            _ => Map::new(),
        }
    }
}

/// Logs what happened to a flag, in the transaction of the change. The values are left
/// out: filters can hold addresses, and payloads secrets. They are in the table of versions,
/// which [`activity`] reads for those who may see flags.
pub async fn log_change(
    connection: &mut PgConnection,
    team: &Team,
    user: Option<UserId>,
    before: Option<&Record>,
    after: &Record,
) -> Result<(), ApiError> {
    let changes: Vec<Value> = before.map_or_else(Vec::new, |before| {
        let old = before.fields();
        let changed = after
            .fields()
            .into_iter()
            .filter(|(field, new)| old[field] != *new);
        changed
            .map(|(field, _)| json!({"type": SCOPE, "action": "changed", "field": field}))
            .collect()
    });
    let action = match before {
        None => "created",
        Some(before) if after.deleted && !before.deleted => "deleted",
        Some(before) if before.deleted && !after.deleted => "restored",
        Some(_) => "updated",
    };
    let entry = Entry {
        organization: team.organization_id,
        team: Some(team.id),
        user,
        scope: SCOPE,
        item: &after.id.to_string(),
        action,
        detail: json!({"name": after.key, "changes": changes, "version": after.version}),
    };
    activity::record(connection, entry).await?;
    versions::keep(connection, before, after).await
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ActivityQuery {
    /// Entries per page, at most 100.
    #[serde(default = "ten")]
    limit: i64,
    /// Starts at 1.
    #[serde(default = "one")]
    page: i64,
}

fn ten() -> i64 {
    10
}

fn one() -> i64 {
    1
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Activity {
    id: String,
    #[schema(value_type = Option<Object>)]
    user: Option<Value>,
    /// `created`, `updated`, `deleted` or `restored`.
    activity: String,
    scope: String,
    pub(crate) item_id: String,
    /// `name`, the flag's key, and the names of the changed fields in `changes`. For flags
    /// also `version`, and the values `before` and `after` of each change that is kept.
    #[schema(value_type = Object)]
    pub(crate) detail: Value,
    created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityPage {
    results: Vec<Activity>,
    next: Option<String>,
    previous: Option<String>,
    total_count: i64,
}

/// The newest changes first, of one flag or of all. `with_values` needs a caller who may read
/// flags.
pub async fn activity(
    context: &Context,
    team: &Team,
    flag: Option<i64>,
    query: &ActivityQuery,
    with_values: bool,
) -> Result<ActivityPage, ApiError> {
    let mut page = activity_of(context, team, SCOPE, flag, query).await?;
    if with_values {
        versions::add_values(context, team.id, &mut page.results).await?;
    }
    Ok(page)
}

/// The same for another kind of object, by its name in the log.
pub async fn activity_of(
    context: &Context,
    team: &Team,
    scope: &str,
    item: Option<i64>,
    query: &ActivityQuery,
) -> Result<ActivityPage, ApiError> {
    if !(1..=100).contains(&query.limit) {
        return Err(ApiError::invalid("limit", "Must be between 1 and 100."));
    }
    if !(1..=100_000).contains(&query.page) {
        return Err(ApiError::invalid("page", "Must be between 1 and 100000."));
    }
    const FIND: &str = concat!(
        "SELECT id::text, ",
        user_json!("activity_log.user_id"),
        ", action, scope, item_id, detail, created_at, count(*) OVER () FROM activity_log ",
        "WHERE organization_id = $1 AND team_id = $2 AND scope = $3 ",
        "AND ($4::text IS NULL OR item_id = $4) ORDER BY activity_log.id DESC LIMIT $5 OFFSET $6"
    );
    type Row = (
        String,
        Option<Value>,
        String,
        String,
        String,
        Value,
        DateTime<Utc>,
        i64,
    );
    let rows: Vec<Row> = sqlx::query_as(FIND)
        .bind(team.organization_id)
        .bind(team.id)
        .bind(scope)
        .bind(item.map(|id| id.to_string()))
        .bind(query.limit)
        .bind((query.page - 1) * query.limit)
        .fetch_all(&context.postgres)
        .await?;
    let total_count = rows.first().map_or(0, |row| row.7);
    let entry = |row: Row| Activity {
        id: row.0,
        user: row.1,
        activity: row.2,
        scope: row.3,
        item_id: row.4,
        detail: row.5,
        created_at: row.6,
    };
    let link = |page: i64| format!("?limit={}&page={page}", query.limit);
    Ok(ActivityPage {
        results: rows.into_iter().map(entry).collect(),
        next: (query.page * query.limit < total_count).then(|| link(query.page + 1)),
        previous: (query.page > 1).then(|| link(query.page - 1)),
        total_count,
    })
}
