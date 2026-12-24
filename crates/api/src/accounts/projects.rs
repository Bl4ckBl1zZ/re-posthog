//! Projects, their members, and environments (teams).

use std::collections::{BTreeMap, BTreeSet};

use app_core::activity::{self, Entry, record, record_all};
use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use app_core::event_filter::{self, EventFilter};
use app_core::ids::{TeamId, UserId};
use app_deletion::What;
use axum::Json;
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgExecutor, Postgres, Row as _, Transaction};
use utoipa::ToSchema;
use uuid::Uuid;

use super::Accounts;
use super::access::{Caller, Reach, Which};
use super::activity::record_in_organization;
use super::change::Hold;
use super::crypto::random_token;
use super::http::{Body, Ids, Page, Paging, Params, Service, nullable};
use super::login::clean_name;
use super::me::merge;
use super::organizations::UserBasic;
use super::teams::setting;

const TOKEN_PREFIX: &str = "phc_";
/// Of one JSON field, as text.
const MAX_JSON: usize = 256 * 1024;
/// Settings of PostHog that have a field of their own here.
const OWN_FIELDS: [&str; 16] = [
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
    "ingested_event",
];

#[derive(Clone, Serialize, ToSchema, sqlx::FromRow)]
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
    /// New insights and lists leave out internal and test users.
    test_account_filters_default_checked: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Project {
    id: i64,
    organization_id: Uuid,
    /// The same, as PostHog calls it. Its MCP server finds the organisation with it.
    organization: Uuid,
    name: String,
    /// Only project members and admins of the organisation have access.
    is_private: bool,
    created_at: DateTime<Utc>,
    /// Counts up with each new logo. Null without one.
    picture: Option<i32>,
    /// For grouping the list of projects.
    tags: Vec<String>,
    /// 1 member, 8 admin, 15 owner. Admin for project admins as well.
    effective_membership_level: i16,
    /// Token of the first environment.
    api_token: Option<String>,
    pub environments: Vec<EnvironmentBasic>,
}

