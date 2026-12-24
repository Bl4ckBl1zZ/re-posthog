//! Pictures for text tiles. They are kept with the project, so that a dashboard does not make
//! browsers ask other servers for them.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use axum::Json;
use axum::extract::{DefaultBodyLimit, FromRequest, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::http::{Body, Params, access, add};

const WRITE: Scope = Scope::write("dashboard");
/// As in PostHog.
const LARGEST: usize = 4 << 20;
/// Of one project, with those that came along from PostHog. Nothing removes a picture before
/// its project goes, so without this one key could fill the disk.
const MOST: i64 = 1000;
/// Strangers can ask for pictures of public dashboards, and each is read as a whole.
static READERS: Semaphore = Semaphore::const_new(8);

pub fn routes() -> OpenApiRouter<Context> {
    // The text of a file takes a third more than the file.
    let limit = DefaultBodyLimit::max(LARGEST / 3 * 4 + 100_000);
    add(OpenApiRouter::new(), routes!(upload))
        .layer(limit)
        .route("/uploaded_media/{id}", get(show))
}

/// What the first bytes say. SVG can have scripts, so it is none of these.
fn kind_of(data: &[u8]) -> Option<&'static str> {
    match data {
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

/// Keeps a picture: `data` in base64 and `name`. Everybody who knows the address in the answer
/// can see it, as on public dashboards.
#[utoipa::path(post, path = "/api/projects/{team_id}/uploaded_media/",
    operation_id = "uploadMedia", tag = "dashboards", params(("team_id" = i64, Path)),
    request_body = Object,
    responses((status = 201, body = Object), (status = 400, body = ErrorBody)))]
async fn upload(
    State(context): State<Context>,
    Params(team): Params<i64>,
    headers: HeaderMap,
    request: Request,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    // Before the body, which is large: strangers do not get to send one.
    let access = access(&context, &headers, team, WRITE).await?;
    let body = Body::from_request(request, &context).await?;
    let invalid = |detail: &str| ApiError::invalid("data", detail);
    let name = body.text("name", 400)?.unwrap_or_default();
    let data = body.0.get("data").and_then(Value::as_str);
    let data = data.ok_or_else(|| invalid("This field is required."))?;
    let data = STANDARD
        .decode(data)
        .map_err(|_| invalid("This is not base64."))?;
    if data.len() > LARGEST {
        return Err(invalid("A picture can have 4 MB."));
    }
    let kind =
        kind_of(&data).ok_or_else(|| invalid("Only PNG, JPEG, GIF and WebP pictures work."))?;
    let id = Uuid::new_v4();
    let location = format!("media/{}/{id}", access.owner);
    // The row comes first, so that there is no file that nothing knows of. Requests at the same
    // moment can go past the limit by their own number, which does no harm.
    let kept = sqlx::query(
        "INSERT INTO uploaded_media (id, team_id, file_name, content_type, location, created_by)
         SELECT $1::uuid, $2::bigint, $3::text, $4::text, $5::text, $6::bigint
         WHERE (SELECT count(*) FROM uploaded_media WHERE team_id = $2::bigint) < $7::bigint",
    )
    .bind(id)
    .bind(access.owner)
    .bind(&name)
    .bind(kind)
    .bind(&location)
    .bind(access.user)
    .bind(MOST)
    .execute(&context.postgres)
    .await?;
    if kept.rows_affected() == 0 {
        let detail = format!("This project has {MOST} pictures, and cannot have more.");
        return Err(invalid(&detail));
    }
    if let Err(error) = context.blobs.put(&location, Bytes::from(data)).await {
        tracing::error!(%error, "cannot store a picture");
        sqlx::query("DELETE FROM uploaded_media WHERE id = $1")
            .bind(id)
            .execute(&context.postgres)
            .await?;
        let detail = "The picture could not be stored. Try again in a moment.";
        return Err(ApiError::Unavailable(detail.into()));
    }
    let answer = json!({"id": id, "name": name, "content_type": kind,
        "image_location": format!("/uploaded_media/{id}")});
    Ok((StatusCode::CREATED, Json(answer)))
}

/// Also those that came along from PostHog, which has them under the same address. It asks for
/// no account, as public dashboards show them: the random id is what one has to know, and
/// nothing lists the ids.
async fn show(
    State(context): State<Context>,
    Params(id): Params<Uuid>,
) -> Result<Response, ApiError> {
    let _reader = READERS.acquire().await;
    let location: Option<String> =
        sqlx::query_scalar("SELECT location FROM uploaded_media WHERE id = $1")
            .bind(id)
            .fetch_optional(&context.postgres)
            .await?;
    let location = location.ok_or(ApiError::NotFound)?;
    let size = context.blobs.size(&location).await;
    let size = size.map_err(|_| ApiError::NotFound)?;
    // What came along can be larger than what is accepted here.
    if size > 16 << 20 {
        return Err(ApiError::NotFound);
    }
    let data = context.blobs.get(&location, 0..size).await;
    let data = data.map_err(|_| ApiError::NotFound)?;
    // Only what is a picture for sure: the address is one of this site.
    let kind = kind_of(&data).ok_or(ApiError::NotFound)?;
    let mut response = data.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    // The server says this for every answer. Here it must hold whatever is around it.
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures() {
        assert_eq!(kind_of(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(kind_of(b"GIF89a"), Some("image/gif"));
        assert_eq!(kind_of(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(kind_of(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        let others = [
            &b""[..],
            b"<svg onload=alert(1)>",
            b"<!doctype html>",
            b"RIFF\0\0\0\0WAVE",
            b"%PDF",
        ];
        for other in others {
            assert_eq!(kind_of(other), None);
        }
    }
}
