//! Early access features: what people can try before everybody has it. Somebody who joins
//! gets a person property, and the flag of the feature is on for those who have it.

use app_core::activity::{self, Entry};
use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::{TeamId, UserId};
use app_core::teams::Team;
use axum::Json;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::api::{Input, Page, PageQuery, Params, QueryOf};
use crate::edit::{self, FlagChange};
use crate::record::user_json;
use crate::store::store;

const TAG: &str = "early_access_features";
const SCOPE: &str = "early_access_feature";
const FLAG_SCOPE: &str = "feature_flag";
const LOG_SCOPE: &str = "EarlyAccessFeature";
const STAGES: [&str; 6] = [
    "draft",
    "concept",
    "alpha",
    "beta",
    "general-availability",
    "archived",
];

/// Whether those who joined have the feature. In `concept` they only show interest.
fn is_active(stage: &str) -> bool {
    matches!(stage, "alpha" | "beta" | "general-availability")
}

/// In the format of PostHog's API.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, ToSchema)]
pub struct EarlyAccessFeature {
    id: Uuid,
    name: String,
    /// Shown to those who can join, like the addresses.
    description: String,
    /// `draft`, `concept`, `alpha`, `beta`, `general-availability` or `archived`.
    stage: String,
    documentation_url: String,
    image_url: String,
    #[schema(value_type = Object)]
    payload: Value,
    /// `id`, `key`, `name` and `active`.
    #[schema(value_type = Option<Object>)]
    feature_flag: Option<Value>,
    #[schema(value_type = Option<Object>)]
    created_by: Option<Value>,
    created_at: DateTime<Utc>,
    /// Who looks after it: `type`, which is `user`, and `id`.
    #[schema(value_type = Option<Object>)]
    assignee: Option<Value>,
}

/// What is absent stays as it is.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(default)]
pub struct EarlyAccessFeatureInput {
    name: Option<String>,
    description: Option<String>,
    stage: Option<String>,
    documentation_url: Option<String>,
    image_url: Option<String>,
    #[schema(value_type = Option<Object>)]
    payload: Option<Map<String, Value>>,
    /// Only for a new feature. Without it, a flag is made with a key from the name.
    feature_flag_id: Option<i64>,
    /// With a change to `general-availability`: everybody gets the feature.
    rollout_to_all: bool,
    /// `type`, which is `user`, and `id`. Null takes it away. Absent, it stays.
    #[serde(deserialize_with = "given")]
    #[schema(value_type = Option<Object>)]
    assignee: Option<Option<Assignee>>,
}

/// Only people can be assigned.
#[derive(Debug, Clone, Deserialize)]
struct Assignee {
    r#type: String,
    id: i64,
}

/// Tells null, which clears a field, from a field that is absent.
fn given<'de, D, T>(from: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(from).map(Some)
}

