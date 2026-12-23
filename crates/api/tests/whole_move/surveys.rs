//! Surveys over the whole way: the real posthog-js in a real browser asks at a stand-in for
//! PostHog, then `copy` runs, and the same browsers come back while the site names our
//! server. Who has answered or closed a survey must not see it again, whoever has not must.
//! `tests/e2e/survey-move.ts` is the browser. Run it with `tools/test/run survey-move`.

use std::process::Stdio;

use axum::extract::Request;
use axum::http::{Method, StatusCode, header};
use axum::middleware::{Next, from_fn};
use axum::response::{Html, IntoResponse, Response};

use super::*;

const TOKEN: &str = "phc_FixtureProjectTokenOne";
/// Number of the flag, key, what the page has in its address, the current repeat.
const SURVEYS: [(i32, &str, &str, Option<i32>); 2] = [
    (9001, "survey-targeting-aaaaaaaaaa-custom", "once", None),
    (9002, "survey-targeting-bbbbbbbbbb-custom", "again", Some(2)),
];
const EVERY: i64 = 10;

fn id_of(flag: i32) -> String {
    format!("00000000-0000-4000-8000-00000000{flag}")
}

/// What people have after the survey, by the name in PostHog's flag.
fn marks((flag, _, _, repeat): (i32, &str, &str, Option<i32>)) -> [String; 2] {
    let end = repeat.map_or(String::new(), |repeat| format!("/{repeat}"));
    ["dismissed", "responded"].map(|what| format!("$survey_{what}/{}{end}", id_of(flag)))
}

/// As PostHog gives them to SDKs, and as they are in its database.
fn survey(of: (i32, &str, &str, Option<i32>)) -> Value {
    let (flag, key, page, repeat) = of;
    // The second repeat began two days ago.
    let start = chrono::Utc::now() - chrono::Duration::days(EVERY + 2);
    let now = repeat.map(|repeat| start + chrono::Duration::days(EVERY * i64::from(repeat - 1)));
    json!({
        "id": id_of(flag), "name": format!("Survey {page}"), "type": "popover",
        "questions": [{"id": "q1", "type": "open", "question": format!("What about {page}?")}],
        "conditions": {"url": format!("/page-{page}"), "urlMatchType": "icontains"},
        "appearance": {"position": "right"},
        "internal_targeting_flag_key": key, "linked_flag_key": null, "targeting_flag_key": null,
        "start_date": start, "end_date": null,
        "current_iteration": repeat, "current_iteration_start_date": now,
        "schedule": if repeat.is_some() { "recurring" } else { "once" },
        "enable_partial_responses": false,
    })
}

async fn fill(fixture: &common::Fixture) {
    fixture
        .sql("UPDATE posthog_team SET surveys_opt_in = true WHERE id = 1")
        .await;
    for of in SURVEYS {
        let (flag, key, _, repeat) = of;
        let not_set = |mark: String| json!({"key": mark, "type": "person", "value": "is_not_set", "operator": "is_not_set"});
        let filters = json!({"groups": [
            {"variant": "", "rollout_percentage": 100, "properties": marks(of).map(not_set)}
        ]});
        let sql = "INSERT INTO posthog_featureflag (id, team_id, key, name, filters, created_at, \
                   deleted, active, version) VALUES ($1, 1, $2, 'Internal', $3, now(), false, true, 1)";
        let sql = sqlx::query(sql).bind(flag).bind(key).bind(filters);
        sql.execute(&fixture.postgres).await.unwrap();
        let mut row = survey(of);
        let more = json!({
            "team_id": 1, "description": "", "created_at": row["start_date"],
            "updated_at": row["start_date"], "archived": false, "enable_iframe_embedding": false,
            "base_language": "en", "internal_targeting_flag_id": flag,
            "iteration_count": repeat.map(|_| 3), "iteration_frequency_days": repeat.map(|_| EVERY),
        });
        row.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let sql = "INSERT INTO posthog_survey \
                   SELECT * FROM jsonb_populate_record(NULL::posthog_survey, $1)";
        let sql = sqlx::query(sql).bind(row);
        sql.execute(&fixture.postgres).await.unwrap();
    }
}

/// Whoever is not identified has no person at PostHog.
async fn take_events(State(old): State<StandIn>, body: axum::body::Bytes) -> Json<Value> {
    let body = read_json(&body);
    let list = body.as_array().or(body["batch"].as_array()).cloned();
    let mut list = list.unwrap_or_else(|| vec![body]);
    list.retain(|event| event["properties"]["$process_person_profile"] != false);
    let all = Json(json!({"status": "Ok"}));
    if list.is_empty() {
        return all;
    }
    let body = serde_json::to_vec(&list).unwrap();
    let _ = take(State(old.clone()), body.into()).await;
    for event in list {
        let set = [&event["$set"], &event["properties"]["$set"]];
        for set in set.into_iter().filter(|set| set.is_object()) {
            let id = event["distinct_id"].as_str();
            let id = id.or(event["properties"]["distinct_id"].as_str()).unwrap();
            let sql = "UPDATE posthog_person p SET properties = p.properties || $1 \
                       FROM posthog_persondistinctid d WHERE d.person_id = p.id \
                       AND d.team_id = 1 AND d.distinct_id = $2";
            let sql = sqlx::query(sql).bind(set).bind(id);
            sql.execute(&old.postgres).await.unwrap();
        }
    }
    all
}

