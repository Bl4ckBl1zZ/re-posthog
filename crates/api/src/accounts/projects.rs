//! Projects, their members, and environments (teams).

use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, Reach, level, project_level};
use super::activity::{Entry, record};
use super::crypto::random_token;
use super::http::{Body, Ids, Page, Paging, Params, Service, nullable};
use super::login::clean_name;
use super::me::merge;
use super::organizations::UserBasic;

const TOKEN_PREFIX: &str = "phc_";
/// Of one JSON field, as text.
const MAX_JSON: usize = 256 * 1024;
/// Settings of PostHog that have a field of their own here.
const OWN_FIELDS: [&str; 15] = [
    "id",
    "uuid",
    "name",
    "api_token",
    "secret_api_token",
    "secret_api_token_backup",
    "timezone",
    "week_start_day",
    "anonymize_ips",
    "person_processing_opt_out",
    "session_recording_opt_in",
    "session_recording_retention_period",
    "test_account_filters",
    "path_cleaning_filters",
    "app_urls",
];

#[derive(Clone, Serialize, ToSchema)]
pub struct EnvironmentBasic {
    pub id: i64,
    uuid: Uuid,
    pub project_id: i64,
    /// Id of the organisation.
    pub organization: Uuid,
    name: String,
    /// Public. SDKs send it with every event.
    api_token: String,
    timezone: String,
}

#[derive(Serialize, ToSchema)]
pub struct Project {
    id: i64,
    organization_id: Uuid,
    name: String,
    /// Only project members and admins of the organisation have access.
    is_private: bool,
    created_at: DateTime<Utc>,
    /// 1 member, 8 admin, 15 owner. Admin for project admins as well.
    effective_membership_level: i16,
    /// Token of the first environment.
    api_token: Option<String>,
    pub environments: Vec<EnvironmentBasic>,
}

#[derive(sqlx::FromRow)]
struct ProjectRow {
    id: i64,
    organization_id: Uuid,
    name: String,
    is_private: bool,
    created_at: DateTime<Utc>,
    level: i16,
    project_admin: Option<bool>,
}

#[derive(sqlx::FromRow)]
struct TeamRow {
    id: i64,
    uuid: Uuid,
    project_id: i64,
    name: String,
    api_token: String,
    timezone: String,
}