/// Sets who looks after a feature. It must be somebody who can see the project.
async fn assign(
    connection: &mut PgConnection,
    team: &Team,
    feature: Uuid,
    assignee: Option<Assignee>,
) -> Result<(), ApiError> {
    if let Some(assignee) = &assignee {
        let can_see = "SELECT EXISTS (SELECT FROM teams t JOIN projects p ON p.id = t.project_id \
             JOIN organization_members m ON m.organization_id = p.organization_id \
             JOIN users u ON u.id = m.user_id WHERE t.id = $1 AND u.id = $2 AND u.is_active \
             AND (NOT p.is_private OR m.level >= 8 OR EXISTS (SELECT FROM project_members pm \
                WHERE pm.project_id = p.id AND pm.user_id = u.id)))";
        let can_see: bool = sqlx::query_scalar(can_see)
            .bind(team.id)
            .bind(assignee.id)
            .fetch_one(&mut *connection)
            .await?;
        if assignee.r#type != "user" || !can_see {
            let detail = "This person cannot see the project.";
            return Err(ApiError::invalid("assignee", detail));
        }
    }
    sqlx::query("UPDATE early_access_features SET assignee_id = $3 WHERE team_id = $1 AND id = $2")
        .bind(team.id)
        .bind(feature)
        .bind(assignee.map(|assignee| assignee.id))
        .execute(connection)
        .await?;
    Ok(())
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct FeatureQuery {
    /// In the name.
    search: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

macro_rules! select {
    ($rest:literal) => {
        concat!(
            "SELECT e.id, e.name, e.description, e.stage, e.documentation_url, e.image_url, ",
            "e.payload, e.created_at, (SELECT jsonb_build_object('id', f.id, 'key', f.key, ",
            "'name', f.name, 'active', f.active) FROM feature_flags f WHERE f.id = e.flag_id) ",
            "AS feature_flag, ",
            user_json!("e.created_by"),
            " AS created_by, CASE WHEN e.assignee_id IS NOT NULL THEN ",
            "jsonb_build_object('type', 'user', 'id', e.assignee_id) END AS assignee ",
            "FROM early_access_features e WHERE ",
            $rest
        )
    };
}

impl EarlyAccessFeatureInput {
    fn check(&self) -> Result<(), ApiError> {
        let longest = [
            ("name", &self.name, 200),
            ("description", &self.description, 10_000),
            ("documentation_url", &self.documentation_url, 800),
            ("image_url", &self.image_url, 800),
        ];
        for (field, text, longest) in longest {
            let length = text.as_ref().map_or(0, |text| text.chars().count());
            if length > longest {
                let detail = format!("Ensure this field has no more than {longest} characters.");
                return Err(ApiError::invalid(field, detail));
            }
        }
        if self
            .name
            .as_ref()
            .is_some_and(|name| name.trim().is_empty())
        {
            return Err(ApiError::invalid("name", "This field may not be blank."));
        }
        for (field, address) in [
            ("documentation_url", &self.documentation_url),
            ("image_url", &self.image_url),
        ] {
            let Some(address) = address.as_deref().filter(|address| !address.is_empty()) else {
                continue;
            };
            let address = address.parse::<reqwest::Url>().ok();
            // They become links in other people's apps.
            if !address.is_some_and(|url| matches!(url.scheme(), "http" | "https")) {
                return Err(ApiError::invalid(field, "Enter a valid URL."));
            }
        }
        match &self.stage {
            Some(stage) if !STAGES.contains(&stage.as_str()) => Err(ApiError::invalid(
                "stage",
                format!("\"{stage}\" is not a valid choice."),
            )),
            _ => Ok(()),
        }
    }
}

async fn find(
    connection: &mut PgConnection,
    team: TeamId,
    id: Uuid,
) -> Result<EarlyAccessFeature, ApiError> {
    let found = sqlx::query_as(select!("e.team_id = $1 AND e.id = $2 FOR UPDATE OF e"))
        .bind(team)
        .bind(id)
        .fetch_optional(connection)
        .await?;
    found.ok_or(ApiError::NotFound)
}

impl EarlyAccessFeature {
    fn flag_id(&self) -> Option<i64> {
        self.feature_flag.as_ref()?["id"].as_i64()
    }
}

/// `None` takes the joining out of the flag.
fn enrollment(enrolled: Option<bool>) -> FlagChange {
    let filters = json!({"feature_enrollment": enrolled, "super_groups": null});
    FlagChange {
        filters: filters.as_object().cloned(),
        ..FlagChange::default()
    }
}

async fn log(
    connection: &mut PgConnection,
    team: &Team,
    user: Option<UserId>,
    action: &str,
    id: Uuid,
    name: &str,
) -> Result<(), ApiError> {
    let entry = Entry {
        organization: team.organization_id,
        team: Some(team.id),
        user,
        scope: LOG_SCOPE,
        item: &id.to_string(),
        action,
        detail: json!({"name": name}),
    };
    Ok(activity::record(connection, entry).await?)
}

/// Lists early access features, the newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/early_access_feature",
    operation_id = "listEarlyAccessFeatures", tag = TAG,
    params(("team_id" = i64, Path), FeatureQuery),
    responses((status = 200, body = Page<EarlyAccessFeature>)))]
pub async fn list(
    State(context): State<Context>,
    Params(team): Params<i64>,
    QueryOf(query): QueryOf<FeatureQuery>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Result<Json<Page<EarlyAccessFeature>>, ApiError> {
    let auth = &context.auth;
    let access = auth
        .team(&headers, TeamId(team), Scope::read(SCOPE))
        .await?;
    let page = PageQuery::new(query.limit, query.offset)?;
    let search = query.search.unwrap_or_default().trim().to_lowercase();
    let count = "SELECT count(*) FROM early_access_features \
                 WHERE team_id = $1 AND strpos(lower(name), $2) > 0";
    let count: i64 = sqlx::query_scalar(count)
        .bind(access.team.id)
        .bind(&search)
        .fetch_one(&context.postgres)
        .await?;
    let rows = sqlx::query_as(select!(
        "e.team_id = $1 AND strpos(lower(e.name), $2) > 0 \
         ORDER BY e.created_at DESC, e.id LIMIT $3 OFFSET $4"
    ));
    let rows = rows.bind(access.team.id).bind(&search);
    let rows = rows.bind(page.limit).bind(page.offset);
    let rows = rows.fetch_all(&context.postgres).await?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

/// Returns an early access feature.
#[utoipa::path(get, path = "/api/projects/{team_id}/early_access_feature/{id}",
    operation_id = "getEarlyAccessFeature", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = EarlyAccessFeature)))]
