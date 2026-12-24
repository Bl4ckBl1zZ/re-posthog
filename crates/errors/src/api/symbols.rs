//! Uploading source maps, as `posthog-cli sourcemap upload` does: it asks which are
//! needed, sends each file to an address that it is given, and says when it is done.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use app_core::blob::BlobError;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::TeamId;
use axum::Json;
use axum::extract::{DefaultBodyLimit, FromRequest as _, Multipart, Path, Query, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use axum::routing::get as get_method;
use bytes::{Bytes, BytesMut};
use chrono::{DateTime, Utc};
use futures::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use tokio::sync::Semaphore;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use uuid::Uuid;

use super::issues::Success;
use super::{Body, ErrorItemIds, READ, WRITE, check_text, page, read_body, record};
use crate::symbols::new_key;

const SCOPE: &str = "ErrorTrackingSymbolSet";
/// As in PostHog.
const MAX_FILE: usize = 100 << 20;
const MAX_SETS: usize = 1000;
/// Memory for uploads that arrive at the same time, in kilobytes. One always fits.
const ROOM: usize = 128 << 10;
static UPLOADS: Semaphore = Semaphore::const_new(ROOM);
/// For one upload.
const UPLOAD_TIME: Duration = Duration::from_secs(5 * 60);
/// How long an address for a file works, in seconds.
const ADDRESS_TIME: i64 = 60 * 60;
const PURPOSE: &str = "symbol_set_file";

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct SymbolSet {
    id: Uuid,
    /// Chunk id, or address of the script.
    #[sqlx(rename = "ref")]
    #[serde(rename = "ref")]
    name: String,
    created_at: DateTime<Utc>,
    last_used: DateTime<Utc>,
    has_uploaded_file: bool,
    failure_reason: Option<String>,
    release_version: Option<String>,
    release_project: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SymbolSetList {
    count: i64,
    results: Vec<SymbolSet>,
}

const SELECT: &str = "SELECT s.id, s.ref, s.created_at, s.last_used, \
    s.content_hash IS NOT NULL AS has_uploaded_file, s.failure_reason, \
    r.version AS release_version, r.project AS release_project \
    FROM error_symbol_sets s LEFT JOIN error_releases r ON r.id = s.release_id \
    WHERE s.team_id = $1";

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct Filters {
    /// Exactly this one.
    #[serde(rename = "ref")]
    name: Option<String>,
    search: Option<String>,
    /// `valid`, `invalid` or `all`
    status: Option<String>,
    /// `created_at` or `last_used`, with `-` for the newest first. `-created_at` if it is missing.
    order_by: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

/// Lists source maps. `search` also finds the version, project and commit of their release.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/symbol_sets",
    operation_id = "listErrorSymbolSets", tag = "error_tracking",
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = SymbolSetList), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    Query(filters): Query<Filters>,
    headers: HeaderMap,
) -> Result<Json<SymbolSetList>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let (limit, offset) = page(filters.limit, filters.offset);
    let is_ready = match filters.status.as_deref() {
        Some("valid") => Some(true),
        Some("invalid") => Some(false),
        _ => None,
    };
    for text in [&filters.name, &filters.search] {
        check_text("search", text.as_deref().unwrap_or_default(), 2000)?;
    }
    let search = filters.search.unwrap_or_default().to_lowercase();
    let found = format!(
        "{SELECT} AND ($2::text IS NULL OR s.ref = $2) \
         AND ($3::boolean IS NULL OR (s.content_hash IS NOT NULL) = $3) \
         AND ($4 = '' OR strpos(lower(concat_ws(' ', s.ref, r.version, r.project, \
             r.metadata->'git'->>'commit_id')), $4) > 0)"
    );
    let order = match filters.order_by.as_deref() {
        None | Some("-created_at") => "s.created_at DESC",
        Some("created_at") => "s.created_at",
        Some("-last_used") => "s.last_used DESC",
        Some("last_used") => "s.last_used",
        Some(_) => {
            let detail = "Use `created_at` or `last_used`, with `-` for the newest first.";
            return Err(ApiError::invalid("order_by", detail));
        }
    };
    let count = sqlx::AssertSqlSafe(format!("SELECT count(*) FROM ({found}) AS found"));
    let count = sqlx::query_scalar(count)
        .bind(team)
        .bind(&filters.name)
        .bind(is_ready)
        .bind(&search)
        .fetch_one(&context.postgres)
        .await?;
    let sql = format!("{found} ORDER BY {order}, s.id LIMIT $5 OFFSET $6");
    let results = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(team)
        .bind(&filters.name)
        .bind(is_ready)
        .bind(&search)
        .bind(limit)
        .bind(offset)
        .fetch_all(&context.postgres)
        .await?;
    Ok(Json(SymbolSetList { count, results }))
}

