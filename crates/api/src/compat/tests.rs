use super::*;

fn known(method: Method, path: &str) -> Option<Plan> {
    plan(&method, &Place::new(path)?)
}

#[test]
fn reads_places() {
    let place = Place::new("/api/environments/5/hog_functions/a/logs/").map(|place| place.rest);
    assert_eq!(place, Some(vec!["hog_functions", "a", "logs"]));
    for odd in [
        "/api/projects/5/",
        "/api/projects/5/cohorts/../users/",
        "/api/projects/5//cohorts",
        "/api/users/@me/",
        "/mcp",
    ] {
        assert_eq!(Place::new(odd), None, "{odd}");
    }
}

#[test]
fn leaves_what_it_does_not_know() {
    for (method, path) in [
        (Method::GET, "/api/projects/5/cohorts/"),
        (Method::DELETE, "/api/projects/5/mcp_tools/execute_sql/"),
        (Method::GET, "/api/organizations/5/mcp_tools/execute_sql/"),
        (Method::GET, "/api/projects/5/error_tracking/other_rules/"),
    ] {
        assert_eq!(known(method, path), None, "{path}");
    }
}

#[test]
fn finds_every_kind() {
    for (method, path) in [
        ("POST", "/api/environments/5/mcp_tools/execute_sql/"),
        ("POST", "/api/environments/5/mcp_tools/read_taxonomy/"),
        ("GET", "/api/projects/5/hog_functions/"),
        ("PATCH", "/api/projects/5/hog_functions/a/"),
        ("POST", "/api/projects/5/error_tracking/query/issues/"),
        (
            "PUT",
            "/api/environments/5/error_tracking/grouping_rules/a/",
        ),
        (
            "GET",
            "/api/projects/5/session_recording_playlists/a/recordings/",
        ),
        ("GET", "/api/projects/5/feature_flags/7/status/"),
        ("GET", "/api/organizations/@current/projects/5/"),
        ("POST", "/api/organizations/5/feature_flags/copy_flags/"),
        (
            "POST",
            "/api/organizations/5/feature_flags/copy_flags/dependency_requirements/",
        ),
        (
            "POST",
            "/api/organizations/5/feature_flags/delete_in_projects/",
        ),
        (
            "POST",
            "/api/projects/5/feature_flags/7/versions/2/restore/",
        ),
        ("GET", "/api/projects/5/logs/alerts/a/events/"),
        ("POST", "/api/projects/5/hog_functions/a/invocations/"),
        ("PATCH", "/api/projects/5/error_tracking/issues/a/tag/"),
        (
            "GET",
            "/api/projects/5/experiments/7/metrics_recalculation/latest/",
        ),
        ("POST", "/api/projects/5/insights/data_checks/"),
        ("GET", "/api/projects/5/file_system/most_viewed/"),
        ("GET", "/api/user_home_settings/@me/"),
        ("DELETE", "/api/reminders/5/"),
    ] {
        assert!(knows(method, path), "{method} {path}");
    }
}

#[test]
fn names_products_that_are_not_here() {
    let product = |path| Place::new(path).and_then(|place| place.product());
    assert!(product("/api/projects/5/notebooks/").is_some());
    assert!(product("/api/environments/5/mcp_tools/docs_search/").is_some());
    assert!(product("/api/projects/5/cohorts/").is_none());
}

/// Tools of `/mcp` whose address the description of the API does not have must have a
/// translation, or they answer with nothing but 404.
#[test]
fn every_tool_has_an_endpoint() {
    let doc = serde_json::to_value(crate::openapi()).unwrap_or_default();
    assert!(
        doc["paths"]
            .as_object()
            .is_some_and(|paths| paths.len() > 100)
    );
    let missing: Vec<_> = app_ai::mcp::without_description(&doc)
        .into_iter()
        .filter(|tool| {
            let (method, path) = tool.split_once(' ').unwrap_or_default();
            // Any value will do for the parts in braces.
            let parts = path
                .split('/')
                .map(|part| if part.starts_with('{') { "5" } else { part });
            !knows(method, &parts.collect::<Vec<_>>().join("/"))
        })
        .collect();
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn adds_and_takes_the_slash() {
    assert_eq!(other_slash("/a/b"), "/a/b/");
    assert_eq!(other_slash("/a/b/?c=/d"), "/a/b?c=/d");
}

#[tokio::test]
async fn real_endpoints_count_first() {
    let has = |path: &str, answer: &'static str| {
        Router::new().route(path, axum::routing::get(move || async move { answer }))
    };
    let modules = has(
        "/api/projects/5/session_recordings/{id}/console",
        "{\"results\":[1]}",
    );
    let ask = async |router: Router, path: &str| {
        let request = Request::builder()
            .uri(path)
            .body(Body::empty())
            .unwrap_or_default();
        let Ok(answer) = with(router, modules.clone(), None).oneshot(request).await;
        let status = answer.status();
        let body = answer.into_body().collect().await;
        (
            status,
            body.map(|body| read(&body.to_bytes())).unwrap_or_default(),
        )
    };
    let path = "/api/projects/5/session_recordings/a/console_logs/";
    let (status, body) = ask(Router::new(), path).await;
    assert_eq!((status, &body["results"]), (StatusCode::OK, &json!([1])));
    let real = has(
        "/api/projects/5/session_recordings/{id}/console_logs/",
        "\"real\"",
    );
    assert_eq!(ask(real, path).await.1, "real");
    let (status, body) = ask(Router::new(), "/api/projects/5/notebooks/").await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::NOT_FOUND, &json!("product_not_available"))
    );
}
