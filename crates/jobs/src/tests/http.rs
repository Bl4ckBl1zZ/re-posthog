use std::sync::Arc;

use app_core::auth::{Authorizer, ProjectAccess, Scope, TeamAccess};
use app_core::error::ApiError;
use app_core::ids::{ProjectId, TeamId, UserId};
use async_trait::async_trait;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::support::*;
use crate::routes;

/// Lets only requests that say truthfully whether they change something ask the fake.
struct CheckWrite(Arc<dyn Authorizer>, bool);

#[async_trait]
impl Authorizer for CheckWrite {
    async fn team(&self, _: &HeaderMap, _: TeamId, _: Scope) -> Result<TeamAccess, ApiError> {
        unreachable!()
    }

    async fn project(
        &self,
        _: &HeaderMap,
        _: ProjectId,
        _: Scope,
    ) -> Result<ProjectAccess, ApiError> {
        unreachable!()
    }

    async fn sdk(&self, _: &HeaderMap, _: Option<&str>, _: Scope) -> Result<TeamAccess, ApiError> {
        unreachable!()
    }

    async fn instance_admin(&self, headers: &HeaderMap, write: bool) -> Result<UserId, ApiError> {
        assert_eq!(write, self.1, "or the origin is not checked");
        self.0.instance_admin(headers, write).await
    }
}

async fn send(db: &Db, caller: &str, method: &str, path: &str) -> (StatusCode, Value) {
    let mut context = context(db.pool.clone());
    context.auth = Arc::new(CheckWrite(context.auth, method == "POST"));
    let router = routes().split_for_parts().0.with_state(context);
    let mut request = Request::builder().method(method).uri(path);
    if !caller.is_empty() {
        request = request.header(header::AUTHORIZATION, caller);
    }
    let response = router
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body).unwrap()
    };
    (status, body)
}

const ADMIN: &str = "Test 1 instance";

const PATHS: [(&str, &str); 4] = [
    ("GET", "/api/instance/jobs"),
    ("GET", "/api/instance/jobs/counts"),
    ("POST", "/api/instance/jobs/1/retry"),
    ("POST", "/api/instance/jobs/1/cancel"),
];

#[tokio::test]
async fn only_instance_admins_have_access() {
    let db = Db::new().await;
    db.enqueue(job("a")).await;
    for (method, path) in PATHS {
        for (caller, status) in [
            ("", StatusCode::UNAUTHORIZED),
            ("Test 1", StatusCode::FORBIDDEN),
            ("Test 1 instance readonly", StatusCode::FORBIDDEN),
        ] {
            assert_eq!(send(&db, caller, method, path).await.0, status, "{caller}");
        }
    }
    assert_eq!(db.row("a").await.state, crate::JobState::Ready);
}

#[tokio::test]
async fn lists_jobs_with_filters_and_pages() {
    let db = Db::new().await;
    db.sql(
        "INSERT INTO jobs (kind, state, payload, last_error, finished_at) VALUES
            ('a', 'done', '{}', NULL, now()),
            ('a', 'failed', '{\"email\": \"secret\"}', 'broken', now()),
            ('b', 'failed', '{}', 'broken', now()), ('b', 'ready', '{}', NULL, NULL);
            UPDATE jobs SET run_at = now() - '90 seconds'::interval WHERE state = 'ready'",
    )
    .await;
    let ids = async |query: &str| {
        let path = format!("/api/instance/jobs{query}");
        let (status, body) = send(&db, ADMIN, "GET", &path).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let ids = body["results"].as_array().unwrap().iter();
        (
            ids.map(|job| job["id"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            body["next"].as_i64(),
        )
    };
    assert_eq!(ids("").await, (vec![4, 3, 2, 1], None));
    assert_eq!(ids("?state=failed").await, (vec![3, 2], None));
    assert_eq!(ids("?state=failed&kind=a").await, (vec![2], None));
    assert_eq!(ids("?kind=c").await, (vec![], None));
    assert_eq!(ids("?limit=3").await, (vec![4, 3, 2], Some(2)));
    assert_eq!(ids("?limit=3&before=2").await, (vec![1], None));

    let (_, body) = send(&db, ADMIN, "GET", "/api/instance/jobs?state=failed&kind=a").await;
    assert_eq!(body["results"][0]["last_error"], "broken");
    assert!(!body.to_string().contains("secret"), "no payloads: {body}");

    let (_, body) = send(&db, ADMIN, "GET", "/api/instance/jobs/counts").await;
    assert_eq!(body.as_array().unwrap().len(), 4);
    assert_eq!(
        body[0],
        json!({"kind": "a", "state": "done", "jobs": 1, "late_seconds": null})
    );
    let late = body[3]["late_seconds"].as_f64().unwrap();
    assert!((90.0..100.0).contains(&late));

    for query in [
        "?state=nope",
        "?limit=0",
        "?limit=501",
        "?limit=x",
        "?before=x",
        "?kind=%00",
    ] {
        let path = format!("/api/instance/jobs{query}");
        let (status, body) = send(&db, ADMIN, "GET", &path).await;
        assert_eq!(
            (status, &body["type"]),
            (StatusCode::BAD_REQUEST, &json!("validation_error"))
        );
    }
}

#[tokio::test]
async fn retries_and_cancels() {
    let db = Db::new().await;
    db.enqueue(job("a")).await;
    let id = db.row("a").await.id;
    let post = async |path: String| {
        let path = format!("/api/instance/jobs/{path}");
        send(&db, ADMIN, "POST", &path).await
    };
    assert_eq!(
        post(format!("{id}/cancel")).await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    assert_eq!(post(format!("{id}/cancel")).await.0, StatusCode::CONFLICT);
    assert_eq!(post(format!("{id}/retry")).await.0, StatusCode::NO_CONTENT);
    assert_eq!(db.claim("a", 1).await.len(), 1);
    assert_eq!(post(format!("{id}/retry")).await.0, StatusCode::CONFLICT);
    for path in ["999/retry", "999/cancel", "x/retry", "x/cancel"] {
        assert_eq!(post(path.into()).await.0, StatusCode::NOT_FOUND);
    }
}

/// Finished jobs are kept for a while. A request must not read all of them.
#[tokio::test]
async fn a_large_table_is_read_in_parts() {
    let db = Db::new().await;
    db.sql(
        "INSERT INTO jobs (kind, state, finished_at) VALUES ('old', 'failed', now() - '1 day'::interval);
         INSERT INTO jobs (kind, state, finished_at)
             SELECT 'new', 'done', now() FROM generate_series(1, 60000);
         INSERT INTO jobs (kind) VALUES ('waiting')",
    )
    .await;
    let get = async |path: &str| {
        let (status, body) = send(&db, ADMIN, "GET", path).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    };
    let first = get("/api/instance/jobs?kind=old").await;
    assert_eq!(first, json!({"results": [], "next": 10_003}));
    let second = get("/api/instance/jobs?kind=old&before=10003").await;
    assert_eq!(
        (&second["results"][0]["id"], &second["next"]),
        (&json!(1), &Value::Null)
    );
    let counts = get("/api/instance/jobs/counts").await;
    let counts: Vec<_> = counts
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (&c["kind"], &c["jobs"]))
        .collect();
    assert_eq!(
        counts,
        [
            (&json!("new"), &json!(50_000)),
            (&json!("waiting"), &json!(1))
        ]
    );
}
