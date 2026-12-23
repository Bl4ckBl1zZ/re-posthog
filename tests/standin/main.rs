//! A small server that keeps the promises the test tools check, so that the tools
//! can be proven before the product exists, and with faults switched on.
//!
//! It is not a second product: no accounts API, no insights, one process, simple
//! persons. It uses the real schemas in `migrations/`, so test data is prepared
//! the same way for both.

mod capture;
mod faults;
mod flags;
mod ingest;
mod log;
mod query;
mod web;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use app_core::clickhouse::ClickHouse;
use app_core::config::Config;
use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use clap::Parser;
use tokio::sync::Semaphore;

/// The other settings are those of the product, see docs/configuration.md.
#[derive(Parser)]
struct Options {
    /// `dist` of posthog-js, for `/static/`.
    #[arg(long, env)]
    assets_dir: Option<PathBuf>,
    /// See faults.rs.
    #[arg(long, env, default_value = "")]
    faults: String,
    /// Capture requests handled at once. More are refused with 503.
    #[arg(long, env, default_value_t = 200)]
    max_open: usize,
    /// `serve`, with which the product is started.
    _command: Option<String>,
}

pub struct App {
    pub log: log::Log,
    pub postgres: sqlx::PgPool,
    pub clickhouse: ClickHouse,
    pub faults: faults::Faults,
    pub flags: flags::Cache,
    pub open: Semaphore,
    pub assets: Option<PathBuf>,
}

pub type Shared = Arc<App>;

#[tokio::main]
async fn main() -> Result<()> {
    let options = Options::parse();
    let config = Config::from_env()?;
    let faults = faults::Faults::parse(&options.faults)?;
    let app = Arc::new(App {
        log: log::Log::open(&config.data_dir, config.log_max_bytes, &faults)?,
        // Lazy: capture must work while the databases are away, also at start.
        postgres: sqlx::postgres::PgPoolOptions::new()
            .max_connections(8)
            .acquire_timeout(Duration::from_secs(3))
            .connect_lazy(&config.database_url.0)?,
        clickhouse: ClickHouse::new(config.clickhouse)?,
        faults,
        flags: flags::Cache::default(),
        open: Semaphore::new(options.max_open),
        assets: options.assets_dir,
    });
    tokio::spawn(ingest::run(app.clone()));
    let listener = tokio::net::TcpListener::bind(&config.listen).await?;
    eprintln!(
        "standin: listening on {}, faults: {:?}",
        config.listen, options.faults
    );
    axum::serve(
        listener,
        router(app).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            terminate.recv().await;
        }
    })
    .await?;
    Ok(())
}

fn router(app: Shared) -> Router {
    let admit = middleware::from_fn_with_state(app.clone(), capture::admit);
    let mut router = Router::new();
    let mut both = |path: &str, method: axum::routing::MethodRouter<Shared>| {
        let old = std::mem::take(&mut router);
        router = old
            .route(path, method.clone())
            .route(&format!("{path}/"), method);
    };
    both("/_health", get(health));
    both("/_ready", get(health));
    for path in ["/e", "/i/v0/e", "/batch", "/capture", "/track", "/engage"] {
        both(path, any(capture::v0).layer(admit.clone()));
    }
    both("/s", any(capture::replay).layer(admit.clone()));
    both(
        "/i/v1/analytics/events",
        post(capture::v1).layer(admit.clone()),
    );
    both("/flags", any(flags::evaluate));
    both("/decide", any(flags::evaluate));
    both("/flags/definitions", get(flags::definitions));
    both(
        "/api/feature_flag/local_evaluation",
        get(flags::definitions),
    );
    both(
        "/api/surveys",
        get(|| async { axum::Json(serde_json::json!({"surveys": []})) }),
    );
    both("/api/environments/{team}/query", post(query::handle));
    both(
        "/api/projects/{team}/session_recordings/{session}/snapshots",
        get(query::snapshots),
    );
    both("/array/{token}/config", get(web::config));
    router
        .route("/array/{token}/config.js", get(web::config_js))
        .route("/static/{*path}", get(web::asset))
        .route("/signin", get(web::sign_in_page))
        .route("/api/auth/sign-in", post(web::sign_in))
        .route("/", get(web::home))
        .layer(DefaultBodyLimit::max(25 << 20))
        .layer(middleware::from_fn(cors))
        .with_state(app)
}

/// Ready once the schemas are there, because test data is written after this.
async fn health() -> Response {
    if ingest::READY.load(std::sync::atomic::Ordering::Acquire) {
        axum::Json(serde_json::json!({"version": "standin", "web_version": "standin"}))
            .into_response()
    } else {
        StatusCode::SERVICE_UNAVAILABLE.into_response()
    }
}

/// Browsers send credentials, so the origin is repeated and never `*`.
async fn cors(request: Request, next: Next) -> Response {
    let origin = request.headers().get(header::ORIGIN).cloned();
    let asked = request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
        .cloned();
    let mut response = if request.method() == Method::OPTIONS {
        Response::new(Body::empty())
    } else {
        next.run(request).await
    };
    if let Some(origin) = origin {
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("retry-after"),
        );
        if let Some(asked) = asked {
            headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, asked);
        }
    }
    response
}

/// An error whose cause is ours, not the caller's.
pub struct Failure(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(error: E) -> Self {
        Self(error.into())
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        eprintln!("standin: {:#}", self.0);
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [("retry-after", "1")],
            "unavailable",
        )
            .into_response()
    }
}
