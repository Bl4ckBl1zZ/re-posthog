//! Alerts on insights, and subscriptions to insights and dashboards.
//!
//! A job looks once a minute for what is due. Checks and reports write their messages in
//! the same transaction as their own result, so each result has its messages once. See
//! `messages` for how they are sent without sending one twice.

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod alerts;
mod check;
mod deliver;
mod destinations;
mod detector;
mod evaluate;
mod messages;
mod moved;
mod notice;
mod recurrence;
mod report;
mod schedule;
mod shared;
mod subscriptions;
mod unsubscribe;

pub use messages::URL_PURPOSE;
pub use moved::{
    knows_detector, start_alerts, start_subscriptions, stop_alerts, stop_subscriptions,
};
pub use recurrence::{FREQUENCIES, WEEKDAYS};
pub use schedule::INTERVALS;
pub use unsubscribe::forget_address;

/// All HTTP endpoints of this module.
pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [
        routes!(alerts::list, alerts::create),
        routes!(alerts::simulate),
        routes!(alerts::get, alerts::update, alerts::delete),
        routes!(alerts::test_delivery),
        routes!(destinations::list, destinations::create),
        routes!(destinations::create_for_url),
        routes!(destinations::delete),
        routes!(subscriptions::list, subscriptions::create),
        routes!(subscriptions::get, subscriptions::update),
        routes!(subscriptions::test_delivery),
        routes!(subscriptions::deliveries),
    ] {
        router = shared::with_slash(router, endpoints);
    }
    router.route(
        "/unsubscribe",
        axum::routing::get(unsubscribe::ask).post(unsubscribe::confirm),
    )
}

/// Handlers for the background jobs of this module.
pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![
        Arc::new(check::FindDue),
        Arc::new(check::Check),
        Arc::new(deliver::FindDue),
        Arc::new(deliver::Deliver),
        Arc::new(messages::Send),
        Arc::new(messages::CleanUp),
    ]
}

/// Background work, until `stop`. All of it is in `jobs`.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}