impl Accounts {
    /// Those that the caller can access.
    pub async fn visible_projects(
        &self,
        caller: &Caller,
        which: Which,
    ) -> Result<Vec<Project>, ApiError> {
        let rows = self.project_rows(&self.pool, caller, which).await?;
        let rows = rows.into_iter().filter_map(|row| {
            let level = row.level_of(caller)?;
            row.check(caller).is_ok().then_some(Project {
                id: row.id,
                organization_id: row.organization_id,
                organization: row.organization_id,
                name: row.name,
                is_private: row.is_private,
                created_at: row.created_at,
                picture: row.picture,
                tags: row.tags,
                effective_membership_level: level as i16,
                api_token: None,
                environments: Vec::new(),
            })
        });
        let mut projects: Vec<Project> = rows.collect();
        let ids: Vec<i64> = projects.iter().map(|project| project.id).collect();
        // The one that was made with the project comes first.
        let teams: Vec<EnvironmentBasic> = sqlx::query_as(
            "SELECT t.id, t.uuid, t.project_id, p.organization_id AS organization, t.name,
                 t.api_token, t.timezone,
                 coalesce(t.settings->>'test_account_filters_default_checked' = 'true', false)
                     AS test_account_filters_default_checked
             FROM teams t JOIN projects p ON p.id = t.project_id
             WHERE p.id = ANY($1) AND t.deletion_requested_at IS NULL
             ORDER BY p.id, t.id <> p.id, t.id",
        )
        .bind(ids)
        .fetch_all(&self.pool)
        .await?;
        for team in teams {
            let mut all = projects.iter_mut();
            if caller.reaches_team(team.id)
                && let Some(project) = all.find(|project| project.id == team.project_id)
            {
                project.api_token.get_or_insert(team.api_token.clone());
                project.environments.push(team);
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
        let which = Which {
            team: Some(id),
            ..Which::default()
        };
        let projects = self.visible_projects(caller, which).await?;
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
            let which = Which {
                organization,
                ..Which::default()
            };
            let projects = self.visible_projects(caller, which).await?;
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
        db: impl PgExecutor<'_>,
        project: Option<i64>,
        organization: Option<Uuid>,
    ) -> Result<Vec<(i64, String)>, ApiError> {
        let teams = sqlx::query_as(
            "SELECT t.id, t.api_token FROM teams t JOIN projects p ON p.id = t.project_id
             WHERE p.id = $1 OR p.organization_id = $2",
        );
        let teams = teams.bind(project).bind(organization);
        Ok(teams.fetch_all(db).await?)
    }

    pub async fn forget_teams(&self, teams: &[(i64, String)]) {
        for (id, token) in teams {
            self.directory.forget(*id, &[token]).await;
        }
    }

    async fn one_project(&self, caller: &Caller, id: i64) -> Result<Json<Project>, ApiError> {
        let which = Which {
            project: Some(id),
            ..Which::default()
        };
        let projects = self.visible_projects(caller, which).await?;
        projects
            .into_iter()
            .next()
            .map(Json)
            .ok_or(ApiError::NotFound)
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
    sqlx::query(
        "INSERT INTO teams (id, project_id, name, api_token, anonymize_ips)
         SELECT $1, $1, $2, $3, default_anonymize_ips FROM organizations WHERE id = $4",
    )
    .bind(id)
    .bind(name)
    .bind(&token)
    .bind(organization)
    .execute(&mut **db)
    .await?;
    let entry = Entry {
        organization,
        team: Some(TeamId(id)),
        user: Some(UserId(user_id)),
        scope: "Project",
        item: &id.to_string(),
        action: "created",
        detail: json!({ "is_private": is_private }),
    };
    record(db, entry).await?;
    Ok((id, token))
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
    let all = accounts.visible_projects(&caller, Which::default()).await?;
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
    let which = Which {
        organization: Some(access.id),
        ..Which::default()
    };
    let all = accounts.visible_projects(&access.caller, which).await?;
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

/// In the current organisation. Needs an admin of it, or `members_can_create_projects`.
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

/// Needs an admin, or `members_can_create_projects`. The project gets one environment with
/// the same id. A member who makes one is an admin of the project.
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
        .organization(&headers, &id, scope, Level::Member)
        .await?;
    let name = clean_name("name", &input.name)?;
    let (mut db, access) = accounts.change_organization(access, Hold::Shared).await?;
    let is_member = access.level < Level::Admin;
    if is_member {
        let allowed = "SELECT members_can_create_projects FROM organizations WHERE id = $1";
        let allowed = sqlx::query_scalar(allowed).bind(access.id);
        let allowed: bool = allowed.fetch_one(&mut *db).await?;
        if !allowed {
            return Err(ApiError::Refused(
                "Only administrators can create projects in this organization. An administrator \
                 can allow it to members in the settings of the organization.",
            ));
        }
    }
    let user = access.caller.user_id;
    let (id, token) = insert_project(&mut db, user, access.id, &name, input.is_private).await?;
    if is_member {
        sqlx::query(
            "INSERT INTO project_members (project_id, organization_id, user_id, is_admin)
             VALUES ($1, $2, $3, true)",
        )
        .bind(id)
        .bind(access.id)
        .bind(user)
        .execute(&mut *db)
        .await?;
    }
    db.commit().await?;
    accounts.directory.forget(id, &[&token]).await;
    let project = accounts.one_project(&access.caller, id).await?;
    Ok((StatusCode::CREATED, project))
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
    let reach = reach.await?;
    accounts.one_project(&reach.caller, reach.project_id).await
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateProject {
    name: Option<String>,
    is_private: Option<bool>,
    /// All of them. At most 20.
    tags: Option<Vec<String>>,
}

fn clean_tags(tags: Vec<String>) -> Result<Vec<String>, ApiError> {
    // Before the loop, which compares each with all others. Some may be there twice.
    if tags.len() > 100 {
        return Err(ApiError::invalid("tags", "Use at most 20 tags."));
    }
    let mut clean: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().to_owned();
        if tag.is_empty() || tag.chars().count() > 60 || tag.chars().any(char::is_control) {
            let detail = "Each tag needs a text of at most 60 characters.";
            return Err(ApiError::invalid("tags", detail));
        }
        let lower = tag.to_lowercase();
        if !clean.iter().any(|known| known.to_lowercase() == lower) {
            clean.push(tag);
        }
    }
    if clean.len() > 20 {
        return Err(ApiError::invalid("tags", "Use at most 20 tags."));
    }
    Ok(clean)
}

/// Old and new values for the activity log.
async fn project_values(db: &mut PgConnection, id: i64) -> Result<Value, sqlx::Error> {
    let query = "SELECT to_jsonb(p) FROM projects p WHERE id = $1";
    sqlx::query_scalar(query).bind(id).fetch_one(db).await
}

/// Needs an admin of the project, and a session to open a private one to everybody.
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
    if input.is_private == Some(false) {
        reach.caller.needs_session()?;
    }
    let tags = input.tags.map(clean_tags).transpose()?;
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    let item = reach.project_id;
    let before = project_values(&mut db, item).await?;
    sqlx::query(
        "UPDATE projects SET name = coalesce($2, name), is_private = coalesce($3, is_private),
             tags = coalesce($4, tags)
         WHERE id = $1",
    )
    .bind(item)
    .bind(name)
    .bind(input.is_private)
    .bind(tags)
    .execute(&mut *db)
    .await?;
    let after = project_values(&mut db, item).await?;
    let changes = activity::changes(&before, &after, &["name", "is_private", "tags"]);
    if !changes.is_empty() {
        let detail = json!({ "name": after["name"], "changes": changes });
        let entry = reach.record(&mut db, None, "Project", item, "updated", detail);
        entry.await?;
    }
    db.commit().await?;
    accounts.one_project(&reach.caller, reach.project_id).await
}

/// Deletes the project with its environments, settings and tokens. Needs an admin
/// of the organisation. All of it is gone at once, and its data is deleted after a day, in
/// which an instance admin can bring it back.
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
    let (mut db, reach) = accounts.change_project(reach, Hold::Deleted).await?;
    if reach.organization_level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let teams = accounts
        .team_tokens(&mut *db, Some(reach.project_id), None)
        .await?;
    let (item, user) = (reach.project_id, reach.caller.user_id);
    app_deletion::request(&mut db, What::Project(item), Some(user)).await?;
    let entry = reach.record(&mut db, None, "Project", item, "deleted", json!({}));
    entry.await?;
    db.commit().await?;
    accounts.forget_teams(&teams).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct MoveProject {
    /// Id of the organisation that gets the project.
    organization_id: Uuid,
}

/// Gives the project with all its data to another organisation. Its members there keep their
/// access, all others lose it, and invites no longer lead to it. Needs an admin of both
/// organisations with a session.
#[utoipa::path(post, path = "/api/projects/{project}/move/", operation_id = "moveProject",
    tag = "projects", params(("project" = String, Path, description = "Id, or `@current`")),
    request_body = MoveProject,
    responses((status = 200, body = Project), (status = "4XX", body = ErrorBody)))]