impl Accounts {
    /// Projects that the caller can access, in one organisation or all, or the
    /// one with this id.
    pub async fn visible_projects(
        &self,
        caller: &Caller,
        organization: Option<Uuid>,
        id: Option<i64>,
    ) -> Result<Vec<Project>, ApiError> {
        let rows: Vec<ProjectRow> = sqlx::query_as(
            "SELECT p.id, p.organization_id, p.name, p.is_private, p.created_at, m.level,
                 pm.is_admin AS project_admin
             FROM projects p
             JOIN organizations o ON o.id = p.organization_id
             JOIN organization_members m
                 ON m.organization_id = p.organization_id AND m.user_id = $1
             LEFT JOIN project_members pm ON pm.project_id = p.id AND pm.user_id = m.user_id
             WHERE ($2::uuid IS NULL OR p.organization_id = $2)
                 AND ($3::bigint IS NULL OR p.id = $3)
                 AND ($4 OR NOT o.enforce_2fa)
             ORDER BY p.name, p.id",
        )
        .bind(caller.user_id)
        .bind(organization)
        .bind(id)
        .bind(caller.has_2fa)
        .fetch_all(&self.pool)
        .await?;
        let mut projects = Vec::new();
        for row in rows {
            let level = project_level(level(row.level), row.is_private, row.project_admin);
            let Some(level) = level else { continue };
            if !caller.reaches_organization(row.organization_id) {
                continue;
            }
            projects.push(Project {
                id: row.id,
                organization_id: row.organization_id,
                name: row.name,
                is_private: row.is_private,
                created_at: row.created_at,
                effective_membership_level: level as i16,
                api_token: None,
                environments: Vec::new(),
            });
        }
        let ids: Vec<i64> = projects.iter().map(|project| project.id).collect();
        // The one that was made with the project comes first.
        let teams: Vec<TeamRow> = sqlx::query_as(
            "SELECT id, uuid, project_id, name, api_token, timezone FROM teams
             WHERE project_id = ANY($1) ORDER BY project_id, id <> project_id, id",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        for team in teams
            .into_iter()
            .filter(|team| caller.reaches_team(team.id))
        {
            let mut all = projects.iter_mut();
            if let Some(project) = all.find(|project| project.id == team.project_id) {
                project.api_token.get_or_insert(team.api_token.clone());
                project.environments.push(EnvironmentBasic {
                    id: team.id,
                    uuid: team.uuid,
                    project_id: team.project_id,
                    organization: project.organization_id,
                    name: team.name,
                    api_token: team.api_token,
                    timezone: team.timezone,
                });
            }
        }
        // Left empty by the limits of a key.
        projects.retain(|project| caller.key().is_none() || !project.environments.is_empty());
        Ok(projects)
    }

    pub async fn environment_of(
        &self,
        caller: &Caller,
        id: i64,
    ) -> Result<Option<EnvironmentBasic>, ApiError> {
        let project = sqlx::query_scalar("SELECT project_id FROM teams WHERE id = $1");
        let project: Option<i64> = project.bind(id).fetch_optional(&self.pool).await?;
        let Some(project) = project else {
            return Ok(None);
        };
        let projects = self.visible_projects(caller, None, Some(project)).await?;
        let mut teams = projects
            .into_iter()
            .flat_map(|project| project.environments);
        Ok(teams.find(|team| team.id == id))
    }

    /// The one opened last, or else the first of the current organisation.
    pub async fn current_environment(
        &self,
        caller: &Caller,
    ) -> Result<Option<EnvironmentBasic>, ApiError> {
        if let Some(id) = caller.last_team
            && let Some(team) = self.environment_of(caller, id).await?
        {
            return Ok(Some(team));
        }
        let organization = self.current_organization(caller).await?;
        for organization in [organization, None] {
            let projects = self.visible_projects(caller, organization, None).await?;
            let mut teams = projects
                .into_iter()
                .flat_map(|project| project.environments);
            if let Some(team) = teams.next() {
                return Ok(Some(team));
            }
        }
        Ok(None)
    }

    /// Ids of the current environment and its project.
    pub async fn current_team(&self, caller: &Caller) -> Result<Option<(i64, i64)>, ApiError> {
        let team = self.current_environment(caller).await?;
        Ok(team.map(|team| (team.id, team.project_id)))
    }

    /// Teams of a project or an organisation with their tokens, to drop them from
    /// the cache after a deletion.
    pub async fn team_tokens(
        &self,
        project: Option<i64>,
        organization: Option<Uuid>,
    ) -> Result<Vec<(i64, String)>, ApiError> {
        let teams = sqlx::query_as(
            "SELECT t.id, t.api_token FROM teams t JOIN projects p ON p.id = t.project_id
             WHERE p.id = $1 OR p.organization_id = $2",
        );
        let teams = teams.bind(project).bind(organization);
        Ok(teams.fetch_all(&self.pool).await?)
    }

    pub async fn forget_teams(&self, teams: &[(i64, String)]) {
        for (id, token) in teams {
            self.directory.forget(*id, &[token]).await;
        }
    }

    async fn one_project(&self, reach: &Reach) -> Result<Json<Project>, ApiError> {
        let projects = self.visible_projects(&reach.caller, None, Some(reach.project_id));
        projects.await?.pop().map(Json).ok_or(ApiError::NotFound)
    }
}

/// With one environment that has the same id. Ids come from the sequence of the
/// environments, so that a later environment cannot take the id of a project.
pub async fn insert_project(
    db: &mut Transaction<'_, Postgres>,
    user_id: i64,
    organization: Uuid,
    name: &str,
    is_private: bool,
) -> Result<(i64, String), sqlx::Error> {
    // Again if the migration brought a project with this id.
    let id: i64 = loop {
        let id = sqlx::query_scalar(
            "INSERT INTO projects (id, organization_id, name, is_private)
             VALUES (nextval(pg_get_serial_sequence('teams', 'id')), $1, $2, $3)
             ON CONFLICT (id) DO NOTHING RETURNING id",
        );
        let id = id.bind(organization).bind(name).bind(is_private);
        if let Some(id) = id.fetch_optional(&mut **db).await? {
            break id;
        }
    };
    let token = random_token(TOKEN_PREFIX);
    sqlx::query("INSERT INTO teams (id, project_id, name, api_token) VALUES ($1, $1, $2, $3)")
        .bind(id)
        .bind(name)
        .bind(&token)
        .execute(&mut **db)
        .await?;
    let entry = Entry {
        organization,
        team: Some(id),
        user: user_id,
        scope: "Project",
        item: id.to_string(),
        action: "created",
        detail: json!({ "is_private": is_private }),
    };
    record(db, entry).await?;
    Ok((id, token))
}

fn entry<'a>(
    reach: &Reach,
    team: Option<i64>,
    scope: &'a str,
    item: impl ToString,
    action: &'a str,
    detail: Value,
) -> Entry<'a> {
    Entry {
        organization: reach.organization_id,
        team,
        user: reach.caller.user_id,
        scope,
        item: item.to_string(),
        action,
        detail,
    }
}

