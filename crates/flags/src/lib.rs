//! Feature flag evaluation and remote config.

mod across;
pub mod api;
mod bulk;
mod config;
mod dates;
mod early;
pub mod edit;
mod errors;
pub mod evaluate;
pub mod filters;
pub mod local;
pub mod matching;
pub mod model;
mod people;
mod properties;
pub mod record;
mod repeat;
pub mod request;
pub mod response;
mod schedule;
mod sdk;
pub mod store;
mod suppression;
pub mod surveys;
#[doc(hidden)]
pub mod turns;
mod versions;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

pub use api::{Input, Page, PageQuery, Params, QueryOf, with_slash};

/// Encrypted payloads are sealed with this.
const PAYLOAD_PURPOSE: &str = "flag_payload";

/// What Python calls false.
fn is_falsy(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(value) => !value,
        Value::Number(number) => number.as_f64() == Some(0.0),
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(items) => items.is_empty(),
    }
}

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    api::routes().merge(OpenApiRouter::from(sdk::routes()))
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![schedule::job()]
}

/// Background work, until `stop`.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}
