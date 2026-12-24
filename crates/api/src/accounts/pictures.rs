//! Pictures of people, organisations and projects. The browser makes them small before it
//! sends them, so they fit into the database.

use app_core::auth::{Level, Scope};
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use super::activity::record_in_organization;
use super::change::Hold;
use super::http::{Body, Ids, Service};

/// A square of 256 pixels takes a tenth of it.
const MAX_BYTES: usize = 256 * 1024;

#[derive(Deserialize, ToSchema)]
pub struct NewPicture {
    /// A PNG, JPEG, WebP or GIF of at most 256 KB, as Base64.
    data: String,
}

#[derive(Serialize, ToSchema)]
pub struct Picture {
    /// Counts up with each new picture. Null without one.
    picture: Option<i32>,
}

/// By its first bytes, since the browser of others shows it as what this says.
fn kind_of(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

fn read(input: &NewPicture) -> Result<(&'static str, Vec<u8>), ApiError> {
    let invalid = |detail| Err(ApiError::invalid("data", detail));
    if input.data.len() > MAX_BYTES * 4 / 3 + 4 {
        return invalid("Use a picture of at most 256 KB.");
    }
    let Ok(data) = STANDARD.decode(&input.data) else {
        return invalid("This is not Base64.");
    };
    match kind_of(&data) {
        Some(kind) if data.len() <= MAX_BYTES => Ok((kind, data)),
        Some(_) => invalid("Use a picture of at most 256 KB."),
        None => invalid("Use a PNG, JPEG, WebP or GIF."),
    }
}

/// Whose picture it is.
#[derive(Clone, Copy)]
enum Owner {
    User(i64),
    Organization(Uuid),
    Project(i64),
}

impl Owner {
    /// One of the three is set.
    fn ids(self) -> (Option<i64>, Option<Uuid>, Option<i64>) {
        match self {
            Self::User(id) => (Some(id), None, None),
            Self::Organization(id) => (None, Some(id), None),
            Self::Project(id) => (None, None, Some(id)),
        }
    }
}

/// `new` of `None` removes it.
async fn store(
    db: &mut PgConnection,
    owner: Owner,
    new: Option<(&'static str, Vec<u8>)>,
) -> Result<Json<Picture>, ApiError> {
    let (user, organization, project) = owner.ids();
    let removed = sqlx::query(
        "DELETE FROM pictures WHERE user_id = $1 OR organization_id = $2 OR project_id = $3",
    )
    .bind(user)
    .bind(organization)
    .bind(project)
    .execute(&mut *db)
    .await?;
    let is_new = new.is_some();
    if !is_new && removed.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    if let Some((kind, data)) = new {
        sqlx::query(
            "INSERT INTO pictures (user_id, organization_id, project_id, content_type, data)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(user)
        .bind(organization)
        .bind(project)
        .bind(kind)
        .bind(data)
        .execute(&mut *db)
        .await?;
    }
    // From the time, so that one after a removal does not get the address of an older one.
    let query = match owner {
        Owner::User(_) => {
            "UPDATE users
             SET picture = CASE WHEN $1 THEN (extract(epoch FROM now()) - 1.7e9)::integer END
             WHERE id = $2 RETURNING picture"
        }
        Owner::Organization(_) => {
            "UPDATE organizations
             SET picture = CASE WHEN $1 THEN (extract(epoch FROM now()) - 1.7e9)::integer END
             WHERE id = $2 RETURNING picture"
        }
        Owner::Project(_) => {
            "UPDATE projects
             SET picture = CASE WHEN $1 THEN (extract(epoch FROM now()) - 1.7e9)::integer END
             WHERE id = $2 RETURNING picture"
        }
    };
    let query = sqlx::query_scalar(query).bind(is_new);
    let query = match owner {
        Owner::User(id) | Owner::Project(id) => query.bind(id),
        Owner::Organization(id) => query.bind(id),
    };
    let picture = query.fetch_one(db).await?;
    Ok(Json(Picture { picture }))
}

async fn show(db: impl sqlx::PgExecutor<'_>, owner: Owner) -> Result<Response, ApiError> {
    let (user, organization, project) = owner.ids();
    let found: Option<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT content_type, data FROM pictures
         WHERE user_id = $1 OR organization_id = $2 OR project_id = $3",
    )
    .bind(user)
    .bind(organization)
    .bind(project)
    .fetch_optional(db)
    .await?;
    let (kind, data) = found.ok_or(ApiError::NotFound)?;
    let headers = [
        (header::CONTENT_TYPE, kind),
        // The address changes with the picture.
        (header::CACHE_CONTROL, "private, max-age=86400".into()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'".into()),
    ];
    Ok((headers, data).into_response())
}

/// Of somebody who shares an organisation with the caller.
#[utoipa::path(get, path = "/api/users/{user}/picture/", operation_id = "getUserPicture",
    tag = "users", params(("user" = String, Path, description = "Uuid, or `@me`")),
    responses((status = 200, body = Vec<u8>, content_type = "image/*"),
        (status = "4XX", body = ErrorBody)))]
pub async fn get_user(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caller = accounts.caller(&headers, Scope::read("user")).await?;
    let uuid: Option<Uuid> = match id.as_str() {
        "@me" => None,
        id => Some(id.parse().map_err(|_| ApiError::NotFound)?),
    };
    let user: Option<i64> = sqlx::query_scalar(
        "SELECT u.id FROM users u
         WHERE CASE WHEN $2::uuid IS NULL THEN u.id = $1 ELSE u.uuid = $2 END
             AND (u.id = $1 OR EXISTS (
                 SELECT 1 FROM organization_members own
                 JOIN organization_members theirs USING (organization_id)
                 WHERE own.user_id = $1 AND theirs.user_id = u.id))",
    )
    .bind(caller.user_id)
    .bind(uuid)
    .fetch_optional(&accounts.pool)
    .await?;
    let user = user.ok_or(ApiError::NotFound)?;
    show(&accounts.pool, Owner::User(user)).await
}

/// The caller's own. Needs a session.
#[utoipa::path(put, path = "/api/users/{user}/picture/", operation_id = "putUserPicture",
    tag = "users", params(("user" = String, Path, description = "`@me`")),
    request_body = NewPicture,
    responses((status = 200, body = Picture), (status = "4XX", body = ErrorBody)))]