pub async fn move_project(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<MoveProject>,
) -> Result<Json<Project>, ApiError> {
    let scope = Scope::write("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Admin);
    let reach = reach.await?;
    reach.caller.needs_session()?;
    if reach.organization_level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let target = input.organization_id.to_string();
    let target = accounts.organization(&headers, &target, scope, Level::Admin);
    let target = target.await.map_err(|error| match error {
        // That of the project was found. This one is in the body.
        ApiError::NotFound | ApiError::Forbidden => ApiError::invalid(
            "organization_id",
            "You must be an administrator of the other organization too.",
        ),
        error => error,
    })?;
    if target.id == reach.organization_id {
        let detail = "The project is in this organization already.";
        return Err(ApiError::invalid("organization_id", detail));
    }
    let (mut db, reach, target) = accounts.change_both(reach, target).await?;
    if reach.organization_level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let (project, from, to) = (reach.project_id, reach.organization_id, target.id);
    // They go through the membership of the old organisation, so they cannot stay as they are.
    let members: Vec<(i64, bool)> = sqlx::query_as(
        "DELETE FROM project_members WHERE project_id = $1 RETURNING user_id, is_admin",
    )
    .bind(project)
    .fetch_all(&mut *db)
    .await?;
    let (users, admins): (Vec<i64>, Vec<bool>) = members.into_iter().unzip();
    for query in [
        "DELETE FROM organization_invite_projects WHERE project_id = $1 AND $2 <> $3",
        "UPDATE projects SET organization_id = $3 WHERE id = $1 AND organization_id = $2",
        "UPDATE annotations SET organization_id = $3
         WHERE project_id = $1 AND organization_id = $2",
        // The history of its things goes along.
        "UPDATE activity_log SET organization_id = $3 WHERE organization_id = $2
             AND team_id IN (SELECT id FROM teams WHERE project_id = $1)",
    ] {
        sqlx::query(query)
            .bind(project)
            .bind(from)
            .bind(to)
            .execute(&mut *db)
            .await?;
    }
    sqlx::query(
        "INSERT INTO project_members (project_id, organization_id, user_id, is_admin)
         SELECT $1, $2, m.user_id, old.is_admin
         FROM unnest($3::bigint[], $4::boolean[]) AS old (user_id, is_admin)
         JOIN organization_members m ON m.organization_id = $2 AND m.user_id = old.user_id",
    )
    .bind(project)
    .bind(to)
    .bind(users)
    .bind(admins)
    .execute(&mut *db)
    .await?;
    let values = project_values(&mut db, project).await?;
    let user = reach.caller.user_id;
    for (organization, action) in [(from, "moved_away"), (to, "moved_here")] {
        let detail = json!({ "name": values["name"] });
        let kind = "Project";
        record_in_organization(&mut db, organization, user, kind, project, action, detail).await?;
    }
    let teams = accounts.team_tokens(&mut *db, Some(project), None).await?;
    db.commit().await?;
    accounts.forget_teams(&teams).await;
    accounts.one_project(&target.caller, project).await
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ProjectMember {
    #[sqlx(flatten)]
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
    let results = sqlx::query_as(
        "SELECT u.uuid, u.name, u.email, u.picture, m.is_admin
         FROM project_members m JOIN users u ON u.id = m.user_id
         WHERE m.project_id = $1 ORDER BY lower(u.email)",
    )
    .bind(reach.await?.project_id)
    .fetch_all(&accounts.pool)
    .await?;
    Ok(Json(ProjectMembers { results }))
}

#[derive(Deserialize, ToSchema)]
pub struct PutProjectMember {
    /// May change the project and its members.
    #[serde(default)]
    is_admin: bool,
}

/// Adds a member of the organisation to the project, or changes them. Needs an
/// admin of the project with a session.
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
    reach.caller.needs_session()?;
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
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
    let entry = reach.record(&mut db, None, "Project", item, action, detail);
    entry.await?;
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
    let (mut db, reach) = accounts.change_project(reach.await?, Hold::Changed).await?;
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
    let entry = reach.record(&mut db, None, "Project", item, action, detail);
    entry.await?;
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
    let reach = reach.await?;
    let project = accounts.one_project(&reach.caller, reach.project_id);
    let Json(project) = project.await?;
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
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO teams (project_id, name, api_token, anonymize_ips)
         SELECT p.id, $2, $3, o.default_anonymize_ips
         FROM projects p JOIN organizations o ON o.id = p.organization_id WHERE p.id = $1
         RETURNING id",
    )
    .bind(reach.project_id)
    .bind(name)
    .bind(&token)
    .fetch_one(&mut *db)
    .await?;
    let entry = reach.record(&mut db, Some(id), "Team", id, "created", json!({}));
    entry.await?;
    let environment = environment(&mut db, id, &reach).await?;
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
    /// Older events are deleted every day. Null keeps them all.
    event_retention_days: Option<i32>,
    /// Record sessions.
    session_recording_opt_in: bool,
    replay_retention_days: i32,
    #[schema(value_type = Vec<Object>)]
    test_account_filters: Value,
    #[schema(value_type = Vec<Object>)]
    path_cleaning_filters: Value,
    app_urls: Vec<String>,
    /// It has received an event at some time. Cannot be changed here.
    ingested_event: bool,
    /// All other settings, with PostHog's names and values.
    #[schema(value_type = Object)]
    settings: Value,
    created_at: DateTime<Utc>,
}

