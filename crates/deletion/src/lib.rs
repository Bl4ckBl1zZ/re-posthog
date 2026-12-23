//! Deletes an organisation, a project or an environment with all its data.
//!
//! 1. [`request`] marks it. Everything else takes it for gone at once: nobody can open or
//!    ask for anything of it, and no job works for it.
//! 2. For a day an instance admin can cancel it. So what is accepted is still stored.
//! 3. The job deletes the rows of accounts, waits until nothing is on its way any more,
//!    and then deletes everything that has the id of one of its teams, in both databases
//!    and in the store for files.
//! 4. It counts what is left, and is done only if that is nothing.
//!
//! Every step can be repeated, so the job goes on after a stop or an error. New tables
//! need nothing here as long as they have a column `team_id` or `project_id`, or go with
//! the rows of accounts. A test finds those that do neither.

use std::sync::Arc;

use app_core::context::Context;
use app_core::jobs::JobHandler;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod erase;
mod http;
mod request;
#[cfg(test)]
mod tests;

pub use request::{Deletion, State, What, request};

pub fn routes() -> OpenApiRouter<Context> {
    let mut router = OpenApiRouter::new();
    for endpoints in [routes!(http::list), routes!(http::cancel)] {
        router = app_core::http::with_slash(router, endpoints);
    }
    router
}

pub fn jobs() -> Vec<Arc<dyn JobHandler>> {
    vec![Arc::new(erase::DeleteDue)]
}