pub async fn put_user(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    Body(input): Body<NewPicture>,
) -> Result<Json<Picture>, ApiError> {
    let (mut caller, _) = super::me::session_of(&accounts, &headers, &id, true).await?;
    let new = read(&input)?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let stored = store(&mut own.db, Owner::User(caller.user_id), Some(new)).await?;
    own.db.commit().await?;
    Ok(stored)
}

/// The caller's own. Needs a session.
#[utoipa::path(delete, path = "/api/users/{user}/picture/", operation_id = "deleteUserPicture",
    tag = "users", params(("user" = String, Path, description = "`@me`")),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete_user(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let (mut caller, _) = super::me::session_of(&accounts, &headers, &id, true).await?;
    let mut own = accounts.change_own(&mut caller, None).await?;
    let _ = store(&mut own.db, Owner::User(caller.user_id), None).await?;
    own.db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/organizations/{organization}/picture/",
    operation_id = "getOrganizationPicture", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = Vec<u8>, content_type = "image/*"),
        (status = "4XX", body = ErrorBody)))]
pub async fn get_organization(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let scope = Scope::read("organization");
    let access = accounts.organization(&headers, &id, scope, Level::Member);
    let access = access.await?;
    show(&accounts.pool, Owner::Organization(access.id)).await
}

/// Needs an admin.
#[utoipa::path(put, path = "/api/organizations/{organization}/picture/",
    operation_id = "putOrganizationPicture", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    request_body = NewPicture,
    responses((status = 200, body = Picture), (status = "4XX", body = ErrorBody)))]
pub async fn put_organization(
    service: Service,
    ids: Ids<String>,
    headers: HeaderMap,
    Body(input): Body<NewPicture>,
) -> Result<Json<Picture>, ApiError> {
    change_organization(service, ids, headers, Some(input)).await
}