pub async fn get(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<EarlyAccessFeature>, ApiError> {
    let auth = &context.auth;
    let access = auth
        .team(&headers, TeamId(team), Scope::read(SCOPE))
        .await?;
    let mut connection = context.postgres.acquire().await?;
    Ok(Json(find(&mut connection, access.team.id, id).await?))
}

/// As PostHog makes keys of names.
fn key_of(name: &str) -> String {
    let name = name.to_lowercase();
    let kept: String = name
        .chars()
        .map(|c| if c.is_whitespace() { '-' } else { c })
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    let parts: Vec<_> = kept.split('-').filter(|part| !part.is_empty()).collect();
    parts.join("-").trim_matches('_').to_owned()
}

/// The flag for a new feature.
async fn flag_for(
    connection: &mut PgConnection,
    context: &Context,
    team: &Team,
    user: Option<UserId>,
    input: &EarlyAccessFeatureInput,
    name: &str,
    stage: &str,
) -> Result<i64, ApiError> {
    let refused = |detail: &str| Err(ApiError::invalid("feature_flag_id", detail));
    let Some(id) = input.feature_flag_id else {
        let key = key_of(name);
        if key.is_empty() {
            let detail = "A feature flag key can't be built from this name. Use letters (a-z) or \
                          numbers, or link an existing flag instead.";
            return Err(ApiError::invalid("name", detail));
        }
        let filters = json!({
            "groups": [{"properties": [], "rollout_percentage": 0, "variant": null}],
            "feature_enrollment": is_active(stage).then_some(true),
        });
        let change = FlagChange {
            key: Some(key.clone()),
            name: Some(format!("Feature Flag for Early Access Feature {name}")),
            filters: filters.as_object().cloned(),
            ..FlagChange::default()
        };
        let created = edit::create(connection, context, team, user, change).await;
        return match created {
            Ok(flag) => Ok(flag.id),
            // The form has no field for the key.
            Err(ApiError::Invalid { attr, .. }) if attr.as_deref() == Some("key") => {
                let detail = format!(
                    "A feature flag with the key '{key}' already exists. Rename this feature, or \
                     link the existing flag instead."
                );
                Err(ApiError::invalid("name", detail))
            }
            Err(error) => Err(error),
        };
    };
    let flag = match edit::lock_flag(connection, team, id).await {
        Ok(flag) if !flag.deleted => flag,
        Ok(_) | Err(ApiError::NotFound) => {
            return refused("Feature Flag with this ID does not exist");
        }
        Err(error) => return Err(error),
    };
    if !flag.features.is_empty() {
        return refused("This flag already belongs to an early access feature.");
    }
    if !flag.filters["aggregation_group_type_index"].is_null() {
        return refused("Group-based feature flags are not supported for Early Access Features.");
    }
    let variants = flag.filters["multivariate"]["variants"].as_array();
    if variants.is_some_and(|variants| !variants.is_empty()) {
        return refused("Multivariate feature flags are not supported for Early Access Features.");
    }
    if is_active(stage) {
        edit::update(connection, context, team, user, id, enrollment(Some(true))).await?;
    }
    Ok(id)
}

/// Creates an early access feature, and a flag if none is given.
#[utoipa::path(post, path = "/api/projects/{team_id}/early_access_feature",
    operation_id = "createEarlyAccessFeature", tag = TAG,
    params(("team_id" = i64, Path)), request_body = EarlyAccessFeatureInput,
    responses((status = 201, body = EarlyAccessFeature)))]