/// Projects of all organisations that the caller can access.
#[utoipa::path(get, path = "/api/projects/", operation_id = "listProjects", tag = "projects",
    params(Paging),
    responses((status = 200, body = Page<Project>), (status = "4XX", body = ErrorBody)))]
pub async fn list(
    Service(accounts): Service,
    headers: HeaderMap,
    Params(paging): Params<Paging>,
) -> Result<Json<Page<Project>>, ApiError> {
    let caller = accounts.caller(&headers, Scope::read("project")).await?;
    let all = accounts.visible_projects(&caller, None, None).await?;
    let url = format!("{}/api/projects/", accounts.site);
    Ok(Page::new(all, &paging, &url))
}

#[utoipa::path(get, path = "/api/organizations/{organization}/projects/",
    operation_id = "listOrganizationProjects", tag = "projects",
    params(("organization" = String, Path, description = "Id, or `@current`"), Paging),
    responses((status = 200, body = Page<Project>), (status = "4XX", body = ErrorBody)))]
pub async fn list_in_organization(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Params(paging): Params<Paging>,
) -> Result<Json<Page<Project>>, ApiError> {
    let scope = Scope::read("project");
    let access = accounts
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let all = accounts.visible_projects(&access.caller, Some(access.id), None);
    let all = all.await?;
    let url = format!(
        "{}/api/organizations/{}/projects/",
        accounts.site, access.id
    );
    Ok(Page::new(all, &paging, &url))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateProject {
    name: String,
    #[serde(default)]
    is_private: bool,
}

/// In the current organisation. Needs an admin of it.
#[utoipa::path(post, path = "/api/projects/", operation_id = "createProject", tag = "projects",
    request_body = CreateProject,
    responses((status = 201, body = Project), (status = "4XX", body = ErrorBody)))]
pub async fn create(
    service: Service,
    headers: HeaderMap,
    body: Body<CreateProject>,
) -> Result<(StatusCode, Json<Project>), ApiError> {
    create_in_organization(service, Ids("@current".into()), headers, body).await
}

/// Needs an admin. The project gets one environment with the same id.
#[utoipa::path(post, path = "/api/organizations/{organization}/projects/",
    operation_id = "createOrganizationProject", tag = "projects",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    request_body = CreateProject,
    responses((status = 201, body = Project), (status = "4XX", body = ErrorBody)))]
pub async fn create_in_organization(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<CreateProject>,
) -> Result<(StatusCode, Json<Project>), ApiError> {
    let scope = Scope::write("project");
    let access = accounts
        .organization(&headers, &id, scope, Level::Admin)
        .await?;
    let name = clean_name("name", &input.name)?;
    let mut db = accounts.pool.begin().await?;
    let user = access.caller.user_id;
    let (id, token) = insert_project(&mut db, user, access.id, &name, input.is_private).await?;
    db.commit().await?;
    accounts.directory.forget(id, &[&token]).await;
    let projects = accounts.visible_projects(&access.caller, None, Some(id));
    let project = projects.await?.pop().ok_or(ApiError::NotFound)?;
    Ok((StatusCode::CREATED, Json(project)))
}

#[utoipa::path(get, path = "/api/projects/{project}/", operation_id = "getProject",
    tag = "projects", params(("project" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = Project), (status = "4XX", body = ErrorBody)))]
