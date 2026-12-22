//! Runs PostHog's own MIT capture router and flag matcher so that fixture expectations
//! come from executing the reference, not from reading it.
//!
//!   sdk-oracle capture <base-port>   base = events mode, +1 = recordings mode, +2 = control
//!   sdk-oracle flags                 single functions (hash, one filter, request parsing): JSON lines in and out
//!   sdk-oracle load <pg> <redis>     fills the database and the caches of PostHog's own flags server, which then
//!                                    answers over HTTP (see flags_server.sh): JSON lines in and out
//!
//! Control port: POST /now {"now": "<RFC3339>"} sets the server clock.
//!               POST /drain returns and clears the events the router published.
//!               POST /exit stops the oracle.
//! Events named "sink retry", "sink too big" and "sink reject" fail in the sink, as they would when Kafka refuses them.
use std::collections::HashMap;
use std::io::BufRead;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use capture::api::CaptureError;
use capture::config::{CaptureMode, Config};
use capture::outputs::{OutputRegistry, PreparedEvent, PublishEvents, PublishPrepared};
use capture::quota_limiters::{
    is_exception_event, is_llm_event, is_survey_event, CaptureQuotaLimiter,
};
use capture::router::router;
use capture::sinks::sink::SinkResult;
use capture::time::TimeSource;
use capture::v0_request::ProcessedEvent;
use chrono::{DateTime, Utc};
use common_redis::MockRedisClient;
use envconfig::Envconfig;
use limiters::redis::{QuotaResource, QUOTA_LIMITER_CACHE_KEY};
use limiters::token_dropper::TokenDropper;
use serde_json::{json, Map, Value};

/// Synthetic tokens the oracle treats as over quota.
const QUOTA_EVENTS: &str = "phc_fixture_quota_events";
const QUOTA_RECORDINGS: &str = "phc_fixture_quota_recordings";
const QUOTA_EXCEPTIONS: &str = "phc_fixture_quota_exceptions";

#[derive(Clone)]
struct Clock(Arc<Mutex<DateTime<Utc>>>);
impl TimeSource for Clock {
    fn current_time(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}

#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<Value>>>);

fn event_json(mut v: Value) -> Value {
    if let Some(data) = v.get("data").and_then(Value::as_str) {
        if let Ok(parsed) = serde_json::from_str::<Value>(data) {
            v["data"] = parsed;
        }
    }
    v
}

fn refusal(event: &Value) -> Option<CaptureError> {
    match event["data"]["event"].as_str()? {
        "sink retry" => Some(CaptureError::RetryableSinkError),
        "sink too big" => Some(CaptureError::EventTooBig("refused by the oracle".into())),
        "sink reject" => Some(CaptureError::NonRetryableSinkError),
        _ => None,
    }
}

#[async_trait]
impl PublishEvents for Sink {
    async fn publish_events(&self, events: Vec<ProcessedEvent>) -> Result<(), CaptureError> {
        if let Some(e) = events
            .iter()
            .find_map(|e| refusal(&event_json(serde_json::to_value(&e.event).unwrap())))
         {
            return Err(e);
        }
        let mut out = self.0.lock().unwrap();
        for e in events {
            out.push(json!({
                "data_type": format!("{:?}", e.metadata.data_type),
                "event": event_json(serde_json::to_value(&e.event).unwrap()),
            }));
        }
        Ok(())
    }
}

#[async_trait]
impl PublishPrepared for Sink {
    async fn publish_prepared(&self, events: Vec<PreparedEvent>) -> Vec<SinkResult> {
        let mut out = self.0.lock().unwrap();
        events
            .iter()
            .map(|e| {
                let payload: Value = serde_json::from_slice(&e.payload).unwrap_or(Value::Null);
                if let Some(err) = refusal(&event_json(payload.clone())) {
                    return SinkResult::failed(e.uuid, err);
                }
                let mut headers = Map::new();
                if e.headers.force_disable_person_processing == Some(true) {
                    headers.insert("force_disable_person_processing".into(), json!(true));
                }
                if e.headers.historical_migration == Some(true) {
                    headers.insert("historical_migration".into(), json!(true));
                }
                out.push(json!({
                    "data_type": format!("{:?}", e.address),
                    "headers": headers,
                    "event": event_json(payload),
                }));
                SinkResult::published(e.uuid)
            })
            .collect()
    }
}

fn capture_app(mode: CaptureMode, clock: Clock, sink: Sink) -> Router {
    let manager = lifecycle::Manager::builder("oracle")
        .with_trap_signals(false)
        .with_prestop_check(false)
        .build();
    let (readiness, liveness) = (manager.readiness_handler(), manager.liveness_handler());
    std::mem::forget(manager.monitor_background());

    let mut env: HashMap<String, String> = HashMap::new();
    env.insert("KAFKA_HOSTS".into(), "unused:9092".into());
    env.insert("REDIS_URL".into(), "redis://unused:6379/".into());
    env.insert("CAPTURE_MODE".into(), mode.as_tag().into());
    let mut cfg = Config::init_from_hashmap(&env).expect("capture config");
    cfg.capture_mode = mode;

    let mut redis = MockRedisClient::new();
    for (resource, token) in [
        (QuotaResource::Events, QUOTA_EVENTS),
        (QuotaResource::Recordings, QUOTA_RECORDINGS),
        (QuotaResource::Exceptions, QUOTA_EXCEPTIONS),
    ] {
        let key = format!("{}{}", QUOTA_LIMITER_CACHE_KEY, resource.as_str());
        redis = redis.zrangebyscore_ret(&key, vec![token.to_string()]);
    }
    for resource in [QuotaResource::Surveys, QuotaResource::LLMEvents] {
        let key = format!("{}{}", QUOTA_LIMITER_CACHE_KEY, resource.as_str());
        redis = redis.zrangebyscore_ret(&key, vec![]);
    }
    let redis = Arc::new(redis);
    let quota = CaptureQuotaLimiter::new(&cfg, redis.clone(), Duration::from_secs(3600))
        .add_scoped_limiter(QuotaResource::Exceptions, is_exception_event)
        .add_scoped_limiter(QuotaResource::Surveys, is_survey_event)
        .add_scoped_limiter(QuotaResource::LLMEvents, is_llm_event);

    router(
        clock,
        readiness,
        liveness,
        Arc::new(OutputRegistry::single(sink)),
        redis,
        None,
        quota,
        TokenDropper::default(),
        None,
        None,
        mode,
        None,
        25 * 1024 * 1024,
        false,
        1,
        false,
        0.0,
        26_214_400,
        983_040,
        None,
        256,
        10 * 1024 * 1024,
        50 * 1024 * 1024,
        None,
        None,
        None,
        None,
        8,
        None,
        None,
    )
}

async fn listen(app: Router, port: u16) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .expect("bind");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("serve");
}