pub async fn create(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    Input(input): Input<EarlyAccessFeatureInput>,
) -> Result<(StatusCode, Json<EarlyAccessFeature>), ApiError> {
    let auth = &context.auth;
    let access = auth
        .team(&headers, TeamId(team), Scope::write(SCOPE))
        .await?;
    auth.team(&headers, TeamId(team), Scope::write(FLAG_SCOPE))
        .await?;
    input.check()?;
    let required = |field: &str| ApiError::invalid(field, "This field is required.");
    let name = input.name.clone().ok_or_else(|| required("name"))?;
    let name = name.trim().to_owned();
    let stage = input.stage.clone().ok_or_else(|| required("stage"))?;
    let (team, user) = (&access.team, access.user_id);
    let mut transaction = context.postgres.begin().await?;
    let db = &mut *transaction;
    let flag = flag_for(db, &context, team, user, &input, &name, &stage).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO early_access_features (team_id, flag_id, name, description, stage, \
         documentation_url, image_url, payload, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(team.id)
    .bind(flag)
    .bind(&name)
    .bind(input.description.unwrap_or_default())
    .bind(stage)
    .bind(input.documentation_url.unwrap_or_default())
    .bind(input.image_url.unwrap_or_default())
    .bind(Value::Object(input.payload.unwrap_or_default()))
    .bind(user)
    .fetch_one(&mut *db)
    .await?;
    if let Some(assignee) = input.assignee {
        assign(db, team, id, assignee).await?;
    }
    log(db, team, user, "created", id, &name).await?;
    let created = find(db, team.id, id).await?;
    transaction.commit().await?;
    store().changed(team.id);
    Ok((StatusCode::CREATED, Json(created)))
}

/// Changes an early access feature. The stage decides whether those who joined have it.
#[utoipa::path(patch, path = "/api/projects/{team_id}/early_access_feature/{id}",
    operation_id = "updateEarlyAccessFeature", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    request_body = EarlyAccessFeatureInput,
    responses((status = 200, body = EarlyAccessFeature)))]
pub async fn update(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
    Input(input): Input<EarlyAccessFeatureInput>,
) -> Result<Json<EarlyAccessFeature>, ApiError> {
    let auth = &context.auth;
    let access = auth
        .team(&headers, TeamId(team), Scope::write(SCOPE))
        .await?;
    input.check()?;
    let (team, user) = (&access.team, access.user_id);
    let mut transaction = context.postgres.begin().await?;
    let db = &mut *transaction;
    let before = find(db, team.id, id).await?;
    let leaves = input
        .stage
        .as_deref()
        .is_some_and(|stage| stage != before.stage);
    if before.stage == "general-availability" && leaves {
        let detail = "A feature that is generally available stays so.";
        return Err(ApiError::invalid("stage", detail));
    }
    let stage = input
        .stage
        .as_deref()
        .filter(|stage| *stage != before.stage);
    let change = match stage {
        Some("general-availability") if input.rollout_to_all => {
            let mut change = enrollment(None);
            let everybody = json!([{"properties": [], "rollout_percentage": 100}]);
            if let Some(filters) = &mut change.filters {
                filters.insert("groups".into(), everybody);
            }
            Some(change)
        }
        Some(stage) if is_active(stage) && !is_active(&before.stage) => {
            Some(enrollment(Some(true)))
        }
        Some(stage) if !is_active(stage) && is_active(&before.stage) => Some(enrollment(None)),
        _ => None,
    };
    if let (Some(change), Some(flag)) = (change, before.flag_id()) {
        auth.team(&headers, team.id, Scope::write(FLAG_SCOPE))
            .await?;
        edit::update(db, &context, team, user, flag, change).await?;
    }
    sqlx::query(
        "UPDATE early_access_features SET name = coalesce($3, name), \
         description = coalesce($4, description), stage = coalesce($5, stage), \
         documentation_url = coalesce($6, documentation_url), \
         image_url = coalesce($7, image_url), payload = coalesce($8, payload) \
         WHERE team_id = $1 AND id = $2",
    )
    .bind(team.id)
    .bind(id)
    .bind(input.name.as_deref().map(str::trim))
    .bind(&input.description)
    .bind(&input.stage)
    .bind(&input.documentation_url)
    .bind(&input.image_url)
    .bind(input.payload.map(Value::Object))
    .execute(&mut *db)
    .await?;
    if let Some(assignee) = input.assignee {
        assign(db, team, id, assignee).await?;
    }
    let after = find(db, team.id, id).await?;
    log(db, team, user, "updated", id, &after.name).await?;
    transaction.commit().await?;
    store().changed(team.id);
    Ok(Json(after))
}

/// Deletes an early access feature. Its flag stays, without those who joined. It can be restored.
#[utoipa::path(delete, path = "/api/projects/{team_id}/early_access_feature/{id}",
    operation_id = "deleteEarlyAccessFeature", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204)))]