pub async fn retrieve(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Project>, ApiError> {
    let scope = Scope::read("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Member);
    accounts.one_project(&reach.await?).await
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateProject {
    name: Option<String>,
    is_private: Option<bool>,
}

/// Needs an admin of the project.
#[utoipa::path(patch, path = "/api/projects/{project}/", operation_id = "updateProject",
    tag = "projects", params(("project" = String, Path, description = "Id, or `@current`")),
    request_body = UpdateProject,
    responses((status = 200, body = Project), (status = "4XX", body = ErrorBody)))]
pub async fn update(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<UpdateProject>,
) -> Result<Json<Project>, ApiError> {
    let scope = Scope::write("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Admin);
    let reach = reach.await?;
    let name = input.name.map(|name| clean_name("name", &name));
    let name = name.transpose()?;
    let changes = json!({ "name": name.is_some(), "is_private": input.is_private });
    let mut db = accounts.pool.begin().await?;
    sqlx::query(
        "UPDATE projects SET name = coalesce($2, name), is_private = coalesce($3, is_private)
         WHERE id = $1",
    )
    .bind(reach.project_id)
    .bind(name)
    .bind(input.is_private)
    .execute(&mut *db)
    .await?;
    let entry = entry(
        &reach,
        None,
        "Project",
        reach.project_id,
        "updated",
        changes,
    );
    record(&mut db, entry).await?;
    db.commit().await?;
    accounts.one_project(&reach).await
}

/// Deletes the project with its environments, settings and tokens. Needs an admin
/// of the organisation. Captured events are not removed by this.
#[utoipa::path(delete, path = "/api/projects/{project}/", operation_id = "deleteProject",
    tag = "projects", params(("project" = String, Path, description = "Id, or `@current`")),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Admin);
    let reach = reach.await?;
    if reach.organization_level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let teams = accounts.team_tokens(Some(reach.project_id), None).await?;
    let mut db = accounts.pool.begin().await?;
    sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(reach.project_id)
        .execute(&mut *db)
        .await?;
    let entry = entry(
        &reach,
        None,
        "Project",
        reach.project_id,
        "deleted",
        json!({}),
    );
    record(&mut db, entry).await?;
    db.commit().await?;
    accounts.forget_teams(&teams).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
pub struct ProjectMember {
    user: UserBasic,
    is_admin: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ProjectMembers {
    /// Those who were added to the project. Admins of the organisation have access
    /// without being listed, and everyone has if the project is not private.
    results: Vec<ProjectMember>,
}

#[utoipa::path(get, path = "/api/projects/{project}/members/",
    operation_id = "listProjectMembers", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = ProjectMembers), (status = "4XX", body = ErrorBody)))]