async fn run_capture(base: u16) {
    let clock = Clock(Arc::new(Mutex::new(Utc::now())));
    let sink = Sink::default();
    let events = capture_app(CaptureMode::Events, clock.clone(), sink.clone());
    let recordings = capture_app(CaptureMode::Recordings, clock.clone(), sink.clone());
    let control = Router::new()
        .route(
            "/now",
            post(
                |State((clock, _)): State<(Clock, Sink)>, Json(b): Json<Value>| async move {
                    let now = DateTime::parse_from_rfc3339(b["now"].as_str().unwrap()).unwrap();
                    *clock.0.lock().unwrap() = now.with_timezone(&Utc);
                    *capture::time::ORACLE_NOW.lock().unwrap() = Some(now.with_timezone(&Utc));
                    Json(json!({"ok": true}))
                },
            ),
        )
        .route(
            "/drain",
            post(|State((_, sink)): State<(Clock, Sink)>| async move {
                Json(std::mem::take(&mut *sink.0.lock().unwrap()))
            }),
        )
        .route("/exit", post(|| async { std::process::exit(0) }))
        .with_state((clock, sink));
    // Give the limiters one tick to load the over-quota tokens from the mock.
    tokio::time::sleep(Duration::from_millis(300)).await;
    eprintln!("ready");
    tokio::join!(
        listen(events, base),
        listen(recordings, base + 1),
        listen(control, base + 2)
    );
}

mod flags {
    use super::*;
    use feature_flags::api::errors::FlagError;
    use feature_flags::flags::flag_matching_utils::calculate_hash;
    use feature_flags::flags::flag_request::FlagRequest;
    use feature_flags::properties::property_matching::{match_property, PropertyMatchingContext};
    use feature_flags::properties::property_models::PropertyFilter;

    macro_rules! field {
        ($v:expr, $k:literal) => {
            $v.get($k)
                .filter(|x| !x.is_null())
                .map(|x| serde_json::from_value(x.clone()).expect($k))
        };
    }

    fn error(e: impl std::fmt::Debug) -> Value {
        json!({ "error": format!("{e:?}") })
    }

