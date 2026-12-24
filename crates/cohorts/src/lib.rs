//! Cohorts, which are groups of persons, and actions, which are names for events.
//! Both are shared by the environments of a project; the members of a cohort belong to
//! one environment.

use std::sync::Arc;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::http::with_slash;
use app_core::jobs::JobHandler;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod actions;
mod api;
mod calculate;
mod criteria;
pub mod health;
mod import;
mod plan;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(actions::list, actions::create),
        routes!(actions::read, actions::update, actions::delete),
        routes!(actions::preview),
        routes!(actions::duplicate),
        routes!(actions::references),
        routes!(api::list, api::create),
        routes!(api::read, api::update, api::delete),
        routes!(api::persons),
        routes!(api::used_in),
        routes!(api::history),
        routes!(api::recalculate),
        routes!(api::duplicate_as_static),
        routes!(api::add_persons),
        routes!(api::remove_person),
    ] {
        router = with_slash(router, endpoints);
    }
    router.layer(axum::extract::DefaultBodyLimit::max(
        import::MAX_BYTES + 1_000_000,
    ))
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![
        Arc::new(calculate::Calculate),
        Arc::new(calculate::Fill),
        Arc::new(calculate::Schedule),
    ]
}

/// Tells null from nothing.
#[expect(clippy::option_option, reason = "this is what they are for")]
fn present<'de, T, D>(from: D) -> Result<Option<Option<T>>, D::Error>
where
    T: serde::Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    serde::Deserialize::deserialize(from).map(Some)
}

/// Trimmed, in lower case, each once, as in PostHog.
fn clean_tags(tags: Vec<String>) -> Result<Vec<String>, ApiError> {
    let tags = tags.iter().map(|tag| tag.trim().to_lowercase());
    let mut tags: Vec<_> = tags.filter(|tag| !tag.is_empty()).collect();
    tags.sort();
    tags.dedup();
    if tags.len() > 100 || tags.iter().any(|tag| tag.chars().count() > 255) {
        let detail = "Give at most 100 tags of at most 255 characters.";
        return Err(ApiError::invalid("tags", detail));
    }
    Ok(tags)
}