pub async fn list_members(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<ProjectMembers>, ApiError> {
    let scope = Scope::read("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Member);
    let rows: Vec<(Uuid, String, String, bool)> = sqlx::query_as(
        "SELECT u.uuid, u.name, u.email, m.is_admin
         FROM project_members m JOIN users u ON u.id = m.user_id
         WHERE m.project_id = $1 ORDER BY lower(u.email)",
    )
    .bind(reach.await?.project_id)
    .fetch_all(&accounts.pool)
    .await?;
    let member = |(uuid, name, email, is_admin)| ProjectMember {
        user: UserBasic { uuid, name, email },
        is_admin,
    };
    let results = rows.into_iter().map(member).collect();
    Ok(Json(ProjectMembers { results }))
}

#[derive(Deserialize, ToSchema)]
pub struct PutProjectMember {
    /// May change the project and its members.
    #[serde(default)]
    is_admin: bool,
}

/// Adds a member of the organisation to the project, or changes them. Needs an
/// admin of the project.
#[utoipa::path(put, path = "/api/projects/{project}/members/{user}/",
    operation_id = "putProjectMember", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`"), ("user" = Uuid, Path)),
    request_body = PutProjectMember,
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn put_member(
    Service(accounts): Service,
    Ids((id, user)): Ids<(String, Uuid)>,
    headers: HeaderMap,
    Body(input): Body<PutProjectMember>,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Admin);
    let reach = reach.await?;
    let mut db = accounts.pool.begin().await?;
    // The share lock waits for a removal from the organisation to finish.
    let user: Option<i64> = sqlx::query_scalar(
        "INSERT INTO project_members (project_id, organization_id, user_id, is_admin)
         SELECT $1, m.organization_id, m.user_id, $4
         FROM organization_members m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $2 AND u.uuid = $3 FOR KEY SHARE OF m
         ON CONFLICT (project_id, user_id) DO UPDATE SET is_admin = $4
         RETURNING user_id",
    )
    .bind(reach.project_id)
    .bind(reach.organization_id)
    .bind(user)
    .bind(input.is_admin)
    .fetch_optional(&mut *db)
    .await?;
    let user = user.ok_or(ApiError::NotFound)?;
    let detail = json!({ "user_id": user, "is_admin": input.is_admin });
    let (item, action) = (reach.project_id, "member_changed");
    record(
        &mut db,
        entry(&reach, None, "Project", item, action, detail),
    )
    .await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Needs an admin of the project, or `user` is the caller.
#[utoipa::path(delete, path = "/api/projects/{project}/members/{user}/",
    operation_id = "removeProjectMember", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`"), ("user" = Uuid, Path)),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn remove_member(
    Service(accounts): Service,
    Ids((id, user)): Ids<(String, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Member);
    let reach = reach.await?;
    let mut db = accounts.pool.begin().await?;
    let user: Option<i64> = sqlx::query_scalar(
        "DELETE FROM project_members m USING users u
         WHERE u.id = m.user_id AND m.project_id = $1 AND u.uuid = $2 RETURNING u.id",
    )
    .bind(reach.project_id)
    .bind(user)
    .fetch_optional(&mut *db)
    .await?;
    if reach.level < Level::Admin && user != Some(reach.caller.user_id) {
        return Err(ApiError::Forbidden);
    }
    let user = user.ok_or(ApiError::NotFound)?;
    let (item, action) = (reach.project_id, "member_removed");
    let detail = json!({ "user_id": user });
    record(
        &mut db,
        entry(&reach, None, "Project", item, action, detail),
    )
    .await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Those of the project that the credential may access.
#[utoipa::path(get, path = "/api/projects/{project}/environments/",
    operation_id = "listEnvironments", tag = "environments",
    params(("project" = String, Path, description = "Id, or `@current`"), Paging),
    responses((status = 200, body = Page<EnvironmentBasic>), (status = "4XX", body = ErrorBody)))]
pub async fn list_environments(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Params(paging): Params<Paging>,
) -> Result<Json<Page<EnvironmentBasic>>, ApiError> {
    let scope = Scope::read("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Member);
    let Json(project) = accounts.one_project(&reach.await?).await?;
    let url = format!(
        "{}/api/projects/{}/environments/",
        accounts.site, project.id
    );
    Ok(Page::new(project.environments, &paging, &url))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateEnvironment {
    name: String,
}

/// Needs an admin of the project.
#[utoipa::path(post, path = "/api/projects/{project}/environments/",
    operation_id = "createEnvironment", tag = "environments",
    params(("project" = String, Path, description = "Id, or `@current`")),
    request_body = CreateEnvironment,
    responses((status = 201, body = Environment), (status = "4XX", body = ErrorBody)))]