    /// ops: hash, match_property, parse_request
    pub async fn run_case(c: Value) -> Value {
        match c["op"].as_str().unwrap_or("") {
            "hash" => {
                let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
                json!({"hash": calculate_hash(&s("prefix"), &s("identifier"), &s("salt")).unwrap()})
            }
            "match_property" => {
                let filter: PropertyFilter = match serde_json::from_value(c["filter"].clone()) {
                    Ok(f) => f,
                    Err(e) => return json!({"parse_error": e.to_string()}),
                };
                let props: HashMap<String, Value> = field!(c, "properties").unwrap_or_default();
                let mut ctx = PropertyMatchingContext::new(
                    c["timezone"].as_str().unwrap_or("UTC").parse().unwrap(),
                    c["explicit_exact"].as_bool().unwrap_or(false),
                )
                .with_null_counts_as_not_set(c["null_counts_as_not_set"].as_bool().unwrap_or(false));
                if let Some(now) = field!(c, "now") {
                    ctx = ctx.at_time(now);
                }
                match match_property(&filter, &props, false, ctx) {
                    Ok(m) => json!({ "match": m }),
                    Err(e) => error(e),
                }
            }
            "parse_request" => {
                let body = c["body"].as_str().unwrap_or("").to_string();
                // Same order as feature-flags/src/handler/authentication.rs.
                let parsed = FlagRequest::from_bytes(bytes::Bytes::from(body)).and_then(|r| {
                    let token = r.extract_token()?;
                    let distinct_id = match r.is_flags_disabled() {
                        true => None,
                        false => Some(r.extract_distinct_id()?),
                    };
                    Ok(json!({
                        "token": token,
                        "distinct_id": distinct_id,
                        "request": serde_json::to_value(&r).unwrap(),
                    }))
                });
                match parsed {
                    Ok(v) => v,
                    Err(e) => http_error(e).await,
                }
            }
            op => panic!("unknown op {op}"),
        }
    }

    async fn http_error(e: FlagError) -> Value {
        let res = e.into_response();
        let status = res.status().as_u16();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
        json!({"status": status, "body": String::from_utf8_lossy(&body)})
    }
}

mod load {
    use super::*;
    use feature_flags::flags::cache_builder::build_flags_cache;
    use feature_flags::utils::test_utils::{setup_redis_client, write_flags_wire_json_to_redis};
    use sqlx::postgres::PgPoolOptions;

    /// Each line: {"rows": {table: [row]}, "redis": {key: text}, "team": id}. Inserts the rows, then lets PostHog's cache builder read them
    /// back, and writes the flags cache that the server serves from. Answers with what the builder kept.
    pub async fn run(pg: &str, redis: &str) {
        let pool = PgPoolOptions::new().max_connections(1).connect(pg).await.expect("postgres");
        let sql = |text: String| {
            let pool = pool.clone();
            async move { sqlx::query(&text).execute(&pool).await.unwrap_or_else(|e| panic!("{text}: {e}")) }
        };
        sql("SET search_path TO build, public".into()).await;
        let redis = setup_redis_client(Some(redis.to_string())).await;
        for line in std::io::stdin().lock().lines() {
            let line = line.unwrap();
            if line.trim().is_empty() {
                continue;
            }
            let c: Value = serde_json::from_str(&line).unwrap();
            for (table, rows) in c["rows"].as_object().unwrap() {
                for row in rows.as_array().unwrap() {
                    let keys = row.as_object().unwrap().keys();
                    let cols = keys.map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
                    sqlx::query(&format!("INSERT INTO {table} ({cols}) SELECT {cols} FROM json_populate_record(null::{table}, $1::json)"))
                        .bind(row.to_string())
                        .execute(&pool)
                        .await
                        .unwrap_or_else(|e| panic!("{table} {row}: {e}"));
                }
            }
            for (key, text) in c["redis"].as_object().into_iter().flatten() {
                redis.set(key.clone(), text.as_str().unwrap().into()).await.unwrap();
            }
            let team = c["team"].as_i64().unwrap() as i32;
            let answer = match build_flags_cache(Arc::new(pool.clone()), team).await {
                Ok(cache) => {
                    let wire = serde_json::to_string(&cache).unwrap();
                    write_flags_wire_json_to_redis(redis.clone(), team, wire).await.unwrap();
                    json!({
                        "keys": cache.flags.iter().map(|f| f.key.clone()).collect::<Vec<_>>(),
                        "evaluation_metadata": cache.evaluation_metadata,
                    })
                }
                Err(e) => json!({"error": format!("{e:?}")}),
            };
            for table in ["posthog_featureflag", "posthog_evaluationcontext", "posthog_featureflagevaluationcontext", "posthog_experiment"] {
                sql(format!("WITH moved AS (DELETE FROM build.{table} RETURNING *) INSERT INTO public.{table} SELECT * FROM moved")).await;
            }
            println!("{answer}");
        }
    }
}

#[tokio::main]
async fn main() {
    // Timestamps without a zone are read in the zone of the server, and PostHog runs in UTC.
    std::env::set_var("TZ", "UTC");
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("capture") => run_capture(args[2].parse().expect("port")).await,
        Some("flags") => {
            for line in std::io::stdin().lock().lines() {
                let line = line.unwrap();
                if !line.trim().is_empty() {
                    println!(
                        "{}",
                        flags::run_case(serde_json::from_str(&line).unwrap()).await
                    );
                }
            }
        }
        Some("load") => load::run(&args[2], &args[3]).await,
        _ => eprintln!("usage: sdk-oracle capture <base-port> | flags | load <postgres url> <redis url>"),
    }
}
