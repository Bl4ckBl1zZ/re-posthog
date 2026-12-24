//! What people say about their data: descriptions of events and properties, and notes
//! on charts. All of it is shared by the environments of a
//! project.

use app_core::context::Context;
use app_core::http::with_slash;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod annotations;
mod bulk;
mod drops;
mod events;
mod properties;
mod references;
mod stored;
#[cfg(test)]
mod tests;
mod values;
mod warnings;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(events::list, events::create),
        routes!(events::by_name),
        routes!(bulk::events),
        routes!(bulk::event_tags),
        routes!(references::list),
        routes!(events::read, events::update, events::delete),
        routes!(properties::list),
        routes!(bulk::properties),
        routes!(bulk::property_tags),
        routes!(properties::read, properties::update, properties::delete),
        routes!(values::events),
        routes!(stored::list),
        routes!(stored::read_one),
        routes!(values::persons),
        routes!(values::groups),
        routes!(warnings::list),
        routes!(drops::try_filter),
        routes!(annotations::list, annotations::create),
        routes!(annotations::read, annotations::update, annotations::delete),
    ] {
        router = with_slash(router, endpoints);
    }
    router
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
fn clean_tags(tags: Vec<String>) -> Result<Vec<String>, app_core::error::ApiError> {
    let tags = tags.iter().map(|tag| tag.trim().to_lowercase());
    let mut tags: Vec<_> = tags.filter(|tag| !tag.is_empty()).collect();
    tags.sort();
    tags.dedup();
    if tags.len() > 100 || tags.iter().any(|tag| tag.chars().count() > 255) {
        let detail = "Give at most 100 tags of at most 255 characters.";
        return Err(app_core::error::ApiError::invalid("tags", detail));
    }
    Ok(tags)
}

/// A list as JSON, or with commas.
fn names(text: Option<&str>) -> Option<Vec<String>> {
    let text = text.map(str::trim).filter(|text| !text.is_empty())?;
    let list = serde_json::from_str(text);
    Some(list.unwrap_or_else(|_| text.split(',').map(str::to_owned).collect()))
}