/// Needs an admin.
#[utoipa::path(delete, path = "/api/organizations/{organization}/picture/",
    operation_id = "deleteOrganizationPicture", tag = "organizations",
    params(("organization" = String, Path, description = "Id, or `@current`")),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete_organization(
    service: Service,
    ids: Ids<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let _ = change_organization(service, ids, headers, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_organization(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    input: Option<NewPicture>,
) -> Result<Json<Picture>, ApiError> {
    let scope = Scope::write("organization");
    let access = accounts.organization(&headers, &id, scope, Level::Admin);
    let access = access.await?;
    let new = input.as_ref().map(read).transpose()?;
    let (mut db, access) = accounts.change_organization(access, Hold::Changed).await?;
    let stored = store(&mut db, Owner::Organization(access.id), new).await?;
    let (id, kind) = (access.id, "Organization");
    let detail = json!({ "fields": ["logo"] });
    let user = access.caller.user_id;
    record_in_organization(&mut db, id, user, kind, id, "updated", detail).await?;
    db.commit().await?;
    Ok(stored)
}

#[utoipa::path(get, path = "/api/projects/{project}/picture/",
    operation_id = "getProjectPicture", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`")),
    responses((status = 200, body = Vec<u8>, content_type = "image/*"),
        (status = "4XX", body = ErrorBody)))]
pub async fn get_project(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let scope = Scope::read("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Member);
    let project = reach.await?.project_id;
    show(&accounts.pool, Owner::Project(project)).await
}

/// Needs an admin of the project.
#[utoipa::path(put, path = "/api/projects/{project}/picture/",
    operation_id = "putProjectPicture", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`")),
    request_body = NewPicture,
    responses((status = 200, body = Picture), (status = "4XX", body = ErrorBody)))]
pub async fn put_project(
    service: Service,
    ids: Ids<String>,
    headers: HeaderMap,
    Body(input): Body<NewPicture>,
) -> Result<Json<Picture>, ApiError> {
    change_project(service, ids, headers, Some(input)).await
}

/// Needs an admin of the project.
#[utoipa::path(delete, path = "/api/projects/{project}/picture/",
    operation_id = "deleteProjectPicture", tag = "projects",
    params(("project" = String, Path, description = "Id, or `@current`")),
    responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub async fn delete_project(
    service: Service,
    ids: Ids<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let _ = change_project(service, ids, headers, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_project(
    Service(accounts): Service,
    Ids(id): Ids<String>,
    headers: HeaderMap,
    input: Option<NewPicture>,
) -> Result<Json<Picture>, ApiError> {
    let scope = Scope::write("project");
    let reach = accounts.project_access(&headers, &id, scope, Level::Admin);
    let reach = reach.await?;
    let new = input.as_ref().map(read).transpose()?;
    let (mut db, reach) = accounts.change_project(reach, Hold::Changed).await?;
    let item = reach.project_id;
    let stored = store(&mut db, Owner::Project(item), new).await?;
    let detail = json!({ "fields": ["logo"] });
    let entry = reach.record(&mut db, None, "Project", item, "updated", detail);
    entry.await?;
    db.commit().await?;
    Ok(stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_are_taken() {
        let input = |bytes: &[u8]| NewPicture {
            data: STANDARD.encode(bytes),
        };
        assert_eq!(read(&input(b"\x89PNG\r\n\x1a\n1")).unwrap().0, "image/png");
        assert_eq!(read(&input(b"\xff\xd8\xff\xe0")).unwrap().0, "image/jpeg");
        assert_eq!(read(&input(b"RIFF1234WEBPx")).unwrap().0, "image/webp");
        for bad in [&b""[..], b"<svg xmlns=''/>", b"RIFF1234WAVE", b"\x89PNG"] {
            assert!(read(&input(bad)).is_err());
        }
        let mut large = b"GIF89a".to_vec();
        large.resize(MAX_BYTES + 1, 0);
        assert!(read(&input(&large)).is_err());
        assert!(read(&NewPicture { data: "§".into() }).is_err());
    }
}
