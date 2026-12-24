use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::query::{QueryEngine, QueryRequest, QueryResponse};
use app_core::testing::MemoryPersons;

use super::*;

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn encode(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

/// Recordings `a` to `d`, one hour apart, `a` the oldest.
async fn four() -> (Setup, i64) {
    let s = setup().await;
    let start = now() - 270 * 60_000;
    let at = |n: i64| start + n * 3_600_000;
    let mut d = upload(
        &s.team,
        "d",
        &json!([
            meta(at(3), "https://Shop.example/%_"),
            console(at(3), "error", "Ärger im Paradies")
        ]),
    );
    d.distinct_id = "o'neil\\\n\t\"é".into();
    s.store(&[
        upload(
            &s.team,
            "a",
            &json!([meta(at(0), "https://a.example/"), click(at(0) + 90_000)]),
        ),
        upload(&s.team, "b", &json!([click(at(1)), click(at(1) + 3000)])),
        upload(
            &s.team,
            "c",
            &json!([
                console(at(2), "error", "x"),
                console(at(2), "error", "y"),
                meta(at(2), "https://c.example/")
            ]),
        ),
        // A second page of the same recording.
        upload(
            &s.team,
            "c",
            &json!([meta(at(2) + 5000, "https://c.example/checkout")]),
        ),
        d,
    ])
    .await;
    (s, start)
}

#[tokio::test]
async fn filters() {
    let (s, start) = four().await;
    let iso = |n: i64| encode(&time(start + n * 3_600_000).to_rfc3339());
    let cases = [
        (String::new(), "dcba"),
        ("direction=asc".into(), "abcd"),
        (format!("date_from={}", iso(1)), "dcb"),
        (format!("date_to={}", iso(1)), "a"),
        (format!("date_from={}&date_to={}", iso(1), iso(3)), "cb"),
        ("date_from=-150m".into(), "!"),
        ("date_from=-4h".into(), "dcb"),
        ("date_to=-4h".into(), "a"),
        ("date_from=all&date_to=2020-01-01".into(), ""),
        ("duration_min=5".into(), "ca"),
        ("duration_min=2.9&duration_max=5".into(), "cb"),
        ("active_seconds_min=3".into(), "b"),
        ("active_seconds_max=0".into(), "dc"),
        ("active_seconds_min=0.001".into(), "ba"),
        ("distinct_id=user-1".into(), "cba"),
        (format!("distinct_id={}", encode("o'neil\\\n\t\"é")), "d"),
        ("url=checkout".into(), "c"),
        ("url=shop".into(), ""),
        (format!("url={}", encode("Shop.example/%_")), "d"),
        (format!("url={}", encode("' OR 1=1 --")), ""),
        ("console_errors_min=1".into(), "dc"),
        ("console_errors_min=2".into(), "c"),
        ("console_levels=%5B%22error%22%5D".into(), "dc"),
        ("console_levels=%5B%22warn%22%5D".into(), ""),
        ("console_levels=%5B%5D".into(), "dcba"),
        ("click_count_min=1".into(), "ba"),
        ("click_count_min=2".into(), "b"),
        ("keypress_count_min=1".into(), ""),
        ("mouse_activity_count_min=1".into(), "ba"),
        ("mouse_activity_count_min=2".into(), "b"),
        (
            "match=any&mouse_activity_count_min=2&url=checkout".into(),
            "cb",
        ),
        ("snapshot_source=web".into(), "dcba"),
        ("snapshot_source=mobile".into(), ""),
        // One is enough, but what is no choice still counts.
        ("match=any".into(), "dcba"),
        ("match=any&click_count_min=2&url=checkout".into(), "cb"),
        ("match=all&click_count_min=2&url=checkout".into(), ""),
        (
            format!(
                "match=any&click_count_min=1&console_text={}",
                encode("ärger")
            ),
            "dba",
        ),
        (
            "match=any&url=checkout&console_errors_min=1&duration_min=5".into(),
            "c",
        ),
        (format!("console_text={}", encode("ärger")), "d"),
        (
            format!("session_ids={}", encode(r#"["a","c","none","it's"]"#)),
            "ca",
        ),
        ("session_ids=%5B%5D".into(), ""),
        ("order=duration".into(), "acbd"),
        ("order=active_seconds".into(), "badc"),
        ("order=click_count&direction=asc".into(), "cdab"),
        ("order=console_error_count".into(), "cdba"),
        ("order=keypress_count".into(), "dcba"),
        ("order=mouse_activity_count".into(), "badc"),
        // Two clicks in three seconds, one in 90, and errors alone. Then without anything.
        ("order=activity_score&direction=asc&limit=1".into(), "a"),
    ];
    for (query, expected) in cases {
        if expected == "!" {
            let answer = s.call(Method::GET, &format!("?{query}"), None).await;
            assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{query}");
            continue;
        }
        let expected: Vec<_> = expected.chars().map(String::from).collect();
        assert_eq!(s.listed(&query).await, expected, "{query}");
    }
}

#[tokio::test]
async fn a_recording_starts_with_its_first_block() {
    let s = setup().await;
    let start = now() - 4 * 24 * 3_600_000;
    s.store(&[
        upload(&s.team, "old", &json!([click(start)])),
        upload(&s.team, "old", &json!([click(now())])),
    ])
    .await;
    // One block is in the last three days, but the recording is older.
    assert_eq!(s.listed("").await, ids(&[]));
    assert_eq!(s.listed("date_from=-5d").await, ids(&["old"]));
    assert_eq!(s.listed("date_from=-5d&date_to=-3d").await, ids(&["old"]));
    let recording = s.get("?date_from=-5d&date_to=-3d").await;
    assert_eq!(recording["results"][0]["block_count"], 2);
}

#[tokio::test]
async fn pages_do_not_repeat_or_skip() {
    let s = setup().await;
    let start = now() - 3_600_000;
    // Many with the same time.
    let uploads: Vec<_> = (0..23)
        .map(|n| {
            upload(
                &s.team,
                &format!("s{n:02}"),
                &json!([click(start + n / 10)]),
            )
        })
        .collect();
    s.store(&uploads).await;
    for order in [
        "order=start_time",
        "order=start_time&direction=asc",
        "order=click_count",
    ] {
        let (mut all, mut next) = (vec![], None);
        loop {
            let after = next.map(|next: String| format!("&after={}", encode(&next)));
            let query = format!("?limit=5&{order}{}", after.unwrap_or_default());
            let page = s.get(&query).await;
            let results = page["results"].as_array().unwrap();
            all.extend(results.iter().map(|r| r["id"].as_str().unwrap().to_owned()));
            next = page["next"].as_str().map(str::to_owned);
            if next.is_none() {
                break;
            }
            if all.len() == 5 {
                // New recordings do not move the pages.
                let time = if order.contains("asc") {
                    start - 1000
                } else {
                    now()
                };
                s.store(&[upload(&s.team, &format!("x{order}"), &json!([click(time)]))])
                    .await;
            }
        }
        let known: Vec<_> = all
            .iter()
            .filter(|id| id.starts_with('s'))
            .cloned()
            .collect();
        let mut sorted = known.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!((known.len(), sorted.len()), (23, 23), "{order}");
    }
}

#[tokio::test]
async fn events_in_the_session() {
    let (s, start) = four().await;
    let event = |session: &str, name: &str, team: &Team| {
        json!({"team_id": team.id, "uuid": Uuid::new_v4(), "event": name, "distinct_id": "x",
            "timestamp": time(start + 1000).format("%Y-%m-%d %H:%M:%S").to_string(),
            "session_id": session})
        .to_string()
    };
    let rows = [
        event("a", "paid", &s.team),
        event("a", "o'clock \\", &s.team),
        event("b", "paid", &s.team),
        event("d", "paid", &s.other),
        event("", "paid", &s.team),
    ];
    let insert = s
        .context
        .clickhouse
        .statement("INSERT INTO events FORMAT JSONEachRow");
    insert.insert(rows.join("\n").into(), None).await.unwrap();
    let listed = async |names: Value| {
        s.listed(&format!("events={}", encode(&names.to_string())))
            .await
    };
    assert_eq!(listed(json!(["paid"])).await, ids(&["b", "a"]));
    assert_eq!(listed(json!(["paid", "o'clock \\"])).await, ids(&["a"]));
    assert_eq!(listed(json!(["nothing"])).await, ids(&[]));
    assert_eq!(listed(json!([])).await, ids(&["d", "c", "b", "a"]));
}

/// Knows what the events of sessions are like: the key of a filter is the ids that fit.
struct Matches;

#[async_trait::async_trait]
impl QueryEngine for Matches {
    async fn run(&self, _: TeamId, request: QueryRequest) -> Result<QueryResponse, ApiError> {
        let filters = request.query["filters"]["properties"].as_array().unwrap();
        assert_eq!(filters.len(), 1);
        let operator = filters[0]["operator"].as_str().unwrap();
        assert!(
            ["exact", "icontains", "is_set"].contains(&operator),
            "{operator}"
        );
        let key = filters[0]["key"].as_str().unwrap();
        let ids = request.query["values"]["ids"].as_array().unwrap();
        let fit = ids
            .iter()
            .filter(|id| key.split(' ').any(|fit| **id == fit));
        Ok(QueryResponse {
            results: fit.map(|id| json!([id])).collect(),
            columns: None,
            types: None,
            has_more: false,
            is_cached: false,
            calculated_at: Utc::now(),
            more: serde_json::Map::new(),
        })
    }
}

#[tokio::test]
async fn properties_of_events() {
    let (mut s, _) = four().await;
    s.context.query = Arc::new(Matches);
    let listed = async |filters: Value, more: &str| {
        let filters = encode(&filters.to_string());
        s.listed(&format!("properties={filters}{more}")).await
    };
    let filter =
        |key: &str, operator: &str| json!({"key": key, "operator": operator, "type": "event"});
    for (filters, expected) in [
        (json!([]), "dcba"),
        (json!([filter("a c", "exact")]), "ca"),
        // One event for each of them, not one for both.
        (
            json!([filter("a c", "exact"), filter("c d", "icontains")]),
            "c",
        ),
        // No event may have it.
        (json!([filter("a c", "is_not")]), "db"),
        (
            json!([filter("a", "not_icontains"), filter("a b", "is_not_set")]),
            "dc",
        ),
        (
            json!([filter("a b c", "exact"), filter("b", "is_not")]),
            "ca",
        ),
    ] {
        let expected: Vec<_> = expected.chars().map(String::from).collect();
        assert_eq!(listed(filters.clone(), "").await, expected, "{filters}");
    }
    // Without the project's filters there is nothing to leave out.
    assert_eq!(s.listed("filter_test_accounts=true").await.len(), 4);
}

#[tokio::test]
async fn one_of_the_filters_is_enough() {
    let (mut s, _) = four().await;
    s.context.query = Arc::new(Matches);
    let filter =
        |key: &str, operator: &str| json!({"key": key, "operator": operator, "type": "event"});
    let listed = async |filters: Value, more: &str| {
        let filters = encode(&filters.to_string());
        s.listed(&format!("match=any&properties={filters}{more}"))
            .await
    };
    for (filters, more, expected) in [
        (
            json!([filter("a", "exact"), filter("c", "exact")]),
            "",
            "ca",
        ),
        (
            json!([filter("a", "exact"), filter("a b", "is_not")]),
            "",
            "dca",
        ),
        // Together with what ClickHouse answers by itself: `b` has two clicks.
        (json!([filter("d", "exact")]), "&click_count_min=2", "db"),
        (json!([filter("none", "exact")]), "&click_count_min=2", "b"),
        (json!([filter("none", "exact")]), "", ""),
        // The length still counts.
        (json!([filter("a b", "exact")]), "&duration_min=5", "a"),
    ] {
        let expected: Vec<_> = expected.chars().map(String::from).collect();
        assert_eq!(listed(filters.clone(), more).await, expected, "{filters}");
    }
}

/// Knows two events: `paid` in `a` and `b`, of which only that in `a` was large.
struct Events;

#[async_trait::async_trait]
impl QueryEngine for Events {
    async fn run(&self, _: TeamId, request: QueryRequest) -> Result<QueryResponse, ApiError> {
        let query = request.query["query"].as_str().unwrap();
        let properties = request.query["filters"]["properties"].as_array().unwrap();
        let found: &[&str] = if query.contains("matchesAction(7)") {
            &["d"]
        } else if query.contains("event = {event}") {
            assert_eq!(request.query["values"]["event"], "paid");
            assert_eq!(properties.len(), 2);
            &["a"]
        } else {
            assert_eq!(properties.len(), 1);
            &["c"]
        };
        Ok(QueryResponse {
            results: found.iter().map(|id| json!([id])).collect(),
            columns: None,
            types: None,
            has_more: false,
            is_cached: false,
            calculated_at: Utc::now(),
            more: serde_json::Map::new(),
        })
    }
}

#[tokio::test]
async fn events_with_their_own_properties() {
    let (mut s, _) = four().await;
    s.context.query = Arc::new(Events);
    let large = json!([{"key": "size", "operator": "gt", "value": 5, "type": "event"},
        {"key": "plan", "operator": "is_not", "value": ["free"], "type": "event"}]);
    let paid = json!({"event": "paid", "properties": large});
    let action = json!({"action": 7, "name": "Signed up"});
    let any = json!({"properties": [{"key": "x", "operator": "is_set", "type": "event"}]});
    for (filters, more, expected) in [
        (json!([paid]), "", "a"),
        (json!([action]), "", "d"),
        (json!([any]), "", "c"),
        (json!([paid, action]), "", ""),
        (json!([paid, action]), "&match=any", "da"),
        (json!([paid, action, any]), "&match=any", "dca"),
    ] {
        let expected: Vec<_> = expected.chars().map(String::from).collect();
        let query = format!("event_filters={}{more}", encode(&filters.to_string()));
        assert_eq!(s.listed(&query).await, expected, "{filters} {more}");
    }
}

#[tokio::test]
async fn filters_against_test_users_are_those_of_the_project() {
    let mut s = setup_with(|team| {
        team.test_account_filters = json!([{"key": "b", "operator": "is_not", "type": "person"}]);
    })
    .await;
    let at = now() - 60_000;
    let one = |id: &str| upload(&s.team, id, &json!([click(at)]));
    let uploads = [one("a"), one("b")];
    s.store(&uploads).await;
    s.context.query = Arc::new(Matches);
    assert_eq!(s.listed("filter_test_accounts=true").await, ids(&["a"]));
    assert_eq!(
        s.listed("filter_test_accounts=false").await,
        ids(&["b", "a"])
    );
}

#[tokio::test]
async fn few_that_fit_among_many() {
    let mut s = setup().await;
    let start = now() - 3_600_000;
    let uploads: Vec<_> = (0..230)
        .map(|n| upload(&s.team, &format!("s{n:03}"), &json!([click(start + n)])))
        .collect();
    s.store(&uploads).await;
    s.context.query = Arc::new(Matches);
    let filter = json!([{"key": "s000 s050 s120 s121 s229", "operator": "exact"}]);
    let filter = encode(&filter.to_string());
    let page = s.get(&format!("?limit=2&properties={filter}")).await;
    let names = |page: &Value| -> Vec<String> {
        let results = page["results"].as_array().unwrap();
        results
            .iter()
            .map(|r| r["id"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(names(&page), ids(&["s229", "s121"]));
    let next = encode(page["next"].as_str().unwrap());
    let page = s
        .get(&format!("?limit=9&properties={filter}&after={next}"))
        .await;
    assert_eq!(names(&page), ids(&["s120", "s050", "s000"]));
    assert_eq!(page["next"], Value::Null);
}

#[tokio::test]
async fn those_of_a_playlist() {
    let (s, _) = four().await;
    let playlist: String = sqlx::query_scalar(
        "WITH list AS (INSERT INTO recording_playlists (team_id, short_id) VALUES ($1, $2)
            RETURNING id, short_id),
         items AS (INSERT INTO recording_playlist_items (playlist_id, session_id)
            SELECT id, session FROM list, unnest(ARRAY['a', 'c', 'gone']) session)
         SELECT short_id FROM list",
    )
    .bind(s.team.id)
    .bind(new_session())
    .fetch_one(&s.context.postgres)
    .await
    .unwrap();
    assert_eq!(
        s.listed(&format!("playlist={playlist}")).await,
        ids(&["c", "a"])
    );
    let least = format!("playlist={playlist}&order=console_error_count&direction=asc&limit=1");
    assert_eq!(s.listed(&least).await, ids(&["a"]));
    // Of another team.
    let path = format!("?playlist={playlist}");
    let auth = format!("Test {}", s.other.id);
    let answer = s
        .call_as(&auth, s.other.id.0, Method::GET, &path, None)
        .await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn persons() {
    let (mut s, _) = four().await;
    s.context.persons = Arc::new(MemoryPersons::default());
    let person = Uuid::new_v4();
    for (team, distinct) in [
        (&s.team, "user-1"),
        (&s.team, "alias"),
        (&s.other, "o'neil\\\n\t\"é"),
    ] {
        sqlx::query(
            "WITH person AS (INSERT INTO persons (team_id, uuid, created_at, properties) \
              VALUES ($1, $2, now(), jsonb_build_object('email', 'ann@example.com')) \
             ON CONFLICT (team_id, uuid) DO UPDATE SET is_identified = true RETURNING id) \
             INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) \
             SELECT $1, $3, id FROM person",
        )
        .bind(team.id)
        .bind(person)
        .bind(distinct)
        .execute(&s.context.postgres)
        .await
        .unwrap();
    }
    assert_eq!(
        s.listed(&format!("person_id={person}")).await,
        ids(&["c", "b", "a"])
    );
    assert_eq!(
        s.listed(&format!("person_id={}", Uuid::new_v4())).await,
        ids(&[])
    );
    let list = s.get("").await;
    // The person of `d` is in the other team.
    assert_eq!(list["results"][0]["person_id"], Value::Null);
    assert_eq!(list["results"][1]["person_id"], json!(person));
    assert_eq!(list["results"][0]["person_name"], Value::Null);
    assert_eq!(list["results"][1]["person_name"], "ann@example.com");
    // More ids than fit in a request.
    sqlx::query(
        "INSERT INTO person_distinct_ids (team_id, distinct_id, person_id) \
         SELECT $1, 'more-' || n, id FROM persons, generate_series(1, 1000) n \
         WHERE team_id = $1 AND uuid = $2",
    )
    .bind(s.team.id)
    .bind(person)
    .execute(&s.context.postgres)
    .await
    .unwrap();
    let answer = s
        .call(Method::GET, &format!("?person_id={person}"), None)
        .await;
    assert_eq!(
        (answer.status, &answer.json()["attr"]),
        (StatusCode::BAD_REQUEST, &json!("person_id"))
    );
}

#[tokio::test]
async fn invalid_input() {
    let s = setup().await;
    let many: Vec<String> = (0..501).map(|n| n.to_string()).collect();
    let many = format!("session_ids={}", encode(&json!(many).to_string()));
    for query in [
        "limit=0",
        "limit=101",
        "limit=x",
        "after=x",
        "after=5",
        "date_from=yesterday",
        "date_to=-5x",
        "duration_min=-1",
        "duration_max=NaN",
        "active_seconds_min=inf",
        "person_id=5",
        "events=paid",
        "events=%5B1%5D",
        "session_ids=a",
        "order=name",
        "direction=up",
        "console_errors_min=-1",
        "unknown=1",
        "playlist=none",
        "playlist=%00",
        "properties=x",
        "properties=%5B1%5D",
        "event_filters=x",
        "event_filters=%5B1%5D",
        "event_filters=%5B%7B%7D%5D",
        "event_filters=%5B%7B%22other%22%3A1%7D%5D",
        "event_filters=%5B%7B%22properties%22%3A%5B1%5D%7D%5D",
        "console_levels=%5B%22debug%22%5D",
        "snapshot_source=tv",
        "hide_viewed=yes",
        "match=some",
        &many,
    ] {
        let answer = s.call(Method::GET, &format!("?{query}"), None).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "{query}");
        assert_eq!(answer.json()["type"], "validation_error", "{query}");
    }
    for query in ["limit=0", "limit=10001", "limit=x", "after=1", "after=1:x"] {
        let answer = s
            .call(Method::GET, &format!("/s/blocks?{query}"), None)
            .await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST, "blocks {query}");
    }
    let answer = s.call(Method::GET, "/s/snapshots?start=x", None).await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    let too_many: Vec<String> = (0..1001).map(|n| n.to_string()).collect();
    for ids in [
        json!([]),
        json!(too_many),
        json!([1]),
        json!("a"),
        Value::Null,
    ] {
        let body = json!({"session_recording_ids": ids});
        let answer = s.call(Method::POST, "/bulk_delete", Some(body)).await;
        assert_eq!(answer.status, StatusCode::BAD_REQUEST);
    }
    let answer = s.call(Method::POST, "/bulk_delete", None).await;
    assert_eq!(answer.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn many_are_deleted_together() {
    let (s, _) = four().await;
    let body = json!({"session_recording_ids": ["a", "c", "c", "none"]});
    let answer = s.call(Method::POST, "/bulk_delete", Some(body)).await;
    assert_eq!(
        (answer.status, answer.json()),
        (StatusCode::OK, json!({"deleted_count": 2}))
    );
    assert_eq!(s.listed("").await, ids(&["d", "b"]));
    assert_eq!(s.jobs.0.lock().unwrap().len(), 1);
    for missing in ["a", "none"] {
        let answer = s.call(Method::DELETE, &format!("/{missing}"), None).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{missing}");
    }
}