/// Shows a source map.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/symbol_sets/{id}",
    operation_id = "getErrorSymbolSet", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = SymbolSet), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<SymbolSet>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let set = sqlx::query_as(sqlx::AssertSqlSafe(format!("{SELECT} AND s.id = $2")));
    let set = set.bind(team).bind(id).fetch_one(&context.postgres).await?;
    Ok(Json(set))
}

/// Deletes a source map. Stored events keep what it gave them.
#[utoipa::path(delete, path = "/api/projects/{team_id}/error_tracking/symbol_sets/{id}",
    operation_id = "deleteErrorSymbolSet", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 204), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let mut transaction = context.postgres.begin().await?;
    // The daily job removes the file.
    let done = sqlx::query("DELETE FROM error_symbol_sets WHERE team_id = $1 AND id = $2")
        .bind(access.team.id)
        .bind(id)
        .execute(&mut *transaction)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    let item = (SCOPE, &*id.to_string());
    record(&mut transaction, &access, item, "deleted", json!({})).await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes several source maps. Stored events keep what they gave them.
#[utoipa::path(post, path = "/api/projects/{team_id}/error_tracking/symbol_sets/bulk_delete",
    operation_id = "bulkDeleteErrorSymbolSets", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = ErrorItemIds,
    responses((status = 200, body = Success), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn delete_many(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<ErrorItemIds>,
) -> Result<Json<Success>, ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let ids = ErrorItemIds::read(body)?;
    let mut transaction = context.postgres.begin().await?;
    // The daily job removes the files.
    let deleted: Vec<Uuid> = sqlx::query_scalar(
        "DELETE FROM error_symbol_sets WHERE team_id = $1 AND id = ANY($2) RETURNING id",
    )
    .bind(access.team.id)
    .bind(ids)
    .fetch_all(&mut *transaction)
    .await?;
    for id in deleted {
        let item = (SCOPE, &*id.to_string());
        record(&mut transaction, &access, item, "deleted", json!({})).await?;
    }
    transaction.commit().await?;
    Ok(Json(Success { success: true }))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Upload {
    chunk_id: String,
    release_id: Option<String>,
    content_hash: Option<String>,
    content_length: Option<u64>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Uploads {
    #[serde(default)]
    symbol_sets: Vec<Upload>,
    /// Replaces files whose content changed.
    #[serde(default)]
    force: bool,
    /// Keeps files whose content changed.
    #[serde(default)]
    skip_on_conflict: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Needed {
    chunk_ids_to_upload: Vec<String>,
}

fn refused(code: &'static str, detail: String) -> ApiError {
    ApiError::Invalid {
        code,
        detail,
        attr: None,
    }
}

#[derive(sqlx::FromRow)]
struct Existing {
    id: Uuid,
    #[sqlx(rename = "ref")]
    name: String,
    release_id: Option<Uuid>,
    file_key: Option<String>,
    content_hash: Option<String>,
    is_fetched: bool,
}

/// What an upload needs.
struct Step {
    /// The set gets this release.
    release: Option<Uuid>,
    needs_file: bool,
}

impl Uploads {
    async fn check(&self, context: &Context, team: TeamId) -> Result<(), ApiError> {
        if self.force && self.skip_on_conflict {
            let detail = "Use either force or skip_on_conflict, not both.";
            return Err(refused("invalid_conflict_handling", detail.into()));
        }
        if self.symbol_sets.len() > MAX_SETS {
            let detail = format!("At most {MAX_SETS} symbol sets.");
            return Err(ApiError::invalid("symbol_sets", detail));
        }
        let mut names = HashSet::new();
        let mut releases = HashSet::new();
        for upload in &self.symbol_sets {
            check_text("chunk_id", &upload.chunk_id, 2000)?;
            let hash = upload.content_hash.as_deref().unwrap_or_default();
            check_text("content_hash", hash, 200)?;
            if upload.chunk_id.is_empty() || !names.insert(&upload.chunk_id) {
                let detail = format!("The chunk id `{}` is empty or repeated.", upload.chunk_id);
                return Err(refused("invalid_chunk_ids", detail));
            }
            if upload
                .content_length
                .is_some_and(|size| size > MAX_FILE as u64)
            {
                let detail = format!("Chunk {} is larger than 100 MB.", upload.chunk_id);
                return Err(refused("file_too_large", detail));
            }
            releases.extend(upload.release()?);
        }
        let releases: Vec<Uuid> = releases.into_iter().collect();
        let known: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM error_releases WHERE team_id = $1 AND id = ANY($2)",
        )
        .bind(team)
        .bind(&releases)
        .fetch_one(&context.postgres)
        .await?;
        if known != releases.len() as i64 {
            return Err(refused("invalid_release_id", "Unknown release.".into()));
        }
        Ok(())
    }

    fn step(&self, upload: &Upload, old: &Existing) -> Result<Step, ApiError> {
        let name = &old.name;
        let release = match (upload.release()?, old.release_id) {
            (Some(new), None) => Some(new),
            (Some(new), Some(old)) if new != old => {
                let detail = format!("Symbol set {name} already has a release ID.");
                return Err(refused("release_id_mismatch", detail));
            }
            _ => None,
        };
        let needs_file = match (&old.content_hash, &upload.content_hash) {
            // An upload counts more than what came from the web.
            _ if old.is_fetched => true,
            (None, _) => true,
            (Some(_), None) => {
                let detail = format!("Symbol set {name} has a file. Send a content_hash.");
                return Err(refused("content_hash_required", detail));
            }
            (Some(old), Some(new)) if old == new => false,
            _ if self.force => true,
            _ if self.skip_on_conflict => false,
            _ => {
                let detail = format!("Symbol set {name} already exists with different content.");
                return Err(refused("content_hash_mismatch", detail));
            }
        };
        Ok(Step {
            release,
            needs_file,
        })
    }
}

impl Upload {
    fn release(&self) -> Result<Option<Uuid>, ApiError> {
        let wrong = |_| refused("invalid_release_id", "The release ID is not valid.".into());
        let release = self.release_id.as_deref().filter(|id| !id.is_empty());
        release.map(str::parse).transpose().map_err(wrong)
    }
}

async fn existing(
    db: &mut PgConnection,
    team: TeamId,
    names: &[&str],
) -> sqlx::Result<HashMap<String, Existing>> {
    // Always in the same order, since several uploads can run at the same time.
    let rows: Vec<Existing> = sqlx::query_as(
        "SELECT id, ref, release_id, file_key, content_hash, is_fetched FROM error_symbol_sets \
         WHERE team_id = $1 AND ref = ANY($2) ORDER BY ref FOR UPDATE",
    )
    .bind(team)
    .bind(names)
    .fetch_all(db)
    .await?;
    let rows = rows.into_iter().map(|row| (row.name.clone(), row));
    Ok(rows.collect())
}

/// Tells which files are not there yet.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/error_tracking/symbol_sets/bulk_check_upload",
    operation_id = "checkErrorSymbolSets", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = Uploads,
    responses((status = 200, body = Needed), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn check(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<Uploads>,
) -> Result<Json<Needed>, ApiError> {
    let team = context.auth.team(&headers, team, WRITE).await?.team.id;
    let uploads = read_body(body)?;
    uploads.check(&context, team).await?;
    let names: Vec<&str> = uploads
        .symbol_sets
        .iter()
        .map(|set| &*set.chunk_id)
        .collect();
    let mut transaction = context.postgres.begin().await?;
    let existing = existing(&mut transaction, team, &names).await?;
    let mut needed = vec![];
    for upload in &uploads.symbol_sets {
        let step = match existing.get(&upload.chunk_id) {
            Some(old) => uploads.step(upload, old)?,
            None => Step {
                release: None,
                needs_file: true,
            },
        };
        if step.needs_file || step.release.is_some() {
            needed.push(upload.chunk_id.clone());
        }
    }
    transaction.commit().await?;
    Ok(Json(Needed {
        chunk_ids_to_upload: needed,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FormUpload {
    url: String,
    fields: HashMap<String, String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Started {
    symbol_set_id: Uuid,
    /// For older versions of `posthog-cli`: a form with the part `file`.
    presigned_url: FormUpload,
    /// Takes the file as the body.
    presigned_put_url: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StartedUploads {
    /// By chunk id. What is there already is missing.
    id_map: HashMap<String, Started>,
}

/// Gives the addresses for the files.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/error_tracking/symbol_sets/bulk_start_upload",
    operation_id = "startErrorSymbolSets", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = Uploads,
    responses((status = 201, body = StartedUploads), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn start(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<Uploads>,
) -> Result<(StatusCode, Json<StartedUploads>), ApiError> {
    let team = context.auth.team(&headers, team, WRITE).await?.team.id;
    let uploads = read_body(body)?;
    uploads.check(&context, team).await?;
    let mut names: Vec<&str> = uploads
        .symbol_sets
        .iter()
        .map(|set| &*set.chunk_id)
        .collect();
    names.sort_unstable();
    let mut transaction = context.postgres.begin().await?;
    sqlx::query(
        "INSERT INTO error_symbol_sets (team_id, ref) SELECT $1, unnest($2::text[]) \
         ON CONFLICT DO NOTHING",
    )
    .bind(team)
    .bind(&names)
    .execute(&mut *transaction)
    .await?;
    let existing = existing(&mut transaction, team, &names).await?;
    let mut id_map = HashMap::new();
    for upload in &uploads.symbol_sets {
        let old = existing.get(&upload.chunk_id).ok_or(ApiError::NotFound)?;
        let step = uploads.step(upload, old)?;
        if step.needs_file {
            // An upload that was started again goes to the same place.
            let key = match (&old.file_key, &old.content_hash) {
                (Some(key), None) => key.clone(),
                _ => new_key(),
            };
            sqlx::query(
                "UPDATE error_symbol_sets SET file_key = $2, content_hash = NULL, size = 0, \
                     failure_reason = NULL, is_fetched = false, updated_at = now() WHERE id = $1",
            )
            .bind(old.id)
            .bind(&key)
            .execute(&mut *transaction)
            .await?;
            let address = address(&context, team, &key, Method::PUT)?;
            let started = Started {
                symbol_set_id: old.id,
                presigned_url: FormUpload {
                    url: address.clone(),
                    fields: HashMap::new(),
                },
                presigned_put_url: address,
            };
            id_map.insert(upload.chunk_id.clone(), started);
        }
        if let Some(release) = step.release {
            sqlx::query("UPDATE error_symbol_sets SET release_id = $2 WHERE id = $1")
                .bind(old.id)
                .bind(release)
                .execute(&mut *transaction)
                .await?;
        }
    }
    sqlx::query(
        "UPDATE error_symbol_sets SET last_used = now() WHERE team_id = $1 AND ref = ANY($2)",
    )
    .bind(team)
    .bind(&names)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(StartedUploads { id_map })))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct Finished {
    /// By the id of the symbol set.
    content_hashes: HashMap<Uuid, String>,
}

/// Uses the files that have arrived.
#[utoipa::path(post,
    path = "/api/projects/{team_id}/error_tracking/symbol_sets/bulk_finish_upload",
    operation_id = "finishErrorSymbolSets", tag = "error_tracking",
    params(("team_id" = i64, Path)), request_body = Finished,
    responses((status = 201, body = Success), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub async fn finish(
    State(context): State<Context>,
    Path(team): Path<TeamId>,
    headers: HeaderMap,
    body: Body<Finished>,
) -> Result<(StatusCode, Json<Success>), ApiError> {
    let access = context.auth.team(&headers, team, WRITE).await?;
    let team = access.team.id;
    let hashes = read_body(body)?.content_hashes;
    if hashes.len() > MAX_SETS {
        let detail = format!("At most {MAX_SETS} symbol sets.");
        return Err(ApiError::invalid("content_hashes", detail));
    }
    let ids: Vec<Uuid> = hashes.keys().copied().collect();
    let mut transaction = context.postgres.begin().await?;
    let sets: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT id, size FROM error_symbol_sets WHERE team_id = $1 AND id = ANY($2) \
         ORDER BY ref FOR UPDATE",
    )
    .bind(team)
    .bind(&ids)
    .fetch_all(&mut *transaction)
    .await?;
    if sets.len() != ids.len() {
        return Err(refused(
            "symbol_set_not_found",
            "Unknown symbol set.".into(),
        ));
    }
    for (id, size) in sets {
        if size == 0 {
            let detail = "No file has been uploaded for the symbol set.";
            return Err(refused("file_not_found", detail.into()));
        }
        let hash = &hashes[&id];
        check_text("content_hashes", hash, 200)?;
        sqlx::query(
            "UPDATE error_symbol_sets SET content_hash = $2, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(hash)
        .execute(&mut *transaction)
        .await?;
    }
    if !ids.is_empty() {
        let detail = json!({ "count": ids.len() });
        record(&mut transaction, &access, (SCOPE, ""), "uploaded", detail).await?;
    }
    transaction.commit().await?;
    Ok((StatusCode::CREATED, Json(Success { success: true })))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Download {
    /// Works for an hour.
    url: String,
}

/// Gives an address for loading the file.
#[utoipa::path(get, path = "/api/projects/{team_id}/error_tracking/symbol_sets/{id}/download",
    operation_id = "downloadErrorSymbolSet", tag = "error_tracking",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    responses((status = 200, body = Download), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn download(
    State(context): State<Context>,
    Path((team, id)): Path<(TeamId, Uuid)>,
    headers: HeaderMap,
) -> Result<Json<Download>, ApiError> {
    let team = context.auth.team(&headers, team, READ).await?.team.id;
    let key: String = sqlx::query_scalar(
        "SELECT file_key FROM error_symbol_sets \
         WHERE team_id = $1 AND id = $2 AND content_hash IS NOT NULL",
    )
    .bind(team)
    .bind(id)
    .fetch_one(&context.postgres)
    .await?;
    let url = address(&context, team, &key, Method::GET)?;
    Ok(Json(Download { url }))
}

/// What an address allows. Sealed, so that only this server can make one.
#[derive(Serialize, Deserialize)]
struct Pass {
    team: TeamId,
    key: String,
    is_upload: bool,
    until: i64,
}

fn address(context: &Context, team: TeamId, key: &str, method: Method) -> Result<String, ApiError> {
    let pass = Pass {
        team,
        key: key.to_owned(),
        is_upload: method != Method::GET,
        until: Utc::now().timestamp() + ADDRESS_TIME,
    };
    let pass = serde_json::to_string(&pass).map_err(ApiError::internal)?;
    let pass = context.secrets.seal_text(PURPOSE, &pass);
    let url = &context.config.public_url;
    let query = reqwest::Url::parse_with_params(
        &format!("{url}/api/error_tracking/symbol_set_file"),
        [("pass", pass)],
    );
    Ok(query.map_err(ApiError::internal)?.into())
}

/// The files themselves. The address is the permission.
pub fn files() -> OpenApiRouter<Context> {
    let method = get_method(send_file).put(receive_file).post(receive_file);
    let method = method.layer(DefaultBodyLimit::disable());
    let sets = "/api/projects/{team_id}/error_tracking/symbol_sets";
    OpenApiRouter::new()
        .route("/api/error_tracking/symbol_set_file", method)
        // As `posthog-cli` writes them.
        .route(&format!("{sets}/"), get_method(list))
        .route(&format!("{sets}/{{id}}/download/"), get_method(download))
}

#[derive(Deserialize)]
struct PassQuery {
    pass: String,
}

fn open(context: &Context, pass: &str, is_upload: bool) -> Result<Pass, ApiError> {
    let pass = context.secrets.open_text(PURPOSE, pass).ok();
    let pass: Option<Pass> = pass.and_then(|pass| serde_json::from_str(&pass).ok());
    let is_valid = |pass: &Pass| pass.is_upload == is_upload && pass.until > Utc::now().timestamp();
    pass.filter(is_valid).ok_or(ApiError::Forbidden)
}

async fn send_file(
    State(context): State<Context>,
    Query(query): Query<PassQuery>,
) -> Result<Response, ApiError> {
    let pass = open(&context, &query.pass, false)?;
    let size: i64 = sqlx::query_scalar(
        "SELECT size FROM error_symbol_sets WHERE team_id = $1 AND file_key = $2",
    )
    .bind(pass.team)
    .bind(&pass.key)
    .fetch_one(&context.postgres)
    .await?;
    let _room = room(size as usize).await?;
    let data = context.blobs.get(&pass.key, 0..size as u64).await;
    let data = data.map_err(|error| match error {
        BlobError::NotFound => ApiError::NotFound,
        error => ApiError::internal(error),
    })?;
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream"),
        (header::CONTENT_DISPOSITION, "attachment"),
    ];
    Ok((headers, data).into_response())
}

async fn room(size: usize) -> Result<tokio::sync::SemaphorePermit<'static>, ApiError> {
    let kilobytes = (size / 1024 + 1).min(ROOM) as u32;
    let room = tokio::time::timeout(UPLOAD_TIME, UPLOADS.acquire_many(kilobytes)).await;
    let busy = || ApiError::Unavailable("Too many uploads at the same time.".into());
    room.ok().and_then(Result::ok).ok_or_else(busy)
}

async fn receive_file(
    State(context): State<Context>,
    Query(query): Query<PassQuery>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let pass = open(&context, &query.pass, true)?;
    let too_large = || refused("file_too_large", "The file is larger than 100 MB.".into());
    let size = request.headers().get(header::CONTENT_LENGTH);
    let size = size.and_then(|size| size.to_str().ok()?.parse().ok());
    let is_form = request.method() == Method::POST;
    // A form has some more around the file.
    if size.is_some_and(|size: usize| size > MAX_FILE + (1 << 20)) {
        return Err(too_large());
    }
    let _room = room(size.unwrap_or(MAX_FILE)).await?;
    let data = tokio::time::timeout(UPLOAD_TIME, receive(request, is_form)).await;
    let cut = |_| refused("upload_failed", "The upload took too long.".into());
    let data = data.map_err(cut)??.ok_or_else(too_large)?;
    if data.is_empty() {
        return Err(refused("file_not_found", "The file is empty.".into()));
    }
    let size = data.len() as i64;
    // The file of a key never changes after the end of its upload, which waits for this.
    let mut transaction = context.postgres.begin().await?;
    let open: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM error_symbol_sets \
         WHERE team_id = $1 AND file_key = $2 AND content_hash IS NULL FOR UPDATE",
    )
    .bind(pass.team)
    .bind(&pass.key)
    .fetch_optional(&mut *transaction)
    .await?;
    let open = open.ok_or_else(|| ApiError::Conflict("This upload is over.".into()))?;
    let stored = context.blobs.put(&pass.key, data).await;
    stored.map_err(|error| ApiError::Unavailable(error.to_string()))?;
    sqlx::query("UPDATE error_symbol_sets SET size = $2, updated_at = now() WHERE id = $1")
        .bind(open)
        .bind(size)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `None`: too large.
async fn receive(request: Request, is_form: bool) -> Result<Option<Bytes>, ApiError> {
    let broken = || refused("upload_failed", "The upload was cut off.".into());
    let mut data = BytesMut::new();
    let mut add = |part: Bytes| {
        data.extend_from_slice(&part);
        data.len() <= MAX_FILE
    };
    if is_form {
        let mut form = Multipart::from_request(request, &())
            .await
            .map_err(|_| refused("invalid_input", "This is not a form.".into()))?;
        while let Some(mut field) = form.next_field().await.map_err(|_| broken())? {
            if field.name() != Some("file") {
                continue;
            }
            while let Some(part) = field.chunk().await.map_err(|_| broken())? {
                if !add(part) {
                    return Ok(None);
                }
            }
        }
    } else {
        let mut parts = request.into_body().into_data_stream();
        while let Some(part) = parts.next().await {
            if !add(part.map_err(|_| broken())?) {
                return Ok(None);
            }
        }
    }
    Ok(Some(data.freeze()))
}
