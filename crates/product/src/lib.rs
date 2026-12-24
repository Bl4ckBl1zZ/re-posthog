//! What people build with queries: insights and dashboards, links to share them, the
//! search over everything, and the home page. The calculation itself is in `app-query`.

mod dashboards;
mod folders;
mod home;
mod http;
mod insights;
mod looks;
mod notices;
mod results;
mod search;
mod sharing;
mod sidebar;
mod tags;
mod templates;
mod tiles;
mod uploads;
mod variables;
mod versions;
mod web_presets;

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;

pub fn routes() -> OpenApiRouter<Context> {
    OpenApiRouter::new()
        .merge(insights::routes())
        .merge(versions::routes())
        .merge(dashboards::routes())
        .merge(looks::routes())
        .merge(templates::routes())
        .merge(uploads::routes())
        .merge(sharing::routes())
        .merge(variables::routes())
        .merge(search::routes())
        .merge(home::routes())
        .merge(sidebar::routes())
        .merge(tags::routes())
        .merge(folders::routes())
        .merge(notices::routes())
        .merge(web_presets::routes())
}

pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![
        Arc::new(results::CleanUp),
        Arc::new(notices::Look),
        Arc::new(notices::Send),
    ]
}

/// All work is in requests and jobs.
pub async fn run(_context: Context, stop: CancellationToken) -> anyhow::Result<()> {
    stop.cancelled().await;
    Ok(())
}