pub async fn create_environment(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<CreateEnvironment>,
) -> Result<(StatusCode, Json<Environment>), ApiError> {
    let scope = Scope::write("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Admin);
    let reach = reach.await?;
    let name = clean_name("name", &input.name)?;
    let token = random_token(TOKEN_PREFIX);
    let mut db = accounts.pool.begin().await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO teams (project_id, name, api_token) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(reach.project_id)
    .bind(name)
    .bind(&token)
    .fetch_one(&mut *db)
    .await?;
    let entry = entry(&reach, Some(id), "Team", id, "created", json!({}));
    record(&mut db, entry).await?;
    let environment = environment(&mut db, id, &reach, false).await?;
    db.commit().await?;
    accounts.directory.forget(id, &[&token]).await;
    Ok((StatusCode::CREATED, Json(environment)))
}

/// An environment, called team in PostHog. It has the token, and all events
/// belong to it.
#[derive(Serialize, ToSchema)]
pub struct Environment {
    id: i64,
    uuid: Uuid,
    project_id: i64,
    /// Id of the organisation.
    organization: Uuid,
    /// 1 member, 8 admin, 15 owner. Admin for project admins as well.
    effective_membership_level: i16,
    name: String,
    /// Public. SDKs send it with every event.
    api_token: String,
    /// IANA name.
    timezone: String,
    /// 0 Sunday, 1 Monday.
    week_start_day: i16,
    anonymize_ips: bool,
    /// Person filters use current properties, not those as of the event.
    person_properties_current: bool,
    person_processing_opt_out: bool,
    cookieless_enabled: bool,
    drop_events_older_than_seconds: Option<i64>,
    /// Record sessions.
    session_recording_opt_in: bool,
    replay_retention_days: i32,
    #[schema(value_type = Vec<Object>)]
    test_account_filters: Value,
    #[schema(value_type = Vec<Object>)]
    path_cleaning_filters: Value,
    app_urls: Vec<String>,
    /// All other settings, with PostHog's names and values.
    #[schema(value_type = Object)]
    settings: Value,
    created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct EnvironmentRow {
    id: i64,
    uuid: Uuid,
    name: String,
    api_token: String,
    timezone: String,
    week_starts_monday: bool,
    anonymize_ips: bool,
    person_properties_current: bool,
    person_processing_opt_out: bool,
    cookieless_enabled: bool,
    drop_seconds: Option<i64>,
    replay_enabled: bool,
    replay_retention_days: i32,
    test_account_filters: Value,
    path_cleaning_filters: Value,
    app_urls: Vec<String>,
    settings: Value,
    created_at: DateTime<Utc>,
}

async fn environment(
    db: &mut PgConnection,
    id: i64,
    reach: &Reach,
    lock: bool,
) -> Result<Environment, ApiError> {
    if lock {
        let lock = sqlx::query("SELECT 1 FROM teams WHERE id = $1 FOR UPDATE").bind(id);
        lock.execute(&mut *db).await?;
    }
    let row: EnvironmentRow = sqlx::query_as(
        "SELECT id, uuid, name, api_token, timezone, week_starts_monday, anonymize_ips,
             person_properties_current, person_processing_opt_out, cookieless_enabled,
             extract(epoch FROM drop_events_older_than)::bigint AS drop_seconds,
             replay_enabled, replay_retention_days, test_account_filters,
             path_cleaning_filters, app_urls, settings, created_at
         FROM teams WHERE id = $1 AND project_id = $2",
    )
    .bind(id)
    .bind(reach.project_id)
    .fetch_one(db)
    .await?;
    Ok(Environment {
        id: row.id,
        uuid: row.uuid,
        project_id: reach.project_id,
        organization: reach.organization_id,
        effective_membership_level: reach.level as i16,
        name: row.name,
        api_token: row.api_token,
        timezone: row.timezone,
        week_start_day: row.week_starts_monday.into(),
        anonymize_ips: row.anonymize_ips,
        person_properties_current: row.person_properties_current,
        person_processing_opt_out: row.person_processing_opt_out,
        cookieless_enabled: row.cookieless_enabled,
        drop_events_older_than_seconds: row.drop_seconds,
        session_recording_opt_in: row.replay_enabled,
        replay_retention_days: row.replay_retention_days,
        test_account_filters: row.test_account_filters,
        path_cleaning_filters: row.path_cleaning_filters,
        app_urls: row.app_urls,
        settings: row.settings,
        created_at: row.created_at,
    })
}

#[utoipa::path(get, path = "/api/environments/{environment}/", operation_id = "getEnvironment",
    tag = "environments",
    params(("environment" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = Environment), (status = "4XX", body = ErrorBody)))]
