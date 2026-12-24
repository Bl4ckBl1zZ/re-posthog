//! `/logs/sampling_rules`: rules that leave out logs and spans.

use axum::http::StatusCode;
use serde::Serialize;
use sqlx::types::Json as Stored;
use uuid::Uuid;

use super::*;
use crate::sampling;
use crate::settings::given;

const MAX_RULES: i64 = 100;
const MAX_CONFIG: usize = 100_000;

#[derive(Serialize, sqlx::FromRow, ToSchema)]
pub(crate) struct SamplingRule {
    id: Uuid,
    name: String,
    enabled: bool,
    /// Lower ones come first, and the first that fits decides.
    priority: i32,
    /// `severity_sampling`, `path_drop` or `rate_limit`.
    rule_type: String,
    scope_service: Option<String>,
    /// Regular expression on the path of the request.
    scope_path_pattern: Option<String>,
    /// Kept for PostHog's clients. Has no effect, as there.
    #[schema(value_type = Vec<Object>)]
    scope_attribute_filters: Value,
    #[schema(value_type = Object)]
    config: Value,
    /// `logs` or `spans`.
    source: String,
    version: i32,
    /// About how many logs or spans it left out in the last 24 hours.
    dropped_24h: i64,
    created_by: Option<i64>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SamplingRulePage {
    count: usize,
    next: Option<String>,
    previous: Option<String>,
    results: Vec<SamplingRule>,
}

#[derive(Default, Deserialize, ToSchema)]
#[serde(default)]
pub(crate) struct ChangeSamplingRule {
    name: Option<String>,
    enabled: Option<bool>,
    priority: Option<i32>,
    rule_type: Option<String>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    scope_service: Option<Option<String>>,
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<String>)]
    scope_path_pattern: Option<Option<String>>,
    #[schema(value_type = Option<Vec<Object>>)]
    scope_attribute_filters: Option<Value>,
    /// See PostHog: `actions` and `always_keep`, `filter_group` or `patterns`, and
    /// `logs_per_second` or `kb_per_second`.
    #[schema(value_type = Option<Object>)]
    config: Option<Value>,
    source: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct Reorder {
    ordered_ids: Vec<Uuid>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Source {
    /// `logs` if not given, or `spans`.
    source: Option<String>,
}

macro_rules! columns {
    () => {
        "id, name, enabled, priority, rule_type, scope_service, scope_path_pattern, \
         scope_attribute_filters, config, source, version, created_by, created_at, updated_at, \
         (SELECT coalesce(sum(dropped.count), 0)::bigint FROM logs_rule_drops dropped \
         WHERE dropped.rule_id = logs_sampling_rules.id \
         AND dropped.hour > now() - interval '24 hours') AS dropped_24h"
    };
}

impl Source {
    fn name(&self) -> Result<&str, ApiError> {
        match self.source.as_deref() {
            None | Some("logs") => Ok("logs"),
            Some("spans") => Ok("spans"),
            _ => Err(ApiError::invalid("source", "This must be logs or spans.")),
        }
    }
}

impl SamplingRule {
    async fn apply(
        &mut self,
        context: &Context,
        team: &Team,
        change: ChangeSamplingRule,
    ) -> Result<(), ApiError> {
        if let Some(name) = change.name {
            self.name = name;
        }
        self.enabled = change.enabled.unwrap_or(self.enabled);
        self.priority = change.priority.unwrap_or(self.priority);
        self.rule_type = change.rule_type.unwrap_or_else(|| self.rule_type.clone());
        if let Some(service) = change.scope_service {
            self.scope_service = service.filter(|service| !service.is_empty());
        }
        if let Some(path) = change.scope_path_pattern {
            self.scope_path_pattern = path.filter(|path| !path.is_empty());
        }
        if let Some(filters) = change.scope_attribute_filters {
            self.scope_attribute_filters = filters;
        }
        if let Some(config) = change.config {
            self.config = config;
        }
        self.check(context, team).await
    }

    async fn check(&self, context: &Context, team: &Team) -> Result<(), ApiError> {
        let wrong = |attr, detail: &str| Err(ApiError::invalid(attr, detail));
        let length = self.name.chars().count();
        if self.name.trim().is_empty() || length > 255 || self.name.contains('\0') {
            return wrong("name", "Give it a name with at most 255 characters.");
        }
        if self.priority < 0 {
            return wrong("priority", "This must not be negative.");
        }
        let texts = [&self.scope_service, &self.scope_path_pattern];
        let mut texts = texts.into_iter().flatten();
        if texts.any(|text| text.len() > 1024 || text.contains('\0')) {
            return wrong("scope_service", "This is too long.");
        }
        if !self.scope_attribute_filters.is_array() {
            return wrong("scope_attribute_filters", "This must be a list.");
        }
        for value in [&self.config, &self.scope_attribute_filters] {
            let text = value.to_string();
            // Postgres cannot store NUL.
            if text.len() > MAX_CONFIG || text.contains("\\u0000") {
                return wrong("config", "This is too large.");
            }
        }
        if self.source == "spans" && self.rule_type == "severity_sampling" {
            return wrong("rule_type", "Spans have no severity.");
        }
        let rule = sampling::Stored {
            id: self.id,
            rule_type: self.rule_type.clone(),
            scope_service: self.scope_service.clone(),
            scope_path_pattern: self.scope_path_pattern.clone(),
            config: self.config.clone(),
            source: self.source.clone(),
        };
        let checked = sampling::check(&context.postgres, team.id, &rule, self.enabled).await?;
        checked.map_err(|detail| ApiError::invalid("config", detail))
    }
}

/// Rules decide what is lost for good, like the settings.
async fn admin(context: &Context, headers: &HeaderMap, team: &str) -> Result<TeamAccess, ApiError> {
    let access = access(context, headers, team, Scope::write("logs")).await?;
    if access.level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    Ok(access)
}

async fn find(context: &Context, team: &Team, id: Uuid) -> Result<SamplingRule, ApiError> {
    let sql = concat!(
        "SELECT ",
        columns!(),
        " FROM logs_sampling_rules WHERE team_id = $1 AND id = $2"
    );
    let row = sqlx::query_as(sql).bind(team.id).bind(id);
    Ok(row.fetch_one(&context.postgres).await?)
}

async fn all(context: &Context, team: &Team, source: &str) -> Result<SamplingRulePage, ApiError> {
    let sql = concat!(
        "SELECT ",
        columns!(),
        " FROM logs_sampling_rules WHERE team_id = $1 AND source = $2 \
         ORDER BY priority, created_at, id"
    );
    let rows = sqlx::query_as(sql).bind(team.id).bind(source);
    let results: Vec<SamplingRule> = rows.fetch_all(&context.postgres).await?;
    Ok(SamplingRulePage {
        count: results.len(),
        next: None,
        previous: None,
        results,
    })
}

#[utoipa::path(get, path = "/api/projects/{team_id}/logs/sampling_rules",
    operation_id = "listLogsSamplingRules", params(("team_id" = i64, Path), Source),
    responses((status = 200, body = SamplingRulePage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Query(source): Query<Source>,
) -> Result<Json<SamplingRulePage>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    all(&context, &team, source.name()?).await.map(Json)
}

#[utoipa::path(post, path = "/api/projects/{team_id}/logs/sampling_rules",
    operation_id = "createLogsSamplingRule", params(("team_id" = i64, Path)),
    request_body = ChangeSamplingRule,
    responses((status = 201, body = SamplingRule), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn create(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    sent: Body<ChangeSamplingRule>,
) -> Result<(StatusCode, Json<SamplingRule>), ApiError> {
    let access = admin(&context, &headers, &team).await?;
    let change = body(sent)?;
    let source = Source {
        source: change.source.clone(),
    };
    let source = source.name()?.to_owned();
    let now = Utc::now();
    let has_priority = change.priority.is_some();
    let mut rule = SamplingRule {
        id: Uuid::new_v4(),
        name: String::new(),
        enabled: false,
        priority: 0,
        rule_type: String::new(),
        scope_service: None,
        scope_path_pattern: None,
        scope_attribute_filters: json!([]),
        config: json!({}),
        source,
        version: 1,
        dropped_24h: 0,
        created_by: access.user_id.map(|user| user.0),
        created_at: now,
        updated_at: now,
    };
    rule.apply(&context, &access.team, change).await?;
    let added = sqlx::query(
        "INSERT INTO logs_sampling_rules (id, team_id, name, enabled, priority, rule_type, \
         scope_service, scope_path_pattern, scope_attribute_filters, config, source, created_by) \
         SELECT $1, $2, $3, $4, CASE WHEN $5 THEN $6 ELSE \
         coalesce((SELECT least(coalesce(max(priority), -1), 2147483646) + 1 \
         FROM logs_sampling_rules WHERE team_id = $2 \
         AND source = $12), 0) END, $7, $8, $9, $10, $11, $12, $13 \
         WHERE (SELECT count(*) FROM logs_sampling_rules WHERE team_id = $2) < $14",
    )
    .bind(rule.id)
    .bind(access.team.id)
    .bind(&rule.name)
    .bind(rule.enabled)
    .bind(has_priority)
    .bind(rule.priority)
    .bind(&rule.rule_type)
    .bind(&rule.scope_service)
    .bind(&rule.scope_path_pattern)
    .bind(Stored(&rule.scope_attribute_filters))
    .bind(Stored(&rule.config))
    .bind(&rule.source)
    .bind(rule.created_by)
    .bind(MAX_RULES)
    .execute(&context.postgres)
    .await?;
    if added.rows_affected() == 0 {
        let detail = format!("There are already {MAX_RULES} rules.");
        return Err(ApiError::invalid("name", detail));
    }
    let rule = find(&context, &access.team, rule.id).await?;
    Ok((StatusCode::CREATED, Json(rule)))
}

#[utoipa::path(get, path = "/api/projects/{team_id}/logs/sampling_rules/{id}",
    operation_id = "getLogsSamplingRule", params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = SamplingRule), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn read(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Result<Json<SamplingRule>, ApiError> {
    let team = open(&context, &headers, &team, LOGS).await?;
    let id = id.parse().map_err(|_| ApiError::NotFound)?;
    find(&context, &team, id).await.map(Json)
}

#[utoipa::path(patch, path = "/api/projects/{team_id}/logs/sampling_rules/{id}",
    operation_id = "changeLogsSamplingRule", params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    request_body = ChangeSamplingRule,
    responses((status = 200, body = SamplingRule), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn change(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
    sent: Body<ChangeSamplingRule>,
) -> Result<Json<SamplingRule>, ApiError> {
    let access = admin(&context, &headers, &team).await?;
    let id = id.parse().map_err(|_| ApiError::NotFound)?;
    let change = body(sent)?;
    let mut rule = find(&context, &access.team, id).await?;
    if change
        .source
        .as_ref()
        .is_some_and(|new| *new != rule.source)
    {
        let detail = "This cannot be changed. Make a new rule instead.";
        return Err(ApiError::invalid("source", detail));
    }
    rule.apply(&context, &access.team, change).await?;
    let changed = sqlx::query(
        "UPDATE logs_sampling_rules SET name = $4, enabled = $5, priority = $6, rule_type = $7, \
         scope_service = $8, scope_path_pattern = $9, scope_attribute_filters = $10, \
         config = $11, version = version + 1, updated_at = now() \
         WHERE team_id = $1 AND id = $2 AND version = $3",
    )
    .bind(access.team.id)
    .bind(rule.id)
    .bind(rule.version)
    .bind(&rule.name)
    .bind(rule.enabled)
    .bind(rule.priority)
    .bind(&rule.rule_type)
    .bind(&rule.scope_service)
    .bind(&rule.scope_path_pattern)
    .bind(Stored(&rule.scope_attribute_filters))
    .bind(Stored(&rule.config))
    .execute(&context.postgres)
    .await?;
    if changed.rows_affected() == 0 {
        let detail = "Somebody else has changed this rule just now. Try again.";
        return Err(ApiError::invalid("version", detail));
    }
    find(&context, &access.team, id).await.map(Json)
}

#[utoipa::path(delete, path = "/api/projects/{team_id}/logs/sampling_rules/{id}",
    operation_id = "deleteLogsSamplingRule", params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn delete(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let access = admin(&context, &headers, &team).await?;
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let deleted = sqlx::query("DELETE FROM logs_sampling_rules WHERE team_id = $1 AND id = $2");
    let deleted = deleted.bind(access.team.id).bind(id);
    match deleted.execute(&context.postgres).await?.rows_affected() {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

/// Puts rules into a new order. All rules of this kind must be given.
#[utoipa::path(post, path = "/api/projects/{team_id}/logs/sampling_rules/reorder",
    operation_id = "reorderLogsSamplingRules", params(("team_id" = i64, Path), Source),
    request_body = Reorder,
    responses((status = 200, body = SamplingRulePage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn reorder(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team): Path<String>,
    Query(source): Query<Source>,
    sent: Body<Reorder>,
) -> Result<Json<SamplingRulePage>, ApiError> {
    let access = admin(&context, &headers, &team).await?;
    let source = source.name()?;
    let mut ids = body(sent)?.ordered_ids;
    let known = all(&context, &access.team, source).await?.results;
    let mut known: Vec<Uuid> = known.iter().map(|rule| rule.id).collect();
    let order = ids.clone();
    ids.sort_unstable();
    known.sort_unstable();
    if ids != known {
        let detail = "This must have the id of each rule once.";
        return Err(ApiError::invalid("ordered_ids", detail));
    }
    sqlx::query(
        "UPDATE logs_sampling_rules rule SET priority = one.place - 1, version = version + 1, \
         updated_at = now() FROM unnest($2::uuid[]) WITH ORDINALITY one (id, place) \
         WHERE rule.team_id = $1 AND rule.id = one.id",
    )
    .bind(access.team.id)
    .bind(order)
    .execute(&context.postgres)
    .await?;
    all(&context, &access.team, source).await.map(Json)
}
