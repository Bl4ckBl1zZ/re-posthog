//! Error tracking: `$exception` events are grouped into issues.
//!
//! Ingestion calls [`Processor`] before it stores such events. Issues, rules and source
//! maps are in Postgres and the file store; how often something happened is counted in
//! ClickHouse.

mod api;
mod attempts;
mod fetch;
mod fingerprint;
mod jobs;
mod loader;
mod messages;
mod process;
mod reader;
mod releases;
mod rules;
mod spikes;
mod stack;
mod symbols;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use app_core::jobs::JobHandler;

pub use api::routes;
pub use process::{EVENT, Item, Outcome, Patience, Processor};
pub use reader::{COMMAND as READER, read_source_map};
pub use rules::left_out as rules_left_out;

/// Whether rules can use these filters.
pub fn knows_filter(filters: &serde_json::Value) -> bool {
    rules::Filter::read(filters, &mut Default::default()).is_ok()
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(jobs::Clean), Arc::new(spikes::Spikes)]
}