async fn environment(
    db: &mut PgConnection,
    id: i64,
    reach: &Reach,
) -> Result<Environment, ApiError> {
    let row = sqlx::query(
        "SELECT uuid, name, api_token, timezone, week_starts_monday, anonymize_ips,
             person_properties_current, person_processing_opt_out, cookieless_enabled,
             CASE WHEN isfinite(drop_events_older_than)
                 THEN extract(epoch FROM drop_events_older_than)::bigint
             END AS drop_seconds, event_retention_days,
             replay_enabled, replay_retention_days, test_account_filters,
             path_cleaning_filters, array_remove(app_urls, NULL) AS app_urls, ingested_event,
             settings, created_at
         FROM teams WHERE id = $1 AND project_id = $2",
    );
    let row = row.bind(id).bind(reach.project_id).fetch_optional(db);
    let row = &row.await?.ok_or(ApiError::NotFound)?;
    // One that cannot be read shows its default, so that it can be set again.
    Ok(Environment {
        id,
        uuid: row.try_get("uuid")?,
        project_id: reach.project_id,
        organization: reach.organization_id,
        effective_membership_level: reach.level as i16,
        name: row.try_get("name")?,
        api_token: row.try_get("api_token")?,
        timezone: row.try_get("timezone")?,
        week_start_day: row.try_get::<bool, _>("week_starts_monday")?.into(),
        anonymize_ips: row.try_get("anonymize_ips")?,
        person_properties_current: row.try_get("person_properties_current")?,
        person_processing_opt_out: row.try_get("person_processing_opt_out")?,
        cookieless_enabled: row.try_get("cookieless_enabled")?,
        drop_events_older_than_seconds: setting(row, id, "drop_seconds", None),
        event_retention_days: row.try_get("event_retention_days")?,
        session_recording_opt_in: row.try_get("replay_enabled")?,
        replay_retention_days: row.try_get("replay_retention_days")?,
        test_account_filters: setting(row, id, "test_account_filters", json!([])),
        path_cleaning_filters: setting(row, id, "path_cleaning_filters", json!([])),
        app_urls: setting(row, id, "app_urls", vec![]),
        ingested_event: row.try_get("ingested_event")?,
        settings: setting(row, id, "settings", json!({})),
        created_at: row.try_get("created_at")?,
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
    environment(&mut db, id, &reach).await.map(Json)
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
    /// 1 to 36,500. Older events are deleted for good, the first time within a day.
    /// Null keeps them all.
    #[serde(default, deserialize_with = "nullable")]
    #[schema(value_type = Option<i32>)]
    event_retention_days: Option<Option<i32>>,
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
        if let Some(days) = self.event_retention_days {
            if days.is_some_and(|days| !(1..=36_500).contains(&days)) {
                return Err(ApiError::invalid("event_retention_days", "Use 1 to 36500."));
            }
            target.event_retention_days = days;
            changed.push("event_retention_days");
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
            let is_web = |url: &String| {
                let rest = url
                    .strip_prefix("https://")
                    .or_else(|| url.strip_prefix("http://"));
                rest.is_some_and(|rest| !rest.is_empty() && !rest.contains(' '))
            };
            if !urls.iter().all(is_web) {
                return Err(ApiError::invalid(
                    "app_urls",
                    "Each address must start with http:// or https://.",
                ));
            }
            target.app_urls = urls;
            changed.push("app_urls");
        }
        if self
            .test_account_filters
            .iter()
            .flatten()
            .any(|f| !f.is_object())
        {
            let detail = "Each filter must be an object.";
            return Err(ApiError::invalid("test_account_filters", detail));
        }
        for rule in self.path_cleaning_filters.iter().flatten() {
            // One that cannot be read would break every chart that uses the rules.
            let regex = rule["regex"].as_str().filter(|regex| !regex.is_empty());
            if regex.is_none_or(|regex| !is_regex(regex)) {
                let detail = "Each rule needs a valid regular expression.";
                return Err(ApiError::invalid("path_cleaning_filters", detail));
            }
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
            check_known(&settings)?;
            merge(&mut target.settings, settings);
            check_json("settings", &target.settings)?;
            changed.push("settings");
        }
        Ok(changed)
    }
}

/// Settings whose values are in the activity log. None of them is a secret.
const KNOWN_SETTINGS: &[&str] = &[
    "autocapture_exceptions_opt_in",
    "autocapture_opt_out",
    "autocapture_web_vitals_allowed_metrics",
    "autocapture_web_vitals_opt_in",
    "base_currency",
    "capture_console_log_opt_in",
    "capture_dead_clicks",
    "capture_performance_opt_in",
    "data_attributes",
    "default_data_theme",
    "default_experiment_confidence_level",
    "default_experiment_stats_method",
    "default_only_count_matured_users",
    "feature_flag_confirmation_enabled",
    "feature_flag_confirmation_message",
    "flags_persistence_default",
    "heatmaps_opt_in",
    "human_friendly_comparison_periods",
    "logs_settings",
    "modifiers",
    "person_display_name_properties",
    "recording_domains",
    "session_recording_event_trigger_config",
    "session_recording_linked_flag",
    "session_recording_masking_config",
    "session_recording_minimum_duration_milliseconds",
    "session_recording_sample_rate",
    "session_recording_trigger_groups",
    "session_recording_trigger_match_type_config",
    "session_recording_url_blocklist_config",
    "session_recording_url_trigger_config",
    "session_replay_config",
    "survey_config",
    "surveys_opt_in",
    "test_account_filters_default_checked",
];

/// Bytes instead of characters, since the tables for those are not built in.
fn is_regex(text: &str) -> bool {
    let mut parser = regex_syntax::ParserBuilder::new();
    let parser = parser.unicode(false).utf8(false);
    parser.build().parse(text).is_ok()
}

/// SDKs get these settings as they are. A wrong one could stop recording, or record all.
fn check_known(settings: &Map<String, Value>) -> Result<(), ApiError> {
    let is_list = |value: &Value, fits: fn(&Value) -> bool| {
        value.as_array().is_some_and(|all| all.iter().all(fits))
    };
    let is_known = |name: &str, value: &Value| match name {
        "autocapture_opt_out"
        | "autocapture_exceptions_opt_in"
        | "autocapture_web_vitals_opt_in"
        | "capture_console_log_opt_in"
        | "capture_dead_clicks"
        | "capture_performance_opt_in"
        | "heatmaps_opt_in"
        | "test_account_filters_default_checked" => value.is_boolean(),
        "session_recording_sample_rate" => {
            let text = value.as_str().and_then(|text| text.parse().ok());
            let rate: Option<f64> = value.as_f64().or(text);
            rate.is_some_and(|rate| (0.0..=1.0).contains(&rate))
        }
        "session_recording_minimum_duration_milliseconds" => value
            .as_i64()
            .is_some_and(|time| (0..=30_000).contains(&time)),
        "session_recording_masking_config" | "session_replay_config" => value.is_object(),
        "recording_domains" | "person_display_name_properties" => is_list(value, Value::is_string),
        "session_recording_url_trigger_config" | "session_recording_url_blocklist_config" => {
            is_list(value, |rule| {
                rule["url"].is_string() && rule["matching"] == "regex"
            })
        }
        "session_recording_event_trigger_config" => is_list(value, Value::is_string),
        "session_recording_trigger_match_type_config" => value == "all" || value == "any",
        "session_recording_linked_flag" => {
            let variant = &value["variant"];
            value["id"].is_i64()
                && value["key"].as_str().is_some_and(|key| !key.is_empty())
                && (variant.is_null() || variant.is_string())
        }
        "session_recording_trigger_groups" => value["groups"].is_array(),
        "human_friendly_comparison_periods"
        | "flags_persistence_default"
        | "surveys_opt_in"
        | "default_only_count_matured_users"
        | "feature_flag_confirmation_enabled" => value.is_boolean(),
        "base_currency" => value
            .as_str()
            .is_some_and(|code| code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())),
        "default_experiment_stats_method" => value == "bayesian" || value == "frequentist",
        "default_experiment_confidence_level" => {
            let text = value.as_str().and_then(|text| text.parse().ok());
            let level: Option<f64> = value.as_f64().or(text);
            level.is_some_and(|level| (0.5..1.0).contains(&level))
        }
        "feature_flag_confirmation_message" => value
            .as_str()
            .is_some_and(|text| text.chars().count() <= 1000),
        "survey_config" => value.is_object(),
        "modifiers" => {
            let rules = &value["customChannelTypeRules"];
            value.is_object() && (rules.is_null() || is_list(rules, is_channel_rule))
        }
        event_filter::SETTING => EventFilter::parse(value).is_some(),
        _ => true,
    };
    let wrong = |(name, value): &(&String, &Value)| !value.is_null() && !is_known(name, value);
    match settings.iter().find(wrong) {
        Some((name, _)) => {
            let detail = format!("The value of `{name}` is not valid.");
            Err(ApiError::invalid("settings", detail))
        }
        None => Ok(()),
    }
}

