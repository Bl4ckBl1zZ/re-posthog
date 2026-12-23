//! The queries of the insight editor on the whole server. The web tests check that the editor
//! sends what is in `fixtures/insights/editor-queries.json`.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use app_core::config::Config;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

const QUERIES: &str = include_str!("../../../fixtures/insights/editor-queries.json");

struct Browser {
    http: Client,
    url: String,
    cookie: String,
}

impl Browser {
    async fn send(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let url = format!("{}{path}", self.url);
        let request = self.http.request(method.parse().unwrap(), url);
        let request = request
            .header("cookie", &self.cookie)
            .header("origin", &self.url);
        let request = if body.is_null() {
            request
        } else {
            request.json(&body)
        };
        let answer = request.send().await.unwrap();
        let status = answer.status().as_u16();
        (status, answer.json().await.unwrap_or(Value::Null))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn queries_of_the_editor_work() {
    let data = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let config = Config::read(|name| match name {
        "PUBLIC_URL" => Some(url.clone()),
        "DATA_DIR" | "LOG_NAME" => Some(data.path().to_str().unwrap().into()),
        "SECRET_KEY" => Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into()),
        "SIGNUP_ENABLED" | "ALLOW_PRIVATE_NETWORK" => Some("true".into()),
        _ => std::env::var(name).ok(),
    });
    let stop = CancellationToken::new();
    let run = app_api::server::run(config.unwrap(), listener, stop.clone());
    let server = tokio::spawn(run);
    let http = Client::new();
    for _ in 0..300 {
        let ready = http.get(format!("{url}/_ready")).send().await;
        if ready.is_ok_and(|answer| answer.status().is_success()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // Or this person gets the id of the one that other tests expect.
    app_core::testing::seed(&app_core::testing::context()).await;
    let person = uuid::Uuid::new_v4().simple().to_string();
    let signup = json!({"email": format!("{person}@example.com"), "organization_name": "Test",
        "password": "correct horse battery staple 42"});
    let request = http.post(format!("{url}/api/signup/"));
    let answer = request.header("origin", &url).json(&signup).send().await;
    let answer = answer.unwrap();
    assert_eq!(answer.status(), 201);
    let cookies = answer.headers().get_all("set-cookie").iter();
    let cookies = cookies.filter_map(|cookie| cookie.to_str().ok()?.split(';').next());
    let cookie = cookies.collect::<Vec<_>>().join("; ");
    let browser = Browser { http, url, cookie };
    let projects = browser.send("GET", "/api/projects/", Value::Null).await.1;
    let project = &projects["results"][0];
    let team = &project["id"];

    let now = chrono::Utc::now();
    let event = |name: &str, path: &str, seconds: i64| {
        let at = now - chrono::Duration::seconds(seconds);
        json!({"event": name, "distinct_id": person, "uuid": uuid::Uuid::now_v7(),
            "timestamp": at.to_rfc3339(), "properties": {"$browser": "Firefox",
            "$current_url": format!("https://example.com{path}"),
            "$geoip_country_code": "DE", "$set": {"email": "ada@example.com"}}})
    };
    let batch = json!({"api_key": project["api_token"], "batch": [
        event("$pageview", "/", 4), event("$pageview", "/pricing", 3), event("order placed", "/pricing", 2)]});
    assert_eq!(browser.send("POST", "/batch/", batch).await.0, 200);

    let path = format!("/api/environments/{team}/query/");
    let ask = async |query: &Value| {
        let body = json!({"query": query, "refresh": "force_blocking"});
        browser.send("POST", &path, body).await
    };
    let queries: Value = serde_json::from_str(QUERIES).unwrap();
    // Until the events and the person are there.
    let count =
        json!({"kind": "HogQLQuery", "query": "SELECT person.properties.email FROM events"});
    let mut rows = 0;
    for _ in 0..300 {
        let answer = ask(&count).await.1;
        let found = answer["results"].as_array().cloned().unwrap_or_default();
        rows = found.iter().filter(|row| !row[0].is_null()).count();
        if rows == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(rows, 3);

    let mut answers = serde_json::Map::new();
    let mut wrong = Vec::new();
    for (name, query) in queries.as_object().unwrap() {
        let (status, answer) = ask(query).await;
        if status != 200 {
            wrong.push(format!("{name}: {status} {answer}"));
        }
        answers.insert(name.clone(), answer["results"].clone());
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let sum = |values: &Value| -> f64 {
        let values = values.as_array().unwrap().iter();
        values.map(|value| value.as_f64().unwrap()).sum()
    };
    let shown = |name: &str| format!("{name}: {}", answers[name]);
    assert_eq!(
        sum(&answers["trends"][0]["data"]),
        2.0,
        "{}",
        shown("trends")
    );
    let number = &answers["number"][0]["aggregated_value"];
    assert_eq!(number.as_f64(), Some(2.0), "{}", shown("number"));
    assert!(
        answers["map"][0]["breakdown_value"].is_string(),
        "{}",
        shown("map")
    );
    let ratio = answers["detailed"].as_array().unwrap();
    let ratio = ratio
        .iter()
        .find(|line| line["compare_label"] != "previous");
    assert_eq!(
        ratio.unwrap()["breakdown_value"],
        json!(["Firefox"]),
        "{}",
        shown("detailed")
    );
    let steps: Vec<_> = (0..2)
        .map(|step| answers["funnel"][step]["count"].as_i64())
        .collect();
    assert_eq!(steps, [Some(1), Some(1)], "{}", shown("funnel"));
    assert!(
        answers["funnel_trend"][0]["data"].is_array(),
        "{}",
        shown("funnel_trend")
    );
    assert!(
        answers["funnel_time"]["bins"].is_array(),
        "{}",
        shown("funnel_time")
    );
    let cohorts = answers["retention"].as_array().unwrap();
    let sizes = cohorts
        .iter()
        .map(|row| row["values"][0]["count"].as_i64().unwrap());
    assert_eq!(sizes.sum::<i64>(), 1, "{}", shown("retention"));
    let way = &answers["paths"][0];
    assert!(
        way["source"].as_str().unwrap().starts_with("1_"),
        "{}",
        shown("paths")
    );
    assert_eq!(way["value"].as_i64(), Some(1), "{}", shown("paths"));
    assert_eq!(
        answers["stickiness"][0]["data"][0].as_f64(),
        Some(1.0),
        "{}",
        shown("stickiness")
    );
    let states = answers["lifecycle"].as_array().unwrap();
    let new = states.iter().find(|line| line["status"] == "new").unwrap();
    assert_eq!(sum(&new["data"]), 1.0, "{}", shown("lifecycle"));

    // The person behind a value of each kind, as `actors.ts` asks for it.
    let day = |line: &Value| line["days"].as_array().unwrap().last().unwrap().clone();
    let row = cohorts
        .iter()
        .position(|row| row["values"][0]["count"] != 0);
    let mut link = queries["paths"].clone();
    link["pathsFilter"]["pathStartKey"] = way["source"].clone();
    link["pathsFilter"]["pathEndKey"] = way["target"].clone();
    let funnel =
        json!({"kind": "FunnelsActorsQuery", "source": queries["funnel"], "funnelStep": 2});
    for (name, source) in [
        (
            "trends",
            json!({"source": queries["trends"], "day": day(&answers["trends"][0]), "series": 0}),
        ),
        ("number", json!({"source": queries["number"], "series": 0})),
        ("funnel", funnel),
        (
            "retention",
            json!({"source": queries["retention"], "interval": row}),
        ),
        ("paths", json!({"source": link})),
        (
            "stickiness",
            json!({"source": queries["stickiness"], "day": 1, "series": 0}),
        ),
        (
            "lifecycle",
            json!({"source": queries["lifecycle"], "day": day(new), "status": "new", "series": 0}),
        ),
    ] {
        let mut source = source;
        if source["kind"].is_null() {
            source["kind"] = "InsightActorsQuery".into();
        }
        let query = json!({"kind": "ActorsQuery", "source": source, "select": ["actor"],
            "orderBy": [], "limit": 100});
        let (status, answer) = ask(&query).await;
        let email = &answer["results"][0][0]["properties"]["email"];
        if (status, email) != (200, &json!("ada@example.com")) {
            wrong.push(format!("persons of {name}: {status} {answer}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));

    // Saved, it has the same result.
    let insights = format!("/api/projects/{team}/insights/");
    let query = json!({"kind": "InsightVizNode", "source": queries["trends"]});
    let body = json!({"name": "Visits", "query": query});
    let (status, made) = browser.send("POST", &insights, body).await;
    assert_eq!(status, 201, "{made}");
    let one = format!(
        "{insights}{}/?refresh=blocking",
        made["short_id"].as_str().unwrap()
    );
    let (status, opened) = browser.send("GET", &one, Value::Null).await;
    assert_eq!(
        (status, sum(&opened["result"][0]["data"])),
        (200, 2.0),
        "{opened}"
    );

    stop.cancel();
    let ended = tokio::time::timeout(Duration::from_secs(30), server).await;
    ended.unwrap().unwrap().unwrap();
}
