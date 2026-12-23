//! Other addresses of the same endpoints, as PostHog has them:
//!
//! - `/api/environments/1/...` and `/api/projects/1/...` are the same, except for the
//!   project and the environment themselves.
//! - `@current` instead of an id is the team that the caller opened last.
//! - `/api/event/`, `/api/person/` and `/api/cohort/` belong to that team too.

use std::sync::Arc;

use app_core::auth::Authorizer;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::Uri;
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use tower::{Layer, ServiceExt};

use crate::web;

const WITHOUT_TEAM: [(&str, &str); 3] = [
    ("event", "events"),
    ("person", "persons"),
    ("cohort", "cohorts"),
];

/// What comes after the id if the endpoint itself knows `@current`. In some of them it
/// is another id: that of the project.
const KNOW_IT: [&str; 7] = [
    "",
    "activity_log",
    "environments",
    "llm_prompts",
    "members",
    "project_secret_api_keys",
    "reset_token",
];

fn with_path(uri: &Uri, path: &str) -> Option<Uri> {
    let mut parts = uri.clone().into_parts();
    let query = uri.query().map(|query| format!("?{query}"));
    let path = format!("{path}{}", query.unwrap_or_default());
    parts.path_and_query = Some(path.parse().ok()?);
    Uri::from_parts(parts).ok()
}

/// For requests that no address fits: the other one of the two.
pub(crate) fn others(modules: Router) -> Router {
    let modules = modules.fallback(web::serve);
    Router::new().fallback(move |mut request: Request| async move {
        if let Some(uri) = other(request.uri()) {
            *request.uri_mut() = uri;
        }
        modules.oneshot(request).await
    })
}

fn other(uri: &Uri) -> Option<Uri> {
    let path = uri.path().strip_prefix("/api/")?;
    let (kind, rest) = path.split_once('/')?;
    let kind = match kind {
        "environments" => "projects",
        "projects" => "environments",
        _ => return None,
    };
    let (_, own) = rest.split_once('/')?;
    (!own.is_empty())
        .then(|| with_path(uri, &format!("/api/{kind}/{rest}")))
        .flatten()
}

/// Before the addresses are compared, because `@current` fits where an id does.
pub(crate) fn with_own_team(router: Router, auth: Arc<dyn Authorizer>) -> Router {
    Router::new().fallback_service(from_fn_with_state(auth, name_team).layer(router))
}

async fn name_team(
    State(auth): State<Arc<dyn Authorizer>>,
    mut request: Request,
    next: Next,
) -> Response {
    if let Some((kind, rest)) = without_team(request.uri().path()) {
        let team = match auth.own_team(request.headers()).await {
            Ok(team) => team,
            Err(error) => return error.into_response(),
        };
        if let Some(uri) = with_path(request.uri(), &format!("/api/{kind}/{team}/{rest}")) {
            *request.uri_mut() = uri;
        }
    }
    next.run(request).await
}

/// What comes before and after the id that is missing.
fn without_team(path: &str) -> Option<(&'static str, String)> {
    let path = path.strip_prefix("/api/")?;
    let (first, rest) = path.split_once('/').unwrap_or((path, ""));
    if let Some((_, name)) = WITHOUT_TEAM.iter().find(|(old, _)| *old == first) {
        return Some(("projects", format!("{name}/{rest}")));
    }
    let kinds = ["projects", "environments"];
    let kind = kinds.into_iter().find(|kind| *kind == first)?;
    let (id, rest) = rest.split_once('/')?;
    let own = rest.split('/').next().unwrap_or_default();
    let is_current = ["@current", "%40current"].contains(&id) && !KNOW_IT.contains(&own);
    is_current.then(|| (kind, rest.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_other_address() {
        for (path, expected) in [
            (
                "/api/projects/1/query/?a=b",
                Some("/api/environments/1/query/?a=b"),
            ),
            (
                "/api/environments/1/persons/x/",
                Some("/api/projects/1/persons/x/"),
            ),
            ("/api/environments/1/", None),
            ("/api/environments/1", None),
            ("/api/organizations/1/x", None),
            ("/projects/1/x", None),
        ] {
            let uri = path.parse().ok().and_then(|uri| other(&uri));
            assert_eq!(
                uri.map(|uri| uri.to_string()).as_deref(),
                expected,
                "{path}"
            );
        }
        for (path, expected) in [
            ("/api/event/", Some(("projects", "events/"))),
            ("/api/event", Some(("projects", "events/"))),
            ("/api/person/5/", Some(("projects", "persons/5/"))),
            ("/api/events/", None),
            (
                "/api/projects/@current/persons/",
                Some(("projects", "persons/")),
            ),
            (
                "/api/environments/%40current/query/",
                Some(("environments", "query/")),
            ),
            ("/api/projects/@current/", None),
            ("/api/projects/@current/activity_log/", None),
            ("/api/projects/1/persons/", None),
        ] {
            let found = without_team(path);
            let found = found.as_ref().map(|(kind, rest)| (*kind, rest.as_str()));
            assert_eq!(found, expected, "{path}");
        }
    }
}