/// `{id, channel_type, combiner, items: [{id, key, op, value}]}`, as PostHog stores it. The
/// query engine leaves out what it cannot read, so a wrong one would do nothing.
fn is_channel_rule(rule: &Value) -> bool {
    let has_name = rule["channel_type"].as_str().is_some_and(|name| {
        let length = name.trim().chars().count();
        (1..=100).contains(&length)
    });
    let is_combined = rule["combiner"] == "AND" || rule["combiner"] == "OR";
    let is_item = |item: &Value| item["key"].is_string() && item["op"].is_string();
    let has_items = rule["items"].as_array();
    has_name && is_combined && has_items.is_some_and(|items| items.iter().all(is_item))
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
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    let mut new = environment(&mut db, id, &reach).await?;
    let before = json!(new);
    let changed = input.apply(&mut new)?;
    // Those that may be unreadable are only written if they were sent.
    let sent = |name| changed.contains(&name);
    sqlx::query(
        "UPDATE teams SET name = $2, timezone = $3, week_starts_monday = $4,
             anonymize_ips = $5, person_properties_current = $6,
             person_processing_opt_out = $7, cookieless_enabled = $8,
             drop_events_older_than = CASE WHEN $16
                 THEN make_interval(secs => $9::double precision)
                 ELSE drop_events_older_than END,
             replay_enabled = $10, replay_retention_days = $11,
             test_account_filters = coalesce($12, test_account_filters),
             path_cleaning_filters = coalesce($13, path_cleaning_filters),
             app_urls = coalesce($14, app_urls), settings = coalesce($15, settings),
             event_retention_days = $17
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
    .bind(sent("test_account_filters").then_some(&new.test_account_filters))
    .bind(sent("path_cleaning_filters").then_some(&new.path_cleaning_filters))
    .bind(sent("app_urls").then_some(&new.app_urls))
    .bind(sent("settings").then_some(&new.settings))
    .bind(sent("drop_events_older_than_seconds"))
    .bind(new.event_retention_days)
    .execute(&mut *db)
    .await?;
    let changes = changes_of(&before, &json!(new), &changed);
    if !changes.is_empty() {
        let detail = json!({ "name": new.name, "changes": changes });
        let entry = reach.record(&mut db, Some(id), "Team", id, "updated", detail);
        entry.await?;
    }
    db.commit().await?;
    accounts.directory.forget(id, &[&new.api_token]).await;
    Ok(Json(new))
}

/// With old and new values, and each setting for itself. Of settings that this server does not
/// know, such as the address of a webhook, only the name. The same for filters that often hold
/// addresses of people: all members of the project can read the log.
fn changes_of(before: &Value, after: &Value, fields: &[&str]) -> Vec<Value> {
    const PRIVATE: &str = "test_account_filters";
    let is_shown = |field: &&str| *field != "settings" && *field != PRIVATE;
    let own: Vec<&str> = fields.iter().copied().filter(is_shown).collect();
    let mut changes = activity::changes(before, after, &own);
    if fields.contains(&PRIVATE) && before[PRIVATE] != after[PRIVATE] {
        changes.push(activity::only_name(PRIVATE));
    }
    let settings = |value: &Value| value["settings"].as_object().cloned().unwrap_or_default();
    let (before, after) = (settings(before), settings(after));
    let names: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    for name in names {
        let value = |all: &Map<String, Value>| all.get(name).cloned().unwrap_or_default();
        let (old, new) = (value(&before), value(&after));
        if old == new {
            continue;
        }
        let is_known = KNOWN_SETTINGS.contains(&name.as_str());
        let change = is_known
            .then(|| activity::change(name, &old, &new))
            .flatten();
        changes.push(change.unwrap_or_else(|| activity::only_name(name)));
    }
    changes
}

#[derive(Deserialize, ToSchema)]
pub struct ApplyFilter {
    enabled: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Applied {
    /// Insights that were set to the other value before.
    changed: usize,
}

/// Turns the filter for internal and test users on or off in every insight of the project that
/// has one. SQL has none. Needs an admin of the project.
#[utoipa::path(post, path = "/api/environments/{environment}/apply_test_account_filter/",
    operation_id = "applyTestAccountFilter", tag = "environments",
    params(("environment" = String, Path, description = "Id, or `@current`")),
    request_body = ApplyFilter,
    responses((status = 200, body = Applied), (status = "4XX", body = ErrorBody)))]
