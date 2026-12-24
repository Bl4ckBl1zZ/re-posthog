//! Persons, groups and identity merges.

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

mod edit;
mod erase;
mod erase_recordings;
mod events;
mod expire;
mod fold;
mod http;
mod outbox;
mod results;
pub mod sessions;
mod store;
pub mod sync;
#[cfg(test)]
mod tests;
mod text;
mod work;

pub use events::EventsLock;
pub use events::are_changing;
pub use outbox::{Metrics, metrics};
pub use store::PgPersons;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    http::routes()
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![
        Arc::new(erase::DeletePersonEvents),
        Arc::new(erase_recordings::DeletePersonRecordings),
        Arc::new(erase::DeleteEvents),
        Arc::new(erase::Purge),
        Arc::new(expire::Expire),
        Arc::new(fold::Fold),
        Arc::new(sessions::KeepSessions),
        Arc::new(sessions::CheckSessions),
    ]
}

/// Background work, until `stop`.
pub async fn run(context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    outbox::run(&context, &stop).await;
    Ok(())
}