pub async fn delete(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let auth = &context.auth;
    let access = auth
        .team(&headers, TeamId(team), Scope::write(SCOPE))
        .await?;
    auth.team(&headers, TeamId(team), Scope::write(FLAG_SCOPE))
        .await?;
    let (team, user) = (&access.team, access.user_id);
    let mut transaction = context.postgres.begin().await?;
    let db = &mut *transaction;
    let feature = find(db, team.id, id).await?;
    let kept = "INSERT INTO early_access_features_deleted (id, team_id, feature, enrolled) \
                SELECT e.id, e.team_id, to_jsonb(e), \
                    coalesce(f.filters->'feature_enrollment' = 'true'::jsonb, false) \
                FROM early_access_features e LEFT JOIN feature_flags f ON f.id = e.flag_id \
                WHERE e.team_id = $1 AND e.id = $2";
    let kept = sqlx::query(kept).bind(team.id).bind(id);
    kept.execute(&mut *db).await?;
    let deleted = "DELETE FROM early_access_features WHERE team_id = $1 AND id = $2";
    let deleted = sqlx::query(deleted).bind(team.id).bind(id);
    deleted.execute(&mut *db).await?;
    if let Some(flag) = feature.flag_id().filter(|_| is_active(&feature.stage)) {
        edit::update(db, &context, team, user, flag, enrollment(None)).await?;
    }
    log(db, team, user, "deleted", id, &feature.name).await?;
    transaction.commit().await?;
    store().changed(team.id);
    Ok(StatusCode::NO_CONTENT)
}

/// Brings back a deleted early access feature, and lets those who joined have it again.
#[utoipa::path(post, path = "/api/projects/{team_id}/early_access_feature/{id}/restore",
    operation_id = "restoreEarlyAccessFeature", tag = TAG,
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = EarlyAccessFeature)))]
pub async fn restore(
    State(context): State<Context>,
    Params((team, id)): Params<(i64, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<EarlyAccessFeature>, ApiError> {
    let auth = &context.auth;
    let access = auth
        .team(&headers, TeamId(team), Scope::write(SCOPE))
        .await?;
    auth.team(&headers, TeamId(team), Scope::write(FLAG_SCOPE))
        .await?;
    let (team, user) = (&access.team, access.user_id);
    let mut transaction = context.postgres.begin().await?;
    let db = &mut *transaction;
    let kept: Option<(Value, bool)> = sqlx::query_as(
        "DELETE FROM early_access_features_deleted WHERE team_id = $1 AND id = $2 \
         RETURNING feature, enrolled",
    )
    .bind(team.id)
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    let (feature, enrolled) = kept.ok_or(ApiError::NotFound)?;
    let flag = feature["flag_id"].as_i64();
    if let Some(flag) = flag {
        let refused = |detail: &str| Err(ApiError::invalid("feature_flag_id", detail));
        match edit::lock_flag(db, team, flag).await {
            Ok(flag) if flag.deleted => {
                return refused("The feature flag of this feature is deleted. Restore it first.");
            }
            Ok(flag) if !flag.features.is_empty() => {
                return refused("Its feature flag belongs to another early access feature now.");
            }
            Ok(_) => {}
            Err(ApiError::NotFound) => return refused("Its feature flag is gone."),
            Err(error) => return Err(error),
        }
    }
    // Whoever made it or looked after it may be gone by now.
    sqlx::query(
        "INSERT INTO early_access_features SELECT f.* FROM jsonb_populate_record( \
         NULL::early_access_features, $1 || jsonb_build_object( \
         'created_by', (SELECT id FROM users WHERE id = ($1->>'created_by')::bigint), \
         'assignee_id', (SELECT id FROM users WHERE id = ($1->>'assignee_id')::bigint))) f",
    )
    .bind(&feature)
    .execute(&mut *db)
    .await?;
    if let Some(flag) = flag.filter(|_| enrolled) {
        edit::update(db, &context, team, user, flag, enrollment(Some(true))).await?;
    }
    let restored = find(db, team.id, id).await?;
    log(db, team, user, "restored", id, &restored.name).await?;
    transaction.commit().await?;
    store().changed(team.id);
    Ok(Json(restored))
}

/// What SDKs show to those who can join.
pub async fn for_sdk(
    postgres: &PgPool,
    team: TeamId,
    stages: &[String],
) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT jsonb_build_object('id', e.id, 'name', e.name, 'description', e.description, \
         'stage', e.stage, 'documentationUrl', e.documentation_url, 'imageUrl', e.image_url, \
         'flagKey', f.key, 'payload', e.payload, 'assignee', NULL) \
         FROM early_access_features e LEFT JOIN feature_flags f ON f.id = e.flag_id \
         WHERE e.team_id = $1 AND e.stage = ANY($2) ORDER BY e.created_at, e.id",
    )
    .bind(team)
    .bind(stages)
    .fetch_all(postgres)
    .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn keys() {
        assert_eq!(
            super::key_of("  New Dashboard -- (v2)! "),
            "new-dashboard-v2"
        );
        assert_eq!(super::key_of("snake_case"), "snake_case");
        assert_eq!(super::key_of("新"), "");
    }
}