pub async fn get_environment(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Environment>, ApiError> {
    let scope = Scope::read("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Member);
    let (id, reach) = access.await?;
    let mut db = accounts.pool.acquire().await?;
    environment(&mut db, id, &reach, false).await.map(Json)
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateEnvironment {
    name: Option<String>,
    timezone: Option<String>,
    /// 0 Sunday, 1 Monday.
    week_start_day: Option<i16>,
    anonymize_ips: Option<bool>,
    person_properties_current: Option<bool>,
    person_processing_opt_out: Option<bool>,
    cookieless_enabled: Option<bool>,
    /// Null keeps old events.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<i64>)]
    drop_events_older_than_seconds: Option<Option<i64>>,
    session_recording_opt_in: Option<bool>,
    replay_retention_days: Option<i32>,
    #[schema(value_type = Option<Vec<Object>>)]
    test_account_filters: Option<Vec<Value>>,
    #[schema(value_type = Option<Vec<Object>>)]
    path_cleaning_filters: Option<Vec<Value>>,
    app_urls: Option<Vec<String>>,
    /// Merged into the settings. A null removes one, which is the same as its
    /// default.
    #[schema(value_type = Option<Object>)]
    settings: Option<Map<String, Value>>,
}

impl UpdateEnvironment {
    /// Checks the input and puts it into `target`. Returns the names of the
    /// fields that were sent.
    fn apply(self, target: &mut Environment) -> Result<Vec<&'static str>, ApiError> {
        let mut changed = Vec::new();
        if let Some(name) = self.name {
            target.name = clean_name("name", &name)?;
            changed.push("name");
        }
        if let Some(timezone) = self.timezone {
            if timezone.parse::<chrono_tz::Tz>().is_err() {
                return Err(ApiError::invalid(
                    "timezone",
                    "This is not a known time zone.",
                ));
            }
            target.timezone = timezone;
            changed.push("timezone");
        }
        if let Some(day) = self.week_start_day {
            if !(0..=1).contains(&day) {
                return Err(ApiError::invalid("week_start_day", "Use 0 or 1."));
            }
            target.week_start_day = day;
            changed.push("week_start_day");
        }
        if let Some(seconds) = self.drop_events_older_than_seconds {
            // At most 100 years.
            if seconds.is_some_and(|seconds| !(1..=3_155_760_000).contains(&seconds)) {
                let attr = "drop_events_older_than_seconds";
                return Err(ApiError::invalid(attr, "Use a positive number of seconds."));
            }
            target.drop_events_older_than_seconds = seconds;
            changed.push("drop_events_older_than_seconds");
        }
        if let Some(days) = self.replay_retention_days {
            if !(1..=3650).contains(&days) {
                return Err(ApiError::invalid("replay_retention_days", "Use 1 to 3650."));
            }
            target.replay_retention_days = days;
            changed.push("replay_retention_days");
        }
        for (name, input, field) in [
            (
                "anonymize_ips",
                self.anonymize_ips,
                &mut target.anonymize_ips,
            ),
            (
                "person_properties_current",
                self.person_properties_current,
                &mut target.person_properties_current,
            ),
            (
                "person_processing_opt_out",
                self.person_processing_opt_out,
                &mut target.person_processing_opt_out,
            ),
            (
                "cookieless_enabled",
                self.cookieless_enabled,
                &mut target.cookieless_enabled,
            ),
            (
                "session_recording_opt_in",
                self.session_recording_opt_in,
                &mut target.session_recording_opt_in,
            ),
        ] {
            if let Some(value) = input {
                *field = value;
                changed.push(name);
            }
        }
        if let Some(urls) = self.app_urls {
            let valid = |url: &String| url.len() <= 1000 && !url.chars().any(char::is_control);
            if urls.len() > 200 || !urls.iter().all(valid) {
                return Err(ApiError::invalid(
                    "app_urls",
                    "Too many or invalid addresses.",
                ));
            }
            target.app_urls = urls;
            changed.push("app_urls");
        }
        for (name, input, field) in [
            (
                "test_account_filters",
                self.test_account_filters,
                &mut target.test_account_filters,
            ),
            (
                "path_cleaning_filters",
                self.path_cleaning_filters,
                &mut target.path_cleaning_filters,
            ),
        ] {
            if let Some(value) = input {
                *field = Value::Array(value);
                check_json(name, field)?;
                changed.push(name);
            }
        }
        if let Some(settings) = self.settings {
            if let Some(name) = OWN_FIELDS.iter().find(|name| settings.contains_key(**name)) {
                let detail = format!("`{name}` is not one of the settings.");
                return Err(ApiError::invalid("settings", detail));
            }
            merge(&mut target.settings, settings);
            check_json("settings", &target.settings)?;
            changed.push("settings");
        }
        Ok(changed)
    }
}

fn check_json(attr: &str, value: &Value) -> Result<(), ApiError> {
    let text = value.to_string();
    // Postgres cannot store NUL in jsonb.
    if text.len() > MAX_JSON || text.contains("\\u0000") {
        return Err(ApiError::invalid(
            attr,
            "This is too large or has invalid text.",
        ));
    }
    Ok(())
}

/// Changes only what is sent. Needs an admin of the project.
#[utoipa::path(patch, path = "/api/environments/{environment}/",
    operation_id = "updateEnvironment", tag = "environments",
    params(("environment" = String, Path, description = "Id, or `@current`")),
    request_body = UpdateEnvironment,
    responses((status = 200, body = Environment), (status = "4XX", body = ErrorBody)))]