pub async fn apply_test_account_filter(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<ApplyFilter>,
) -> Result<Json<Applied>, ApiError> {
    let scope = Scope::write("project");
    let access = accounts.environment_access(&headers, &id, scope, Level::Admin);
    let (id, reach) = access.await?;
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    // Those of all environments: they share their insights.
    let changed: Vec<(i64, i64)> = sqlx::query_as(
        "UPDATE insights SET
             query = jsonb_set(query, '{source,filterTestAccounts}', to_jsonb($2::boolean))
         WHERE team_id IN (SELECT id FROM teams WHERE project_id = $1) AND deleted_at IS NULL
             AND query->>'kind' = 'InsightVizNode'
             AND query#>>'{source,kind}' = ANY($3)
             AND coalesce(query#>>'{source,filterTestAccounts}' = 'true', false) <> $2
         RETURNING team_id, id",
    )
    .bind(reach.project_id)
    .bind(input.enabled)
    .bind([
        "TrendsQuery",
        "FunnelsQuery",
        "RetentionQuery",
        "PathsQuery",
        "StickinessQuery",
        "LifecycleQuery",
    ])
    .fetch_all(&mut *db)
    .await?;
    let mut teams: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for (team, insight) in &changed {
        teams.entry(*team).or_default().push(insight.to_string());
    }
    let change = json!({
        "field": "filterTestAccounts", "before": !input.enabled, "after": input.enabled,
    });
    for (team, insights) in teams {
        let entry = Entry {
            organization: reach.organization_id,
            team: Some(TeamId(team)),
            user: Some(UserId(reach.caller.user_id)),
            scope: "Insight",
            item: "",
            action: "updated",
            detail: json!({ "changes": [change] }),
        };
        record_all(&mut db, entry, &insights).await?;
    }
    let detail = json!({ "enabled": input.enabled, "insights": changed.len() });
    let action = "test_filter_applied";
    let entry = reach.record(&mut db, Some(id), "Team", id, action, detail);
    entry.await?;
    db.commit().await?;
    Ok(Json(Applied {
        changed: changed.len(),
    }))
}

/// Needs an admin of the organisation. It is gone at once, and its data is deleted after
/// a day, in which an instance admin can bring it back. The first environment of a
/// project has the dashboards and insights of all, so it can only go with the project,
/// like the last one.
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
    let (mut db, reach) = accounts.change_project(reach, Hold::Deleted).await?;
    if reach.organization_level < Level::Admin {
        return Err(ApiError::Forbidden);
    }
    let others: i64 =
        sqlx::query_scalar("SELECT count(*) FROM live_teams WHERE project_id = $1 AND id <> $2")
            .bind(reach.project_id)
            .bind(id)
            .fetch_one(&mut *db)
            .await?;
    if others == 0 {
        let detail = "This is the only environment. Delete the project instead.";
        return Err(ApiError::Conflict(detail.into()));
    }
    // The same one as in `app_product::http::access`.
    let first: i64 = sqlx::query_scalar(
        "SELECT id FROM teams WHERE project_id = $1 ORDER BY id <> project_id, id LIMIT 1",
    )
    .bind(reach.project_id)
    .fetch_one(&mut *db)
    .await?;
    if id == first {
        let detail = "Dashboards and insights of the whole project belong to its first \
                      environment. Delete the whole project, or keep this environment.";
        return Err(ApiError::invalid("environment", detail));
    }
    app_deletion::request(&mut db, What::Team(id), Some(reach.caller.user_id)).await?;
    let entry = reach.record(&mut db, Some(id), "Team", id, "deleted", json!({}));
    entry.await?;
    db.commit().await?;
    accounts.directory.forget_ids(&[TeamId(id)]).await;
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
    let (mut db, reach) = accounts.change_project(reach, Hold::Deleted).await?;
    let old = environment(&mut db, id, &reach).await?.api_token;
    let token = random_token(TOKEN_PREFIX);
    sqlx::query("UPDATE teams SET api_token = $2 WHERE id = $1")
        .bind(id)
        .bind(&token)
        .execute(&mut *db)
        .await?;
    let new = environment(&mut db, id, &reach).await?;
    let entry = reach.record(&mut db, Some(id), "Team", id, "token_reset", json!({}));
    entry.await?;
    db.commit().await?;
    accounts.directory.forget(id, &[&old, &token]).await;
    Ok(Json(new))
}
