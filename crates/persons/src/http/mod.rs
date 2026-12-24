//! The API, in PostHog's shapes.

use std::fmt::Display;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::persons::Properties;
use axum::Json;
use axum::extract::Query;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::routing::{get, patch, post};
use serde_json::value::RawValue;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod export;
mod groups;
mod order;
mod persons;
mod views;

/// PostHog's paths end in a slash. Both forms work, ours are documented.
pub(crate) fn routes() -> OpenApiRouter<Context> {
    let persons = "/api/projects/{team_id}/persons";
    let groups = "/api/projects/{team_id}/groups";
    OpenApiRouter::new()
        .routes(routes!(persons::list))
        .routes(routes!(persons::read, persons::update, persons::delete))
        .routes(routes!(export::export))
        .routes(routes!(persons::groups))
        .routes(routes!(persons::bulk_delete))
        .routes(routes!(persons::by_distinct_ids))
        .routes(routes!(persons::by_uuids))
        .routes(routes!(persons::deletions))
        .routes(routes!(persons::update_property))
        .routes(routes!(persons::delete_property))
        .routes(routes!(persons::split))
        .routes(routes!(persons::merge))
        .routes(routes!(persons::cohorts))
        .routes(routes!(views::list, views::create))
        .routes(routes!(views::update, views::delete))
        .routes(routes!(groups::list, groups::create))
        .routes(routes!(groups::find))
        .routes(routes!(groups::types))
        .routes(routes!(groups::rename_types))
        .routes(routes!(groups::update_property))
        .routes(routes!(groups::delete_property))
        .route(&format!("{persons}/"), get(persons::list))
        .route(
            &format!("{persons}/{{id}}/"),
            get(persons::read)
                .patch(persons::update)
                .delete(persons::delete),
        )
        .route(
            &format!("{persons}/bulk_delete/"),
            post(persons::bulk_delete),
        )
        .route(
            &format!("{persons}/batch_by_distinct_ids/"),
            post(persons::by_distinct_ids),
        )
        .route(
            &format!("{persons}/batch_by_uuids/"),
            post(persons::by_uuids),
        )
        .route(
            &format!("{persons}/deletion_status/"),
            get(persons::deletions),
        )
        .route(
            &format!("{persons}/{{id}}/update_property/"),
            post(persons::update_property),
        )
        .route(
            &format!("{persons}/{{id}}/delete_property/"),
            post(persons::delete_property),
        )
        .route(&format!("{persons}/{{id}}/split/"), post(persons::split))
        .route(&format!("{persons}/{{id}}/merge/"), post(persons::merge))
        .route(&format!("{persons}/{{id}}/cohorts/"), get(persons::cohorts))
        .route(&format!("{persons}/{{id}}/groups/"), get(persons::groups))
        .route(&format!("{persons}/export/"), get(export::export))
        .route(
            &format!("{groups}/update_property/"),
            post(groups::update_property),
        )
        .route(
            &format!("{groups}/delete_property/"),
            post(groups::delete_property),
        )
        .route(
            &format!("{groups}/"),
            get(groups::list).post(groups::create),
        )
        .route(&format!("{groups}/find/"), get(groups::find))
        .route(&format!("{groups}_types/"), get(groups::types))
        .route(
            &format!("{groups}_types/update_metadata/"),
            patch(groups::rename_types),
        )
        .route(
            "/api/projects/{team_id}/saved_views/",
            get(views::list).post(views::create),
        )
        .route(
            "/api/projects/{team_id}/saved_views/{id}/",
            patch(views::update).delete(views::delete),
        )
        .layer(axum::middleware::from_fn(app_core::http::weigh_json))
}

/// Of properties, as text. One person can have 640 KB.
const MAX_PAGE_BYTES: i64 = 8 * 1024 * 1024;

/// Properties as they are stored. Small values take about 90 times as much memory as their
/// text, so a page of them stays text.
type Stored = sqlx::types::Json<Box<RawValue>>;

/// Reads the properties of one person or group. Also gives the text for the answer, where they
/// are in the order of their names.
fn read_stored(stored: &RawValue) -> (Properties, Box<RawValue>) {
    let properties: Properties = match serde_json::from_str(stored.get()) {
        Ok(properties) => properties,
        // Such as a number that is too large. The answer has it as it is.
        Err(_) => return (Properties::new(), stored.to_owned()),
    };
    let text = serde_json::value::to_raw_value(&properties);
    (properties, text.unwrap_or_else(|_| stored.to_owned()))
}

fn team(id: &str) -> Result<TeamId, ApiError> {
    id.parse().map(TeamId).map_err(|_| ApiError::NotFound)
}

fn unreadable(error: impl Display) -> ApiError {
    ApiError::Invalid {
        code: "invalid_input",
        detail: error.to_string(),
        attr: None,
    }
}

fn body<T>(body: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    body.map(|Json(body)| body)
        .map_err(|error| unreadable(error.body_text()))
}

fn query<T>(query: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    query
        .map(|Query(query)| query)
        .map_err(|error| unreadable(error.body_text()))
}

/// `term` anywhere in the text, for `ILIKE`.
fn pattern(term: &str) -> String {
    let term = term
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{term}%")
}

/// Address of the next page: the same path and parameters with another cursor.
fn next(context: &Context, path: &str, params: &[(&str, Option<String>)]) -> String {
    let given = params
        .iter()
        .filter_map(|(name, value)| Some((name, value.as_ref()?)));
    let query: Vec<_> = given
        .map(|(name, value)| format!("{name}={}", escape(value)))
        .collect();
    format!("{}{path}?{}", context.config.public_url, query.join("&"))
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte.into());
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// A search can read many rows if few match. It must not hold up everything else. The
/// best way to search depends on the term, so each one gets its own plan.
macro_rules! begin_search {
    ($most:literal $(, $setting:literal)*) => {
        concat!(
            "BEGIN READ ONLY; SET LOCAL plan_cache_mode = force_custom_plan; ",
            $("SET LOCAL ", $setting, "; ",)*
            "SET LOCAL statement_timeout = '",
            $most,
            "'"
        )
    };
}
use begin_search;

fn is_too_slow(error: &sqlx::Error) -> bool {
    matches!(error, sqlx::Error::Database(cause) if cause.code().as_deref() == Some("57014"))
}

fn too_slow(error: sqlx::Error) -> ApiError {
    if is_too_slow(&error) {
        return ApiError::Unavailable("The search took too long. Try an exact value.".into());
    }
    error.into()
}