pub async fn update_environment(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<UpdateEnvironment>,
) -> Result<Json<Environment>, ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (id, reach) = access.await?;
    let mut db = accounts.pool.begin().await?;
    let mut new = environment(&mut db, id, &reach, true).await?;
    let changed = input.apply(&mut new)?;
    sqlx::query(
        "UPDATE teams SET name = $2, timezone = $3, week_starts_monday = $4,
             anonymize_ips = $5, person_properties_current = $6,
             person_processing_opt_out = $7, cookieless_enabled = $8,
             drop_events_older_than = make_interval(secs => $9::double precision),
             replay_enabled = $10, replay_retention_days = $11, test_account_filters = $12,
             path_cleaning_filters = $13, app_urls = $14, settings = $15
         WHERE id = $1",
    )
    .bind(id)
    .bind(&new.name)
    .bind(&new.timezone)
    .bind(new.week_start_day == 1)
    .bind(new.anonymize_ips)
    .bind(new.person_properties_current)
    .bind(new.person_processing_opt_out)
    .bind(new.cookieless_enabled)
    .bind(
        new.drop_events_older_than_seconds
            .map(|seconds| seconds as f64),
    )
    .bind(new.session_recording_opt_in)
    .bind(new.replay_retention_days)
    .bind(&new.test_account_filters)
    .bind(&new.path_cleaning_filters)
    .bind(&new.app_urls)
    .bind(&new.settings)
    .execute(&mut *db)
    .await?;
    let detail = json!({ "fields": changed });
    record(
        &mut db,
        entry(&reach, Some(id), "Team", id, "updated", detail),
    )
    .await?;
    db.commit().await?;
    accounts.directory.forget(id, &[&new.api_token]).await;
    Ok(Json(new))
}

/// Needs an admin of the organisation. The last environment of a project can only
/// go with the project. Captured events are not removed by this.
#[utoipa::path(delete, path = "/api/environments/{environment}/",
    operation_id = "deleteEnvironment", tag = "environments",
    params(("environment" = String, Path, description = "Id, or `@current`")),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete_environment(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (id, reach) = access.await?;
    if reach.organization_level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let mut db = accounts.pool.begin().await?;
    // One deletion at a time, or the last two could both go.
    sqlx::query("SELECT 1 FROM projects WHERE id = $1 FOR UPDATE")
        .bind(reach.project_id)
        .execute(&mut *db)
        .await?;
    let others: i64 =
        sqlx::query_scalar("SELECT count(*) FROM teams WHERE project_id = $1 AND id <> $2")
            .bind(reach.project_id)
            .bind(id)
            .fetch_one(&mut *db)
            .await?;
    if others == 0 {
        let detail = "This is the only environment. Delete the project instead.";
        return Err(ApiError::Conflict(detail.into()));
    }
    let token: Option<String> =
        sqlx::query_scalar("DELETE FROM teams WHERE id = $1 RETURNING api_token")
            .bind(id)
            .fetch_optional(&mut *db)
            .await?;
    let token = token.ok_or(ApiError::NotFound)?;
    record(
        &mut db,
        entry(&reach, Some(id), "Team", id, "deleted", json!({})),
    )
    .await?;
    db.commit().await?;
    accounts.directory.forget(id, &[&token]).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Gives the environment a new token. SDKs with the old one stop working within
/// seconds, and their events are lost. Needs an admin of the project.
#[utoipa::path(patch, path = "/api/environments/{environment}/reset_token/",
    operation_id = "resetEnvironmentToken", tag = "environments",
    params(("environment" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = Environment), (status = "4XX", body = ErrorBody)))]
pub async fn reset_token(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Json<Environment>, ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (id, reach) = access.await?;
    let mut db = accounts.pool.begin().await?;
    let old = environment(&mut db, id, &reach, true).await?.api_token;
    let token = random_token(TOKEN_PREFIX);
    sqlx::query("UPDATE teams SET api_token = $2 WHERE id = $1")
        .bind(id)
        .bind(&token)
        .execute(&mut *db)
        .await?;
    let new = environment(&mut db, id, &reach, false).await?;
    record(
        &mut db,
        entry(&reach, Some(id), "Team", id, "token_reset", json!({})),
    )
    .await?;
    db.commit().await?;
    accounts.directory.forget(id, &[&old, &token]).await;
    Ok(Json(new))
}