async fn flags(State(old): State<StandIn>, body: axum::body::Bytes) -> Json<Value> {
    let body = read_json(&body);
    let person = "SELECT p.properties FROM posthog_person p JOIN posthog_persondistinctid d \
                  ON d.person_id = p.id WHERE d.team_id = 1 AND d.distinct_id = $1";
    let person = sqlx::query_scalar(person).bind(body["distinct_id"].as_str().unwrap());
    let person: Option<Value> = person.fetch_optional(&old.postgres).await.unwrap();
    let person = person.unwrap_or_default();
    let mut flags = json!({});
    for of in SURVEYS {
        let is_on = marks(of).iter().all(|mark| person.get(mark).is_none());
        flags[of.1] = json!({
            "key": of.1, "enabled": is_on, "variant": null,
            "reason": {"code": if is_on { "condition_match" } else { "no_condition_match" }},
            "metadata": {"id": of.0, "version": 1, "payload": null},
        });
    }
    Json(json!({"flags": flags, "errorsWhileComputingFlags": false, "requestId": Uuid::now_v7()}))
}

/// Browsers ask from the page of a shop.
async fn from_anywhere(request: Request, next: Next) -> Response {
    let mut response = if request.method() == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(request).await
    };
    for (name, value) in [
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        (header::ACCESS_CONTROL_ALLOW_HEADERS, "*"),
    ] {
        response.headers_mut().insert(name, value.parse().unwrap());
    }
    response
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

/// Each page of the shop takes the server and the person from its address.
async fn page() -> Html<String> {
    Html(format!(
        "<!doctype html><title>Shop</title><h1>Shop</h1><script src=/sdk.js></script><script>
        const search = new URLSearchParams(location.search)
        const id = search.get('id')
        posthog.init('{TOKEN}', {{
            api_host: search.get('host'), opt_out_useragent_filter: true, capture_pageview: false,
            autocapture: false, disable_compression: true, request_batching: false,
            ...(id && {{ bootstrap: {{ distinctID: id, isIdentifiedID: true }} }}),
        }})
        posthog.onFeatureFlags(() => {{ window.hasFlags = true }})</script>"
    ))
}

fn e2e() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/e2e"))
}

async fn browse(step: &str, site: &str, host: &str, profiles: &std::path::Path) {
    let mut run = std::process::Command::new("node");
    run.current_dir(e2e())
        .args(["survey-move.ts", step, site, host])
        .arg(profiles)
        .stdin(Stdio::null());
    let status = tokio::task::spawn_blocking(move || run.status()).await;
    let status = status.unwrap().unwrap();
    assert!(
        status.success(),
        "the browser found a mistake {step} the move"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a browser: tools/test/run survey-move"]
async fn nobody_is_asked_twice() {
    let fixture = common::Fixture::real("survey_move").await;
    fill(&fixture).await;
    let store = tempfile::tempdir().unwrap();
    let old = StandIn {
        copy: None,
        store: store.path().to_owned(),
        postgres: fixture.postgres.clone(),
        clickhouse: fixture.get("MIGRATE_SOURCE_CLICKHOUSE_URL").to_owned(),
        database: fixture.name.clone(),
        trouble: Arc::default(),
    };
    let all = || json!(SURVEYS.map(survey));
    let config = move || async move {
        Json(json!({
            "supportedCompression": [], "hasFeatureFlags": true, "surveys": all(),
            "sessionRecording": false, "heatmaps": false, "siteApps": [],
            "defaultIdentifiedOnly": true, "analytics": {"endpoint": "/i/v0/e/"},
        }))
    };
    let surveys = move || async move { Json(json!({"surveys": all()})) };
    let app = Router::new()
        .route("/_preflight/", get(async || Json(json!({"django": true}))))
        .route("/array/{token}/config", get(config))
        .route("/api/surveys/", get(surveys))
        .route("/flags/", post(flags))
        .route("/e/", post(take_events))
        .route("/i/v0/e/", post(take_events))
        .with_state(old)
        .layer(from_fn(from_anywhere));
    let old_url = serve(app).await;
    let sdk = e2e().join("node_modules/posthog-js/dist/array.full.js");
    let sdk = std::fs::read_to_string(sdk).expect("the packages of tests/e2e");
    let kind = [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")];
    let shop = Router::new()
        .route("/sdk.js", get(move || async move { (kind, sdk) }))
        .fallback(page);
    // The browser keeps its state for this address, before and after.
    let site = serve(shop).await;

    let mut source = fixture.environment.clone();
    source.retain(|(name, _)| name.starts_with("MIGRATE_SOURCE_"));
    let token = TOKEN.to_owned();
    let world = World::open(false, "surveys", source, (old_url.clone(), token)).await;
    let profiles = tempfile::tempdir().unwrap();
    browse("before", &site, &old_url, profiles.path()).await;

    "copy".clone_into(&mut world.now.lock().unwrap());
    world.copy().await;
    let repeats = "SELECT current_iteration FROM surveys ORDER BY id";
    let repeats: Vec<Option<i32>> = sqlx::query_scalar(repeats)
        .fetch_all(&world.target)
        .await
        .unwrap();
    assert_eq!(repeats, SURVEYS.map(|of| of.3));
    let server = world.server(false).await;
    browse("after", &site, &server.url, profiles.path()).await;
    server.stop().await;
}
