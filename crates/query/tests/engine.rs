//! The engine and the endpoints.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::live::LiveEvent;
use app_core::query::{Freshness, QueryEngine, QueryRequest};
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams};
use app_query::engine::{Engine, Run};
use app_query::execute::{Database, Limits};
use app_query::hogql::parse_query;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{event, insert, person, with};
use http_body_util::BodyExt as _;
use serde_json::{Value, json};
use tower::ServiceExt as _;

/// A context with the real engine and one new team, which `change` can alter.
async fn setup(change: impl FnOnce(&mut Team)) -> (Context, Arc<Engine>, Team) {
    let mut context = common::context().await;
    let mut team = testing::new_team(&context).await;
    change(&mut team);
    let mut teams = testing::teams();
    teams.push(team.clone());
    let teams = FakeTeams(teams.into_iter().map(Arc::new).collect());
    context.auth = Arc::new(FakeAuth(teams.clone()));
    context.teams = Arc::new(teams);
    let engine = Arc::new(Engine::new(
        context.postgres.clone(),
        Database::of(&context),
        context.teams.clone(),
        context.persons.clone(),
        10_000_000,
    ));
    context.query = engine.clone();
    let first = with(
        event(
            team.id,
            "$pageview",
            "u1",
            "2024-03-01 09:00:00",
            json!({"$browser": "Chrome", "price": 5}),
        ),
        json!({"uuid": person(101), "person_id": person(1)}),
    );
    let second = with(
        event(
            team.id,
            "purchase",
            "u2",
            "2024-03-05 09:00:00",
            json!({"$browser": "Safari", "price": 30}),
        ),
        json!({"uuid": person(102), "person_id": person(2), "elements_chain": "button:text=\"Buy\""}),
    );
    insert(&context.clickhouse, "events", &[first, second]).await;
    insert(&context.clickhouse, "persons", &[json!({
        "team_id": team.id, "id": person(1), "properties": "{\"email\":\"one@example.com\"}",
        "is_identified": true, "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0,
    })]).await;
    (context, engine, team)
}

fn hogql(query: &str) -> QueryRequest {
    request(json!({"kind": "HogQLQuery", "query": query}))
}

fn request(query: Value) -> QueryRequest {
    QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::CacheAllowed,
    }
}

fn detail(error: ApiError) -> String {
    match error {
        ApiError::Invalid { detail, .. } => detail,
        other => panic!("{other:?}"),
    }
}

async fn post(
    context: &Context,
    path: &str,
    auth: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let app = app_query::routes()
        .split_for_parts()
        .0
        .with_state(context.clone());
    let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
    if let Some(auth) = auth {
        request = request.header(header::AUTHORIZATION, auth);
    }
    let response = app
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test]
async fn endpoint_runs_hogql() {
    let (context, _, team) = setup(|_| {}).await;
    let path = format!("/api/environments/{}/query/", team.id);
    let auth = format!("Test {} member readonly", team.id);
    let body = |query: &str| json!({"query": {"kind": "HogQLQuery", "query": query}});
    let good = body("SELECT event, timestamp FROM events ORDER BY timestamp");
    let (status, answer) = post(&context, &path, Some(&auth), good.clone()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer["results"],
        json!([
            ["$pageview", "2024-03-01T09:00:00Z"],
            ["purchase", "2024-03-05T09:00:00Z"]
        ])
    );
    assert_eq!(answer["columns"], json!(["event", "timestamp"]));
    assert_eq!(answer["types"][0], json!(["event", "String"]));
    assert_eq!(
        (&answer["hasMore"], &answer["is_cached"]),
        (&json!(false), &json!(false))
    );
    let (_, again) = post(&context, &path, Some(&auth), good.clone()).await;
    assert_eq!(again["is_cached"], true);
    let other = format!("/api/projects/{}/query/", team.id);
    let (_, same) = post(&context, &other, Some(&auth), good.clone()).await;
    assert_eq!(same["results"], answer["results"]);
    let mut forced = good.clone();
    forced["refresh"] = "force_blocking".into();
    assert_eq!(
        post(&context, &path, Some(&auth), forced).await.1["is_cached"],
        false
    );

    let (status, answer) = post(
        &context,
        &path,
        Some(&auth),
        body("SELECT evnt\nFROM events"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        answer["detail"],
        "There is no column `evnt`. (line 1, column 8) Did you mean `event`?"
    );
    assert_eq!(answer["code"], "invalid_hogql");
    let (status, _) = post(
        &context,
        &path,
        Some(&auth),
        json!({"query": {"kind": "Nonsense"}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    for sub in ["", "validate/", "autocomplete/"] {
        let path = format!("{path}{sub}");
        let body = match sub {
            "" => good.clone(),
            _ => json!({"query": "SELECT 1", "position": 0}),
        };
        let nobody = post(&context, &path, None, body.clone()).await.0;
        assert_eq!(nobody, StatusCode::UNAUTHORIZED, "{path}");
        let stranger = post(&context, &path, Some("Test 1"), body).await.0;
        assert_eq!(stranger, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn placeholders() {
    let (_, engine, team) = setup(|team| {
        team.test_account_filters = json!([{"key": "email", "type": "person", "operator": "not_icontains", "value": "@example.com"}]);
    }).await;
    let count = async |query: &str, more: Value, over: Value| {
        let mut node = json!({"kind": "HogQLQuery", "query": query});
        node.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let mut request = request(node);
        request.filters_override = over.get("filters").cloned();
        request.variables_override = over.get("variables").cloned();
        engine
            .run(team.id, request)
            .await
            .map(|answer| answer.results.to_string())
            .unwrap_or_else(detail)
    };
    let all = "SELECT count() FROM events WHERE {filters}";
    let dates = |from: &str, to: &str| json!({"filters": {"dateRange": {"date_from": from, "date_to": to}}});
    let none = || json!({});
    assert_eq!(count(all, none(), none()).await, "[[2]]");
    assert_eq!(
        count(all, dates("2024-03-02", "2024-03-05"), none()).await,
        "[[1]]"
    );
    assert_eq!(
        count(all, dates("2024-03-02", "2024-03-04"), none()).await,
        "[[0]]"
    );
    let over = json!({"filters": {"date_from": "2024-01-01", "date_to": "2024-12-31", "properties": [{"key": "price", "operator": "gt", "value": "9"}]}});
    assert_eq!(
        count(all, dates("2030-01-01", "2030-01-01"), over).await,
        "[[1]]"
    );
    assert_eq!(
        count(
            all,
            json!({"filters": {"filterTestAccounts": true}}),
            none()
        )
        .await,
        "[[1]]"
    );
    // The filter is about events here, though both tables have `properties`.
    let joined =
        "SELECT count() FROM persons p JOIN events event ON event.person_id = p.id WHERE {filters}";
    let chrome = json!({"filters": {"properties": [{"key": "$browser", "value": "Chrome"}, {"type": "hogql", "key": "distinct_id = 'u1'"}]}});
    assert_eq!(count(joined, chrome, none()).await, "[[1]]");
    let range = "SELECT count() FROM events WHERE timestamp >= {filters.dateRange.from} AND timestamp <= {filters.dateRange.to}";
    assert_eq!(count(range, none(), none()).await, "[[2]]");
    assert_eq!(
        count(range, dates("2024-03-02", "2024-03-05"), none()).await,
        "[[1]]"
    );
    let wrong = count(all, dates("soon", "later"), none()).await;
    assert_eq!(wrong, "`soon` is not a date.");

    let variable = |value: Value| json!({"variables": {"1": {"variableId": "1", "code_name": "x", "value": value}}});
    let by = "SELECT count() FROM events WHERE event = {variables.x}";
    assert_eq!(
        count(by, variable(json!("purchase")), none()).await,
        "[[1]]"
    );
    assert_eq!(
        count(
            by,
            variable(json!("purchase")),
            variable(json!("' OR 1 --"))
        )
        .await,
        "[[0]]"
    );
    // The dashboard can have the variable under another id.
    let other = json!({"variables": {"0": {"code_name": "x", "value": "$pageview"}}});
    let name = "SELECT event FROM events WHERE event = {variables.x}";
    assert_eq!(
        count(name, variable(json!("purchase")), other).await,
        "[[\"$pageview\"]]"
    );
    let recursive = json!({"filters": {"properties": [{"type": "hogql", "key": "{filters}"}]}});
    assert!(
        count(all, recursive, none())
            .await
            .contains("A filter cannot have placeholders.")
    );
    let listed = "SELECT count() FROM events WHERE event IN {variables.x}";
    assert_eq!(
        count(listed, variable(json!(["purchase", "$pageview"])), none()).await,
        "[[2]]"
    );
    assert_eq!(
        count(
            "SELECT event FROM events LIMIT {variables.x}",
            variable(json!(0)),
            none()
        )
        .await,
        "[]"
    );
    let missing = count("SELECT {variables.y}", variable(json!(1)), none()).await;
    assert_eq!(
        missing,
        "Nothing is given for `{variables.y}`. (line 1, column 8) Did you mean `variables.x`?"
    );
    assert_eq!(
        count("SELECT {y}", json!({"values": {"y": 7}}), none()).await,
        "[[7]]"
    );
}

/// `{filters(column AS key)}`: the filters are about what the query names.
#[tokio::test]
async fn filters_on_named_columns() {
    let (_, engine, team) = setup(|team| {
        team.test_account_filters = json!([{"key": "email", "type": "person", "operator": "not_icontains", "value": "@example.com"}]);
    }).await;
    let run = async |query: &str, filters: Value, over: Value| {
        let node = json!({"kind": "HogQLQuery", "query": query, "filters": filters});
        let mut request = request(node);
        request.filters_override = Some(over);
        let answer = engine.run(team.id, request).await;
        answer.map_or_else(detail, |answer| answer.results.to_string())
    };
    // u1 came on 1 March with Chrome, u2 on 5 March with Safari.
    let all = "SELECT arraySort(groupArray(distinct_id)) FROM events WHERE \
        {filters(timestamp AS timestamp, properties.$browser AS 'browser', null AS skipped)}";
    let by = |filter: Value| json!({"properties": [filter]});
    let (both, first, second) = (r#"[[["u1","u2"]]]"#, r#"[[["u1"]]]"#, r#"[[["u2"]]]"#);
    for (filters, over, expected) in [
        (json!(null), json!(null), both),
        (json!({}), json!(null), both),
        (
            json!({"dateRange": {"date_from": "2024-03-02", "date_to": "2024-03-05"}}),
            json!(null),
            second,
        ),
        (
            json!({"dateRange": {"date_to": "2024-03-04"}}),
            json!(null),
            first,
        ),
        // The dates of a dashboard win, and its filters are added.
        (
            json!({"dateRange": {"date_from": "2030-01-01", "date_to": "2030-01-01"}}),
            json!({"date_from": "2024-03-01", "date_to": "2024-03-05",
                "properties": [{"key": "browser", "value": "Chrome"}]}),
            first,
        ),
        (
            by(
                json!({"key": "browser", "type": "person", "operator": "icontains", "value": "saf"}),
            ),
            json!(null),
            second,
        ),
        (
            by(json!({"key": "browser", "operator": "is_not", "value": ["Chrome", "Firefox"]})),
            json!(null),
            second,
        ),
        (
            by(json!({"key": "skipped", "value": "x"})),
            json!(null),
            both,
        ),
        (
            by(json!({"key": "plan", "value": "x"})),
            json!(null),
            "The filter on `plan` has no column in `{filters(...)}`.",
        ),
        (
            json!({"filterTestAccounts": true}),
            json!(null),
            "The filter for test accounts on `email` has no column",
        ),
    ] {
        let found = run(all, filters.clone(), over.clone()).await;
        assert!(found.contains(expected), "{filters} {over}: {found}");
    }
    let march = json!({"dateRange": {"date_from": "2024-03-04", "date_to": "2024-03-07"}});
    let before = "SELECT groupArray(distinct_id) FROM events WHERE {filters.previous(timestamp AS timestamp)}";
    assert_eq!(run(before, march.clone(), json!(null)).await, first);
    let undated = "SELECT count() FROM events WHERE {filters(event AS event)}";
    let found = run(undated, march.clone(), json!(null)).await;
    assert!(found.contains("A date range is set"), "{found}");
    // A table that `{filters}` does not know.
    let made =
        "SELECT n FROM (SELECT arrayJoin([1, 2, 3]) AS n) WHERE {filters(n AS size)} ORDER BY n";
    let large = by(json!({"key": "size", "operator": "gt", "value": "1"}));
    assert_eq!(run(made, large, json!(null)).await, "[[2],[3]]");
    // Mistakes in the column are shown at the column.
    let found = run(
        "SELECT 1 FROM events WHERE {filters(tmestamp AS timestamp)}",
        march,
        json!(null),
    )
    .await;
    assert!(
        found.contains("There is no column `tmestamp`. (line 1, column 37)"),
        "{found}"
    );
    // A large expression for many filters is refused before it is copied.
    let large = format!(
        "SELECT 1 FROM events WHERE {{filters([{}] AS plan)}}",
        "1,".repeat(20_000)
    );
    let filters = json!({"properties": vec![json!({"key": "plan", "value": "x"}); 1_000]});
    let found = run(&large, filters, json!(null)).await;
    assert!(found.contains("The query is too large."), "{found}");
}

/// A long query of the kind that people keep on dashboards: how many of those who signed up
/// in the period have bought something 1, 7 and 30 days later. It has many parts of the
/// language together, and is made up.
#[tokio::test]
async fn a_long_query_with_filters_on_a_named_column() {
    let (context, engine, team) = setup(|_| {}).await;
    let at = |name: &str, who: &str, time: &str| event(team.id, name, who, time, json!({}));
    let staff = json!({"$is_identified": true, "email": "s@example.com"});
    let visitor = json!({"$is_identified": false, "email": "a@example.com"});
    insert(
        &context.clickhouse,
        "events",
        &[
            at("signed up", "a", "2024-03-01 09:00:00"),
            event(team.id, "looked", "a", "2024-03-01 10:00:00", visitor),
            at("order placed", "a", "2024-03-01 12:00:00"),
            at("order paid", "a", "2024-03-01 12:05:00"),
            at("signed up", "b", "2024-03-05 09:00:00"),
            at("order placed", "b", "2024-03-10 09:00:00"),
            at("order paid", "b", "2024-03-11 09:00:00"),
            // Never paid.
            at("signed up", "c", "2024-03-12 09:00:00"),
            at("order placed", "c", "2024-03-12 10:00:00"),
            // The first time was before March. A filter on the events would count this one.
            at("signed up", "d", "2024-02-01 09:00:00"),
            at("order placed", "d", "2024-02-01 10:00:00"),
            at("order paid", "d", "2024-02-01 10:05:00"),
            at("signed up", "d", "2024-03-06 09:00:00"),
            at("signed up", "s", "2024-03-02 09:00:00"),
            event(team.id, "looked", "s", "2024-03-02 09:00:00", staff),
        ],
    )
    .await;
    let query = "
        WITH staff AS (
            SELECT distinct_id AS member FROM events
            WHERE properties.$is_identified = true AND properties.email LIKE '%@example.com'
            GROUP BY member
        ), signups AS (
            SELECT distinct_id AS account, min(timestamp) AS joined
            FROM events
            WHERE event = 'signed up' AND distinct_id NOT IN (SELECT member FROM staff)
            GROUP BY distinct_id
            HAVING {filters(joined AS timestamp)}
        ), orders AS (
            SELECT distinct_id AS buyer, min(timestamp) AS first_order,
                countIf(event = 'order paid') > 0 AS has_paid
            FROM events
            WHERE event IN ('order placed', 'order paid')
                AND timestamp >= toDateTime('2024-01-01 00:00:00', 'UTC')
            GROUP BY distinct_id
        ), periods AS (
            SELECT *, arrayJoin([1, 7, 30]) AS d, joined + toIntervalDay(d) AS until FROM signups
        )
        SELECT
            d AS days,
            count() AS accounts,
            countIf(has_paid AND first_order < until) AS buyers,
            round(100 * buyers / nullIf(accounts, 0), 1) AS rate
        FROM periods LEFT JOIN orders ON account = buyer
        WHERE greatest(joined, toDateTime('2024-03-02 00:00:00', 'UTC')) + toIntervalDay(d)
            <= toDateTime('2024-04-05 00:00:00', 'UTC') + INTERVAL 1 DAY
        GROUP BY days
        ORDER BY days";
    let run = async |filters: Value| {
        let node = json!({"kind": "HogQLQuery", "query": query, "filters": filters});
        let answer = engine.run(team.id, request(node)).await;
        answer.map_or_else(detail, |answer| answer.results.to_string())
    };
    // a, b and c. 30 days after c are not over.
    let march = json!({"dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-12"}});
    assert_eq!(run(march).await, "[[1,3,1,33.3],[7,3,2,66.7],[30,2,2,100]]");
    // With d.
    let always = "[[1,4,2,50],[7,4,3,75],[30,3,3,100]]";
    assert_eq!(run(json!(null)).await, always);
    assert_eq!(
        run(json!({"dateRange": {"date_from": "all"}})).await,
        always
    );
}

#[tokio::test]
async fn definitions_and_time_zone_of_the_team() {
    let (context, engine, team) = setup(|team| team.timezone = "Asia/Tokyo".into()).await;
    sqlx::query("INSERT INTO property_definitions (project_id, type, name, property_type) VALUES ($1, 1, 'price', 'Numeric')")
        .bind(team.project_id).execute(&context.postgres).await.unwrap();
    let cohort: i64 = sqlx::query_scalar(
        "INSERT INTO cohorts (project_id, name) VALUES ($1, 'buyers') RETURNING id",
    )
    .bind(team.project_id)
    .fetch_one(&context.postgres)
    .await
    .unwrap();
    sqlx::query("INSERT INTO cohort_calculations (cohort_id, team_id, version) VALUES ($1, $2, 3)")
        .bind(cohort)
        .bind(team.id)
        .execute(&context.postgres)
        .await
        .unwrap();
    insert(
        &context.clickhouse,
        "cohort_members",
        &[
            json!({"team_id": team.id, "cohort_id": cohort, "version": 3, "person_id": person(2)}),
            json!({"team_id": team.id, "cohort_id": cohort, "version": 2, "person_id": person(1)}),
        ],
    )
    .await;
    let query = "SELECT max(properties.price), max(timestamp) FROM events WHERE person_id IN COHORT 'buyers'";
    let answer = engine.run(team.id, hogql(query)).await.unwrap();
    assert_eq!(answer.results, json!([[30, "2024-03-05T18:00:00+09:00"]]));
    let other = engine
        .run(app_core::ids::TeamId(2), hogql(query))
        .await
        .unwrap_err();
    assert_eq!(
        detail(other),
        "There is no cohort 'buyers'. (line 1, column 84)"
    );
}

/// A number is no text, and a person can lack the first one.
#[tokio::test]
async fn persons_have_the_name_that_the_project_chose() {
    let names = json!({"person_display_name_properties": ["seats", "email"]});
    let (context, engine, team) = setup(|team| team.settings = names).await;
    sqlx::query("INSERT INTO property_definitions (project_id, type, name, property_type) VALUES ($1, 2, 'seats', 'Numeric')")
        .bind(team.project_id)
        .execute(&context.postgres)
        .await
        .unwrap();
    insert(&context.clickhouse, "persons", &[json!({
        "team_id": team.id, "id": person(2), "properties": "{\"email\":\"two@example.com\",\"seats\":17}",
        "is_identified": true, "created_at": "2024-01-02 00:00:00", "version": 1, "is_deleted": 0,
    })]).await;
    let events = json!({"kind": "EventsQuery", "after": "all", "select": ["person_display_name"],
        "orderBy": ["timestamp ASC"]});
    let actors = json!({"kind": "ActorsQuery", "select": ["person_display_name"],
        "orderBy": ["created_at ASC"]});
    for query in [events, actors] {
        let answer = engine.run(team.id, request(query)).await.unwrap();
        let rows = answer.results.as_array().unwrap();
        let shown: Vec<_> = rows.iter().map(|row| &row[0]["display_name"]).collect();
        assert_eq!(shown, ["one@example.com", "17"]);
    }
}

#[tokio::test]
async fn sessions_query() {
    let (context, engine, team) = setup(|_| {}).await;
    let one = |name: &str, id: &str, session: &str, time: &str, url: &str| {
        with(
            event(team.id, name, id, time, json!({"$current_url": url})),
            json!({"session_id": session, "person_id": person(1)}),
        )
    };
    let events = [
        one(
            "$pageview",
            "anon",
            "s1",
            "2024-03-01 10:00:00",
            "https://a.com/x",
        ),
        one(
            "$pageview",
            "u1",
            "s1",
            "2024-03-01 10:02:00",
            "https://a.com/y",
        ),
        one(
            "$autocapture",
            "u1",
            "s1",
            "2024-03-01 10:03:00",
            "https://a.com/y",
        ),
        one(
            "$screen",
            "u3",
            "s2",
            "2024-03-02 10:00:00",
            "https://b.com/",
        ),
    ];
    insert(&context.clickhouse, "events", &events).await;
    let run = async |more: Value| {
        let mut node = json!({"kind": "SessionsQuery", "select": ["session_id"],
            "after": "2024-03-01", "before": "2024-03-04"});
        node.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        engine.run(team.id, request(node)).await
    };
    let columns = json!([
        "session_id",
        "distinct_id",
        "$start_timestamp -- Start",
        "$session_duration",
        "$entry_current_url",
        "$pageview_count",
        "$autocapture_count",
        "$screen_count",
        "$num_uniq_urls"
    ]);
    let answer = run(json!({"select": columns})).await.unwrap();
    assert_eq!(answer.columns.as_ref().unwrap().len(), 9);
    assert_eq!(answer.types.as_ref().unwrap().len(), 9);
    assert_eq!(
        answer.results,
        json!([
            [
                "s2",
                "u3",
                "2024-03-02T10:00:00Z",
                0,
                "https://b.com/",
                0,
                0,
                1,
                1
            ],
            [
                "s1",
                "u1",
                "2024-03-01T10:00:00Z",
                180,
                "https://a.com/x",
                2,
                1,
                0,
                2
            ],
        ])
    );
    let of_session =
        json!({"type": "session", "key": "$session_duration", "operator": "gt", "value": 60});
    let of_event =
        json!({"type": "event", "key": "$current_url", "operator": "icontains", "value": "a.com"});
    for (more, expected) in [
        (json!({}), json!([["s2"], ["s1"]])),
        (json!({"limit": 1}), json!([["s2"]])),
        (json!({"limit": 1, "offset": 1}), json!([["s1"]])),
        (
            json!({"orderBy": ["$session_duration DESC"]}),
            json!([["s1"], ["s2"]]),
        ),
        (
            json!({"orderBy": ["$pageview_count -- Pageviews ASC"], "select": ["$pageview_count"]}),
            json!([[0], [2]]),
        ),
        (
            json!({"orderBy": ["$pageview_count DESC"], "limit": 1, "select": ["session_id", "$session_duration"]}),
            json!([["s1", 180]]),
        ),
        (
            json!({"orderBy": ["$pageview_count DESC"], "limit": 1, "offset": 1}),
            json!([["s2"]]),
        ),
        (
            json!({"orderBy": ["$screen_count DESC"], "properties": [of_event]}),
            json!([["s1"]]),
        ),
        (
            json!({"orderBy": ["distinct_id DESC"]}),
            json!([["s2"], ["s1"]]),
        ),
        (json!({"where": ["$pageview_count > 1"]}), json!([["s1"]])),
        (
            json!({"where": ["$pageview_count = 0"], "orderBy": ["$num_uniq_urls ASC"]}),
            json!([["s2"]]),
        ),
        (
            json!({"properties": [{"type": "session", "key": "$pageview_count", "operator": "gt", "value": 1}], "select": ["count()"]}),
            json!([[1]]),
        ),
        (json!({"event": "$screen"}), json!([["s2"]])),
        (json!({"properties": [of_session]}), json!([["s1"]])),
        (json!({"properties": [of_event]}), json!([["s1"]])),
        (
            json!({"properties": [of_session, of_event], "event": "$screen"}),
            json!([]),
        ),
        (json!({"eventProperties": [of_event]}), json!([["s1"]])),
        (json!({"personId": person(2)}), json!([])),
        (json!({"where": ["$session_duration = 0"]}), json!([["s2"]])),
        (json!({"select": ["count()"]}), json!([[2]])),
        (json!({"before": "2024-03-02"}), json!([["s1"]])),
        (json!({"after": "-1h", "before": null}), json!([])),
    ] {
        for stored in [false, true] {
            engine.read_stored_sessions(stored);
            let answer = run(more.clone())
                .await
                .unwrap_or_else(|error| panic!("{more}: {error}"));
            assert_eq!(answer.results, expected, "{more}, stored: {stored}");
        }
    }
    assert!(run(json!({"limit": 1})).await.unwrap().has_more);
    let first = json!({"limit": 1, "orderBy": ["$pageview_count DESC"]});
    assert!(run(first).await.unwrap().has_more);
    for (more, expected) in [
        (json!({"select": []}), "`select` has no columns."),
        (json!({"actionId": "x"}), "`actionId` must be a number."),
        (json!({"orderBy": ["x ="]}), "In `orderBy`, `x =`: "),
    ] {
        let error = detail(run(more.clone()).await.err().unwrap());
        assert!(error.starts_with(expected), "{more}: {error}");
    }
}

/// A page of the newest ones is found without a look at all events, and is the same page.
#[tokio::test]
async fn the_newest_sessions_are_found_first() {
    let (context, engine, team) = setup(|_| {}).await;
    insert(
        &context.clickhouse,
        "persons",
        &[json!({
            "team_id": team.id, "id": person(7), "properties": "{\"plan\":\"pro\"}",
            "is_identified": true, "created_at": "2024-01-02 00:00:00", "version": 1, "is_deleted": 0,
        })],
    )
    .await;
    // 2,500 sessions in 25 days, each of two events: more than are looked at first.
    let sessions = format!(
        "INSERT INTO events (team_id, uuid, event, distinct_id, timestamp, created_at, properties,
             person_id, session_id, version)
         WITH intDiv(number, 2) AS n, toDateTime64('2024-02-01 00:00:00', 6, 'UTC') + n * 864 + (number % 2) * 60 AS at
         SELECT {}, generateUUIDv4(number), if(number % 2 = 0, '$pageview', '$autocapture'), concat('d', toString(n)),
             at, at, concat('{{\"$browser\":\"', if(n % 5 = 0, 'Chrome', 'Safari'), '\"}}'),
             if(n % 3 = 0, toUUID('{}'), toUUID('{}')), concat('n', leftPad(toString(n), 6, '0')), 1
         FROM numbers(5000)",
        team.id,
        person(7),
        person(8),
    );
    context
        .clickhouse
        .statement(sessions)
        .execute()
        .await
        .unwrap();
    // Only its first event is from Chrome, and its last one is the newest of all.
    let long = |time: &str, browser: &str| {
        let row = event(team.id, "other", "long", time, json!({"$browser": browser}));
        with(row, json!({"session_id": "long", "person_id": person(7)}))
    };
    let long = [
        long("2024-02-03 00:00:00", "Chrome"),
        long("2024-02-27 00:00:00", "Safari"),
    ];
    insert(&context.clickhouse, "events", &long).await;
    // The time in its id is weeks before its events, as from a device with a wrong clock.
    let strange = event(
        team.id,
        "other",
        "strange",
        "2024-02-26 12:00:00",
        json!({"$browser": "Chrome"}),
    );
    // 2024-02-05.
    let strange = with(
        strange,
        json!({"session_id": "018d7700-0000-7000-8000-000000000001", "person_id": person(7)}),
    );
    insert(&context.clickhouse, "events", &[strange]).await;

    let chrome =
        json!({"type": "event", "key": "$browser", "value": ["Chrome"], "operator": "exact"});
    let pro = json!({"type": "person", "key": "plan", "value": ["pro"], "operator": "exact"});
    let mut first = vec![];
    for stored in [false, true] {
        engine.read_stored_sessions(stored);
        let mut answers = vec![];
        for (order, filters, offset, limit) in [
            ("$end_timestamp DESC", json!([chrome, pro]), 0, 5),
            ("$end_timestamp DESC", json!([chrome, pro]), 5, 5),
            ("$start_timestamp DESC", json!([chrome, pro]), 0, 5),
            ("$start_timestamp DESC", json!([chrome]), 3, 20),
            ("$end_timestamp ASC", json!([chrome, pro]), 0, 5),
            // More than the first look has.
            ("$end_timestamp DESC", json!([chrome, pro]), 100, 60),
            ("$pageview_count DESC", json!([pro]), 0, 5),
        ] {
            let node = json!({"kind": "SessionsQuery", "select": ["session_id", "$pageview_count", "$autocapture_count"],
                "after": "2024-01-01", "before": "2024-02-28", "orderBy": [order], "properties": filters,
                "offset": offset, "limit": limit});
            let answer = engine.run(team.id, request(node)).await.unwrap();
            let mut rows = answer.results;
            if order.starts_with("$pageview_count") {
                // Which of those with the same number come first is not said.
                for row in rows.as_array_mut().unwrap() {
                    row[0] = Value::Null;
                }
            }
            answers.push((order, offset, rows, answer.has_more));
        }
        if first.is_empty() {
            let ids: Vec<_> = answers[0]
                .2
                .as_array()
                .unwrap()
                .iter()
                .map(|row| &row[0])
                .collect();
            assert_eq!(ids[0], "long");
            assert_eq!(ids[1], "018d7700-0000-7000-8000-000000000001");
            assert_eq!(ids.len(), 5);
            first = answers;
        } else {
            assert_eq!(answers, first);
        }
    }
}

#[tokio::test]
async fn events_query() {
    let (context, engine, team) = setup(|_| {}).await;
    let run = async |more: Value| {
        let mut node = json!({"kind": "EventsQuery", "select": ["event"], "after": "2024-01-01"});
        node.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        engine.run(team.id, request(node)).await
    };
    let table = json!({"kind": "DataTableNode", "source": {"kind": "EventsQuery", "after": "all", "limit": 1,
        "select": ["*", "person", "person_display_name -- Person ", "timestamp"], "orderBy": ["timestamp ASC"]}});
    let answer = engine.run(team.id, request(table)).await.unwrap();
    assert!(answer.has_more);
    let time = "2024-03-01T09:00:00Z";
    assert_eq!(
        answer.results,
        json!([[
            {"uuid": person(101), "event": "$pageview", "properties": {"$browser": "Chrome", "price": 5}, "timestamp": time,
                "distinct_id": "u1", "elements_chain": "", "created_at": time, "person_mode": "full", "team_id": team.id},
            {"uuid": person(1), "properties": {"email": "one@example.com"}, "created_at": "2024-01-01T00:00:00Z", "distinct_id": "u1"},
            {"display_name": "one@example.com", "id": person(1), "distinct_id": "u1"},
            time,
        ]])
    );
    for (more, expected) in [
        (json!({}), json!([["$pageview"], ["purchase"]])),
        (
            json!({"select": ["event", "timestamp"]}),
            json!([["purchase", "2024-03-05T09:00:00Z"], ["$pageview", time]]),
        ),
        (json!({"event": "purchase"}), json!([["purchase"]])),
        (json!({"events": ["purchase", "x"]}), json!([["purchase"]])),
        (
            json!({"where": ["properties.price > 9"]}),
            json!([["purchase"]]),
        ),
        (
            json!({"properties": [{"key": "$browser", "value": ["Chrome"], "operator": "exact"}]}),
            json!([["$pageview"]]),
        ),
        (json!({"personId": person(2)}), json!([["purchase"]])),
        (json!({"before": "2024-03-02"}), json!([["$pageview"]])),
        (
            json!({"before": format!("2024-03-05T09:00:00Z|{}", person(102))}),
            json!([["$pageview"]]),
        ),
        (
            json!({"before": format!("2024-03-05T09:00:00Z|{}", person(103)), "select": ["event", "count()"], "event": "purchase"}),
            json!([["purchase", 1]]),
        ),
        (
            json!({"select": ["count()", "properties.$browser"], "orderBy": ["properties.$browser DESC"]}),
            json!([[1, "Safari"], [1, "Chrome"]]),
        ),
        (
            json!({"select": ["count()"], "where": ["count() > 5"]}),
            json!([]),
        ),
        (json!({"offset": 1}), json!([["purchase"]])),
        (json!({"after": "-24h"}), json!([])),
    ] {
        let answer = run(more.clone())
            .await
            .unwrap_or_else(|error| panic!("{more}: {error}"));
        assert_eq!(answer.results, expected, "{more}");
    }
    for (more, expected) in [
        (
            json!({"select": ["evnt"]}),
            "There is no column `evnt`. Did you mean `event`?",
        ),
        (json!({"where": ["event ="]}), "In `where`, `event =`: "),
        (
            json!({"actionSteps": []}),
            "`actionSteps` is not supported in an EventsQuery.",
        ),
        (json!({"actionId": 3}), "There is no such action."),
        (json!({"actionId": "x"}), "`actionId` must be a number."),
        (
            json!({"personId": "x"}),
            "`personId` must be the uuid of a person.",
        ),
        (json!({"select": []}), "`select` has no columns."),
        (json!({"after": "whenever"}), "`whenever` is not a date."),
    ] {
        let error = detail(run(more.clone()).await.unwrap_err());
        assert!(error.starts_with(expected), "{more}: {error}");
    }
    let action: i64 = sqlx::query_scalar(
        "INSERT INTO actions (project_id, name, steps) \
         VALUES ($1, 'Bought', '[{\"event\": \"purchase\"}]') RETURNING id",
    )
    .bind(team.project_id)
    .fetch_one(&context.postgres)
    .await
    .unwrap();
    for id in [json!(action), json!(action.to_string())] {
        let answer = run(json!({ "actionId": id })).await.unwrap();
        assert_eq!(answer.results, json!([["purchase"]]));
    }
    let person = json!({"select": ["event"], "orderBy": ["person_display_name -- Person DESC"]});
    let answer = run(person).await.unwrap();
    assert_eq!(answer.results, json!([["purchase"], ["$pageview"]]));
    // `dStart` is the start of today, not this time of it.
    let now = chrono::Utc::now().format("%F %T").to_string();
    let today = event(team.id, "today", "u3", &now, json!({}));
    insert(&context.clickhouse, "events", &[today]).await;
    let answer = run(json!({"after": "dStart"})).await.unwrap();
    assert_eq!(answer.results, json!([["today"]]));
    let answer = run(json!({"after": "-1dStart", "before": "-1dEnd"}));
    assert_eq!(answer.await.unwrap().results, json!([]));
}

/// What the page of a group asks. Fewer events are read, with the same result.
#[tokio::test]
async fn events_and_people_of_a_group() {
    let (context, engine, team) = setup(|_| {}).await;
    let time = "2024-04-01 09:00:00";
    let of = |name: &str, id: &str, group: &str, who: u128, version: u32| {
        let mut row = event(team.id, name, id, time, json!({}));
        row["group_0"] = json!(group);
        row["person_id"] = json!(person(who));
        row["version"] = json!(version);
        row
    };
    let sent_first = of("moved", "g1", "acme", 1, 1);
    let mut sent_again = of("moved", "g1", "other", 1, 2);
    sent_again["uuid"] = sent_first["uuid"].clone();
    let events = [
        of("here", "g1", "acme", 1, 1),
        of("elsewhere", "g1", "other", 1, 1),
        of("without", "g1", "", 1, 1),
        of("here", "g2", "acme", 2, 1),
        sent_first,
        sent_again,
    ];
    insert(&context.clickhouse, "events", &events).await;
    let ask = async |query: &str, values: Value| {
        let query = request(json!({"kind": "HogQLQuery", "query": query, "values": values}));
        engine.run(team.id, query).await.unwrap().results
    };
    let events = "SELECT event, distinct_id FROM events WHERE $group_0 = {key}
        AND event != 'purchase' ORDER BY event, distinct_id";
    assert_eq!(
        ask(events, json!({"key": "acme"})).await,
        json!([["here", "g1"], ["here", "g2"]])
    );
    assert_eq!(
        ask(events, json!({"key": "other"})).await,
        json!([["elsewhere", "g1"], ["moved", "g1"]])
    );
    assert_eq!(ask(events, json!({"key": "nobody"})).await, json!([]));
    // The version of an event that counts was at noon.
    let mut early = of("again", "g3", "late", 3, 1);
    let mut noon = of("again", "g3", "late", 3, 2);
    noon["uuid"] = early["uuid"].clone();
    early["timestamp"] = json!("2024-04-01 08:00:00");
    noon["timestamp"] = json!("2024-04-01 12:00:00");
    insert(&context.clickhouse, "events", &[early, noon]).await;
    for (time, found) in [
        ("timestamp < '2024-04-01 10:00:00'", json!([])),
        ("timestamp > '2024-04-01 10:00:00'", json!([["again"]])),
        (
            "'2024-04-01 12:00:00' <= timestamp AND timestamp <= '2024-04-01 12:00:00'",
            json!([["again"]]),
        ),
    ] {
        for who in [
            "$group_0 = {key}".to_owned(),
            format!("person_id = '{}'", person(3)),
        ] {
            let query = format!("SELECT event FROM events WHERE {who} AND {time}");
            assert_eq!(ask(&query, json!({"key": "late"})).await, found, "{query}");
        }
    }
    let names = "SELECT toString(id), properties.email, properties.name FROM persons
        WHERE id IN {ids} ORDER BY id LIMIT 500";
    assert_eq!(
        ask(names, json!({"ids": [person(1), person(77)]})).await,
        json!([[person(1), "one@example.com", null]])
    );
}

/// Asks the same in a way that cannot use the shortcut for one group or person: with an
/// expression in place of the column. Random events, some of them long before the time
/// that is asked for, some sent again later with another time, person or group.
#[tokio::test]
async fn the_shortcut_for_a_group_or_person_changes_no_result() {
    let (context, engine, team) = setup(|_| {}).await;
    let mut state = 20_261_223_u64;
    let mut random = move |below: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % below
    };
    let groups = ["", "acme", "acme gmbh", "globex"];
    let mut events = Vec::new();
    for _ in 0..600 {
        let id = random(24);
        let day = 1 + random(28);
        let mut row = event(
            team.id,
            ["a", "b"][random(2) as usize],
            &format!("d{id}"),
            &format!("2024-05-{day:02} {:02}:30:00", random(24)),
            json!({}),
        );
        row["person_id"] = json!(person(200 + u128::from(id / 2)));
        row["group_0"] = json!(groups[random(4) as usize]);
        if random(4) == 0 {
            // The same event, so of the same day.
            let mut again = row.clone();
            again["version"] = json!(2);
            again["timestamp"] = json!(format!("2024-05-{day:02} {:02}:45:00", random(24)));
            again["group_0"] = json!(groups[random(4) as usize]);
            again["person_id"] = json!(person(200 + u128::from(random(12))));
            events.push(again);
        }
        events.push(row);
    }
    // In several parts, in which the versions of an event are apart.
    for part in events.chunks(150) {
        insert(&context.clickhouse, "events", part).await;
    }
    // Merged: the events of these ids belong to another person than they say. The last
    // one was taken back.
    let overrides: Vec<Value> = [
        (1, 205, 0),
        (4, 205, 0),
        (9, 211, 0),
        (11, 200, 0),
        (13, 201, 1),
    ]
    .iter()
    .map(|(id, into, is_deleted)| {
        json!({"team_id": team.id, "distinct_id": format!("d{id}"), "person_id": person(*into),
                "version": 1, "is_deleted": is_deleted})
    })
    .collect();
    insert(&context.clickhouse, "person_overrides", &overrides).await;
    // Renamed: the second version has another name.
    let names: Vec<Value> = [(1, "Acme"), (2, "Acme Inc")]
        .iter()
        .map(|(version, name)| {
            json!({"team_id": team.id, "type_index": 0, "group_key": "acme",
                "properties": json!({"name": name}).to_string(),
                "created_at": "2024-01-01 00:00:00", "version": version, "is_deleted": 0})
        })
        .collect();
    insert(&context.clickhouse, "groups", &names).await;

    let whole = "timestamp > '2024-04-01'";
    let times = [
        whole,
        "timestamp >= '2024-05-20'",
        "timestamp > '2024-05-10 12:00:00' AND timestamp < '2024-05-12 18:00:00'",
        "timestamp < '2024-05-03'",
        "timestamp > '2024-06-01'",
    ];
    let mut whose: Vec<(String, String)> = groups
        .iter()
        .chain(&["nobody"])
        .map(|key| {
            let fast = format!("$group_0 = '{key}'");
            (fast, format!("concat($group_0, '') = '{key}'"))
        })
        .collect();
    whose.extend((200..212).map(|who| {
        let fast = format!("person_id = '{}'", person(who));
        (fast, format!("toString(person_id) = '{}'", person(who)))
    }));
    let mut found = 0;
    for (fast, slow) in &whose {
        for time in times {
            for (select, end) in [
                (
                    "event, distinct_id, timestamp, uuid, person_id, $group_0",
                    "ORDER BY timestamp, uuid LIMIT 1000",
                ),
                (
                    "toString(person_id) AS person, max(timestamp) AS last, count() AS events",
                    "GROUP BY person ORDER BY last DESC, person LIMIT 500",
                ),
            ] {
                let ask = async |condition: &str| {
                    let query =
                        format!("SELECT {select} FROM events WHERE {condition} AND {time} {end}");
                    engine.run(team.id, hogql(&query)).await.unwrap().results
                };
                let (fast_answer, slow_answer) = tokio::join!(ask(fast), ask(slow));
                assert_eq!(fast_answer, slow_answer, "{fast} AND {time}: {select}");
                found += fast_answer.as_array().unwrap().len();
            }
        }
    }
    assert!(found > 1000, "{found} rows compare too little");
}

/// Small values take many times the memory of their text.
#[tokio::test]
async fn a_page_shows_properties_as_long_as_there_is_room() {
    let (context, engine, team) = setup(|_| {}).await;
    let objects = json!({"a": vec![json!({"": 1}); 100_000]});
    let small = json!({"a": 1});
    let events: Vec<Value> = [&small, &objects, &objects, &small]
        .into_iter()
        .enumerate()
        .map(|(hour, properties)| {
            let time = format!("2024-04-01 0{hour}:00:00");
            event(team.id, "heavy", "u3", &time, properties.clone())
        })
        .collect();
    insert(&context.clickhouse, "events", &events).await;
    let node = json!({"kind": "EventsQuery", "after": "all", "event": "heavy", "select": ["*"],
        "orderBy": ["timestamp ASC"]});
    let answer = engine.run(team.id, request(node)).await.unwrap();
    let rows = answer.results.as_array().unwrap();
    let shown: Vec<_> = rows.iter().map(|row| &row[0]["properties"]).collect();
    let too_large = json!({"$too_large_to_show": true});
    assert!(shown == [&small, &objects, &too_large, &small]);
}

/// The newest days are read first, which must not change what a page has.
#[tokio::test]
async fn pages_of_events_are_the_same_wherever_the_events_are() {
    let (context, engine, team) = setup(|_| {}).await;
    let now = chrono::Utc::now();
    let hours = [1, 2, 23, 25, 49, 24 * 6, 24 * 8, 24 * 9, 24 * 29, 24 * 31];
    let events: Vec<Value> = hours
        .iter()
        .map(|hours| {
            let time = now - chrono::Duration::hours(*hours);
            let time = time.format("%F %T").to_string();
            event(team.id, &format!("h{hours}"), "u3", &time, json!({}))
        })
        .collect();
    insert(&context.clickhouse, "events", &events).await;
    let expected: Vec<String> = hours[..9].iter().map(|hours| format!("h{hours}")).collect();
    for limit in 1..=10 {
        for by_offset in [false, true] {
            let mut found: Vec<String> = vec![];
            let mut before = None;
            loop {
                let mut node = json!({"kind": "EventsQuery", "limit": limit, "after": "-30d",
                    "select": ["event", "timestamp", "uuid"]});
                match &before {
                    _ if by_offset => node["offset"] = json!(found.len()),
                    Some(before) => node["before"] = json!(before),
                    None => {}
                }
                let answer = engine.run(team.id, request(node)).await.unwrap();
                let rows = answer.results.as_array().unwrap().clone();
                found.extend(rows.iter().map(|row| row[0].as_str().unwrap().to_owned()));
                assert_eq!(answer.has_more, found.len() < expected.len(), "{limit}");
                if !answer.has_more {
                    break;
                }
                assert_eq!(rows.len(), limit);
                let last = rows.last().unwrap();
                let text = |index: usize| last[index].as_str().unwrap();
                before = Some(format!("{}|{}", text(1), text(2)));
            }
            assert_eq!(found, expected, "{limit} {by_offset}");
        }
    }
}

/// Counts pairs of numbers, which takes minutes. `mark` makes it unlike others.
fn slow(mark: u32) -> String {
    format!(
        "SELECT count() FROM (SELECT arrayJoin(range(1000000)) AS a) x CROSS JOIN \
         (SELECT arrayJoin(range({mark})) AS b) y WHERE cityHash64(a, b) = 1"
    )
}

async fn running(context: &Context, mark: u32) -> u64 {
    let sql = "SELECT count() FROM system.processes WHERE query LIKE {like:String} AND query NOT LIKE '%processes%'";
    let count = context
        .clickhouse
        .statement(sql)
        .param("like", format!("%range({mark})%"))
        .execute()
        .await
        .unwrap();
    String::from_utf8_lossy(&count).trim().parse().unwrap()
}

async fn wait_for(context: &Context, mark: u32, count: u64) {
    let start = Instant::now();
    while running(context, mark).await != count {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "not {count} after 10 s"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn clickhouse_stops_when_the_caller_leaves() {
    let (context, engine, team) = setup(|_| {}).await;
    let mark = 1_000_003;
    let start = |engine: &Arc<Engine>| {
        let engine = engine.clone();
        tokio::spawn(async move { engine.run(team.id, hogql(&slow(mark))).await })
    };
    let (first, second) = (start(&engine), start(&engine));
    wait_for(&context, mark, 1).await;
    // Both wait for the same query. It goes on for the second one.
    first.abort();
    tokio::time::sleep(Duration::from_millis(500)).await;
    wait_for(&context, mark, 1).await;
    second.abort();
    wait_for(&context, mark, 0).await;
}

/// Over a real connection, which the client closes.
#[tokio::test]
async fn clickhouse_stops_when_the_connection_closes() {
    let (context, _, team) = setup(|_| {}).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = app_query::routes()
        .split_for_parts()
        .0
        .with_state(context.clone());
    tokio::spawn(async move { axum::serve(listener, app).await });
    let mark = 1_000_033;
    let request = reqwest::Client::new()
        .post(format!(
            "http://{address}/api/environments/{}/query/",
            team.id
        ))
        .header("Authorization", format!("Test {}", team.id))
        .header("Content-Type", "application/json")
        .body(json!({"query": {"kind": "HogQLQuery", "query": slow(mark)}}).to_string());
    let request = tokio::spawn(request.send());
    wait_for(&context, mark, 1).await;
    request.abort();
    wait_for(&context, mark, 0).await;
}

/// Like [`slow`], for a property that only the JSON of all properties has.
fn long(mark: u32) -> String {
    format!(
        "SELECT count() FROM (SELECT arrayJoin(range(1000000)) AS a, properties.$insert_id AS id \
         FROM events) x CROSS JOIN (SELECT arrayJoin(range({mark})) AS b) y \
         WHERE cityHash64(a, b) = 1 AND id IS NULL"
    )
}

/// Such queries may take three minutes. Only one of them runs at a time, and nobody else
/// waits for them, not even the person who asked.
#[tokio::test]
async fn long_queries_leave_a_place_for_others() {
    let (context, engine, team) = setup(|_| {}).await;
    let start = |query: String| {
        let engine = engine.clone();
        tokio::spawn(async move { engine.run(team.id, hogql(&query)).await })
    };
    let twenty = async |round: u32| {
        let all = (0..20).map(|number| {
            let engine = engine.clone();
            async move {
                let query = format!("SELECT count() + {} FROM events", round * 100 + number);
                let start = Instant::now();
                engine.run(team.id, hogql(&query)).await.unwrap();
                start.elapsed()
            }
        });
        let times = futures::future::join_all(all).await;
        times.into_iter().max().unwrap()
    };
    let before = twenty(1).await;
    let (first, second) = (1_000_037, 1_000_039);
    let one = start(long(first));
    wait_for(&context, first, 1).await;
    let other = start(long(second));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let meanwhile = twenty(2).await;
    println!("the slowest of 20: {before:?}, and next to a long one {meanwhile:?}");
    assert_eq!(running(&context, first).await, 1);
    assert_eq!(running(&context, second).await, 0);
    assert!(
        meanwhile < before * 5 + Duration::from_secs(3),
        "{meanwhile:?}"
    );
    // Whoever leaves gives the turn to the next one.
    one.abort();
    wait_for(&context, first, 0).await;
    wait_for(&context, second, 1).await;
    other.abort();
    wait_for(&context, second, 0).await;
}

#[tokio::test]
async fn limits_stop_queries() {
    let (context, engine, team) = setup(|_| {}).await;
    let target = engine.target(team.id).await.unwrap();
    let run = async |query: &str, limits: Limits| {
        let run = Run {
            limits,
            ..Run::rows(100)
        };
        let result = engine
            .query(&target, &parse_query(query).unwrap(), &run)
            .await;
        detail(result.err().unwrap().for_author(query))
    };
    let normal = Limits::default();
    let time = Limits {
        timeout: Duration::from_secs(1),
        ..normal
    };
    assert!(
        run(&slow(1_000_007), time)
            .await
            .starts_with("The query took too long.")
    );
    let memory = Limits {
        memory_bytes: 50_000_000,
        ..normal
    };
    let large = "SELECT length(groupArray(a)) FROM (SELECT arrayJoin(range(20000000)) AS a)";
    assert!(
        run(large, memory)
            .await
            .starts_with("The query needs too much memory.")
    );
    // It was tried again with one thread, which needs less.
    let log = "SELECT Settings['max_threads'] FROM system.query_log WHERE event_date >= today() - 1 \
        AND Settings['max_memory_usage'] = '50000000' AND exception_code = 241 \
        AND current_database = currentDatabase() ORDER BY event_time_microseconds DESC LIMIT 2";
    let flush = context.clickhouse.statement("SYSTEM FLUSH LOGS query_log");
    flush.execute().await.unwrap();
    let threads = context.clickhouse.statement(log).execute().await.unwrap();
    assert_eq!(String::from_utf8_lossy(&threads), "1\n2\n");
    let result = Limits {
        result_bytes: 1000,
        ..normal
    };
    assert!(
        run("SELECT arrayJoin(range(5000)) AS a LIMIT 5000", result)
            .await
            .starts_with("The result is too large.")
    );
    let read = Limits {
        read_rows: 1,
        ..normal
    };
    assert!(
        run("SELECT count() FROM events WHERE event != 'x'", read)
            .await
            .starts_with("The query reads too much data.")
    );
    // Errors that only ClickHouse finds are in the words of the query.
    let error = run("SELECT event + [1] AS total FROM events", normal).await;
    assert!(
        error.starts_with("ClickHouse: Illegal types") && !error.contains("team_id"),
        "{error}"
    );
    let error = run("SELECT event, count() FROM events", normal).await;
    assert_eq!(
        error,
        "A column is neither in `GROUP BY` nor inside an aggregate function."
    );
    let long = format!("SELECT '{}'", "x".repeat(100_000));
    assert!(
        run(&long, normal)
            .await
            .starts_with("The texts in this query are too long.")
    );
}

#[tokio::test]
async fn queries_cannot_write() {
    let context = common::context().await;
    for sql in [
        "INSERT INTO cohort_members VALUES (1, 1, 1, generateUUIDv4())",
        "CREATE TABLE evil (a Int8) ENGINE = Memory",
        "TRUNCATE TABLE events",
    ] {
        let result = context
            .clickhouse_read
            .statement(sql)
            .setting("readonly", 0)
            .execute()
            .await;
        assert!(
            matches!(
                result,
                Err(app_core::clickhouse::Error::Rejected { code: 164, .. })
            ),
            "{sql}: {result:?}"
        );
    }
}

/// Other tests use engines of their own, so they do not count here.
#[tokio::test]
async fn two_at_once_and_teams_take_turns() {
    let (context, engine, team) = setup(|_| {}).await;
    let marks: Vec<u32> = (1_000_100..1_000_106).collect();
    let run = |team, mark: u32| {
        let engine = engine.clone();
        tokio::spawn(async move { engine.run(team, hogql(&slow(mark))).await })
    };
    let tasks: Vec<_> = marks.iter().map(|&mark| run(team.id, mark)).collect();
    let started = async || {
        let mut started = Vec::new();
        for (index, mark) in marks.iter().enumerate() {
            if running(&context, *mark).await > 0 {
                started.push(index);
            }
        }
        started
    };
    let start = Instant::now();
    while started().await.len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let other = engine.clone();
    let other = tokio::spawn(async move {
        other
            .run(app_core::ids::TeamId(2), hogql("SELECT 1"))
            .await
            .unwrap()
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let first = started().await;
    assert_eq!(first.len(), 2);
    assert!(!other.is_finished());
    // The first place that gets free is for the team that has none.
    tasks[first[0]].abort();
    assert_eq!(other.await.unwrap().results, json!([[1]]));
    assert!(started().await.len() <= 2);
    tasks.iter().for_each(tokio::task::JoinHandle::abort);
    for mark in marks {
        wait_for(&context, mark, 0).await;
    }
}

/// The next query only starts when ClickHouse has really stopped the one before.
#[tokio::test]
async fn a_place_is_free_when_clickhouse_has_stopped() {
    let (context, engine, team) = setup(|_| {}).await;
    // One block of these takes seconds, and is not interrupted.
    let stubborn = |mark: u32| {
        format!(
            "SELECT sum(length(replaceRegexpAll(repeat('ab', 90000), '(a|b)', toString(a + {mark})))) \
             FROM (SELECT arrayJoin(range(600)) AS a) GROUP BY {mark} > 0"
        )
    };
    let count = async || {
        let sql = "SELECT count() FROM system.processes WHERE query LIKE '%replaceRegexpAll%' AND query NOT LIKE '%processes%'";
        let count = context.clickhouse.statement(sql).execute().await.unwrap();
        String::from_utf8_lossy(&count)
            .trim()
            .parse::<u64>()
            .unwrap()
    };
    let mut most = 0;
    for mark in 0..6 {
        let engine = engine.clone();
        let task = tokio::spawn(async move { engine.run(team.id, hogql(&stubborn(mark))).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        most = most.max(count().await);
        task.abort();
    }
    let start = Instant::now();
    while count().await > 0 && start.elapsed() < Duration::from_secs(20) {
        most = most.max(count().await);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(most <= 2, "{most} at once");
    assert!(most > 0);
}

/// Definitions, cohorts and names of other projects and environments stay out.
#[tokio::test]
async fn others_do_not_matter() {
    let (context, engine, team) = setup(|_| {}).await;
    let stranger = testing::new_team(&context).await;
    let sibling = testing::new_team(&context).await;
    let define = async |project: app_core::ids::ProjectId, table: &str, name: &str| {
        let sql = match table {
            "events" => "INSERT INTO event_definitions (project_id, name) VALUES ($1, $2)",
            _ => {
                "INSERT INTO property_definitions (project_id, type, name, property_type) VALUES ($1, 1, $2, 'Numeric')"
            }
        };
        let sql = sqlx::query(sqlx::AssertSqlSafe(sql));
        sql.bind(project)
            .bind(name)
            .execute(&context.postgres)
            .await
            .unwrap();
    };
    define(stranger.project_id, "properties", "$browser").await;
    define(stranger.project_id, "properties", "zz_secret").await;
    define(stranger.project_id, "events", "zz_secret").await;
    define(team.project_id, "events", "zz_own").await;
    define(team.project_id, "properties", "zz_own").await;
    let browsers = "SELECT properties.$browser AS b FROM events ORDER BY b";
    let answer = engine.run(team.id, hogql(browsers)).await.unwrap();
    assert_eq!(answer.results, json!([["Chrome"], ["Safari"]]));

    // The same cohort is calculated for each environment of the project.
    let cohort: i64 = sqlx::query_scalar(
        "INSERT INTO cohorts (project_id, name) VALUES ($1, 'fans') RETURNING id",
    )
    .bind(team.project_id)
    .fetch_one(&context.postgres)
    .await
    .unwrap();
    for (id, version) in [(sibling.id, 9), (team.id, 4)] {
        sqlx::query(
            "INSERT INTO cohort_calculations (cohort_id, team_id, version) VALUES ($1, $2, $3)",
        )
        .bind(cohort)
        .bind(id)
        .bind(version)
        .execute(&context.postgres)
        .await
        .unwrap();
    }
    let member = |version: u64, id| json!({"team_id": team.id, "cohort_id": cohort, "version": version, "person_id": person(id)});
    insert(
        &context.clickhouse,
        "cohort_members",
        &[member(4, 1), member(9, 2)],
    )
    .await;
    let members = "SELECT count(), any(distinct_id) FROM events WHERE person_id IN COHORT 'fans'";
    let answer = engine.run(team.id, hogql(members)).await.unwrap();
    assert_eq!(answer.results, json!([[1, "u1"]]));

    let path = format!("/api/environments/{}/query/autocomplete/", team.id);
    let auth = format!("Test {}", team.id);
    for text in [
        "SELECT properties.zz",
        "SELECT 1 FROM events WHERE event = 'zz",
    ] {
        let body = json!({"query": text, "position": text.len()});
        let (_, answer) = post(&context, &path, Some(&auth), body).await;
        let labels = answer["suggestions"].as_array().unwrap();
        let labels: Vec<_> = labels.iter().map(|item| &item["label"]).collect();
        assert_eq!(labels, ["zz_own"], "{text}");
    }
}

/// Queries go to the user that cannot write; the other one only stops them.
#[tokio::test]
async fn queries_use_the_client_that_cannot_write() {
    use app_core::clickhouse::{ClickHouse, Config};
    let (context, _, team) = setup(|_| {}).await;
    let nowhere = ClickHouse::new(Config {
        url: "http://127.0.0.1:1".into(),
        database: String::new(),
        user: String::new(),
        password: app_core::config::Hidden(String::new()),
        read_only: false,
    });
    let database = Database {
        read: context.clickhouse_read.clone(),
        control: nowhere.unwrap(),
    };
    let (teams, persons) = (context.teams.clone(), context.persons.clone());
    let engine = Engine::new(context.postgres.clone(), database, teams, persons, 1000);
    let answer = engine
        .run(team.id, hogql("SELECT count() FROM events"))
        .await;
    assert_eq!(answer.unwrap().results, json!([[2]]));
}

#[tokio::test]
async fn previous_period_and_interval() {
    let (_, engine, team) = setup(|_| {}).await;
    let run = async |query: &str, from: Value| {
        let node = json!({"kind": "HogQLQuery", "query": query, "filters": {
            "interval": "week", "dateRange": {"date_from": from, "date_to": "2024-03-07"}}});
        let answer = engine.run(team.id, request(node)).await;
        answer.map_or_else(detail, |answer| answer.results.to_string())
    };
    // u1 was there on 1 March, u2 on 5 March.
    let now = "SELECT groupArray(distinct_id) FROM events WHERE {filters}";
    let before = "SELECT groupArray(distinct_id) FROM events WHERE {filters.previous}";
    let limits = "SELECT groupArray(distinct_id) FROM events WHERE timestamp >= {filters.previous.dateRange.from} AND timestamp < {filters.previous.dateRange.to}";
    assert_eq!(run(now, json!("2024-03-04")).await, r#"[[["u2"]]]"#);
    assert_eq!(run(before, json!("2024-03-04")).await, r#"[[["u1"]]]"#);
    assert_eq!(run(limits, json!("2024-03-04")).await, r#"[[["u1"]]]"#);
    assert_eq!(
        run(before, json!("all")).await,
        "There is no period before all time. (line 1, column 50) Choose a start date."
    );
    assert_eq!(
        run("SELECT {filters.interval}", json!(null)).await,
        r#"[["week"]]"#
    );
}

#[tokio::test]
async fn breakdown_and_compared_period() {
    let (_, engine, team) = setup(|_| {}).await;
    let run = async |query: &str, filters: Value, over: Value| {
        let node = json!({"kind": "HogQLQuery", "query": query, "filters": filters});
        let mut request = request(node);
        request.filters_override = Some(over);
        let answer = engine.run(team.id, request).await;
        answer.map_or_else(detail, |answer| answer.results.to_string())
    };
    let by = "SELECT {filters.breakdown(distinct_id AS 'who', null AS nothing)} AS b, count() FROM events GROUP BY b ORDER BY b";
    let filter =
        |name: &str| json!({"breakdownFilter": {"breakdown": name, "breakdown_type": "event"}});
    let none = json!(null);
    for (filters, over, expected) in [
        (filter("who"), &none, r#"[["u1",1],["u2",1]]"#),
        // One group for all.
        (json!({}), &none, "[[null,2]]"),
        (filter("nothing"), &none, "[[null,2]]"),
        // The dashboard wins.
        (
            filter("nothing"),
            &json!({"breakdown_filter": {"breakdowns": [{"property": "who", "type": "event"}]}}),
            r#"[["u1",1],["u2",1]]"#,
        ),
        (filter("plan"), &none, "has no column for `plan`"),
        (
            json!({"breakdownFilter": {"breakdown": [1], "breakdown_type": "cohort"}}),
            &none,
            "cannot break down by cohorts",
        ),
        (
            json!({"breakdownFilter": {"breakdowns": [{"property": "a"}, {"property": "b"}]}}),
            &none,
            "one breakdown",
        ),
    ] {
        let found = run(by, filters.clone(), over.clone()).await;
        assert!(found.contains(expected), "{filters} {over}: {found}");
    }
    let found = run("SELECT {filters.breakdown}", json!({}), none.clone()).await;
    assert!(found.contains("without columns"), "{found}");
    let week = "SELECT {filters.interval('week')}";
    assert_eq!(run(week, json!({}), none.clone()).await, r#"[["week"]]"#);
    let day = json!({"interval": "day"});
    assert_eq!(run(week, json!({}), day).await, r#"[["day"]]"#);

    // u1 was there on 1 March, u2 on 5 March.
    let before = "SELECT groupArray(distinct_id) FROM events WHERE {filters.previous}";
    let compared = |to: &str| {
        json!({"dateRange": {"date_from": "2024-03-08", "date_to": "2024-03-08"},
            "compareFilter": {"compare": true, "compare_to": to}})
    };
    for (to, expected) in [
        ("-1w", r#"[[["u1"]]]"#),
        ("-3d", r#"[[["u2"]]]"#),
        ("-1y", "[[[]]]"),
        ("soon", "`soon` is not a time to compare with"),
    ] {
        let found = run(before, compared(to), none.clone()).await;
        assert!(found.contains(expected), "{to}: {found}");
    }
}

/// ClickHouse's own `ILIKE` and similar need minutes for this, whatever the limit is.
#[tokio::test]
async fn searching_in_long_texts_is_fast() {
    let (_, engine, team) = setup(|_| {}).await;
    let text = "repeat(repeat('a', 1000), 1000 + n % 2)";
    let part = "repeat('a', 200) || 'B'";
    for search in [
        format!("{text} ILIKE '%' || {part} || '%'"),
        format!("positionCaseInsensitive({text}, {part}) > 0"),
        format!("positionCaseInsensitiveUTF8({text}, {part}) > 0"),
        format!("countSubstringsCaseInsensitive({text}, {part}) > 0"),
        format!("multiSearchAnyCaseInsensitive({text}, [{part}])"),
    ] {
        let query = format!("SELECT countIf({search}) FROM (SELECT arrayJoin(range(100)) AS n)");
        let start = Instant::now();
        let answer = engine.run(team.id, hogql(&query)).await.unwrap();
        assert_eq!(answer.results, json!([[0]]), "{query}");
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "{query}: {:?}",
            start.elapsed()
        );
    }
}

/// The statement is the same for both, but not the answer.
#[tokio::test]
async fn kept_results_fit_the_limit_and_the_time_zone() {
    let (_, engine, team) = setup(|_| {}).await;
    let target = engine.target(team.id).await.unwrap();
    let mut other = target.clone();
    let mut environment = (*other.environment).clone();
    environment.timezone = chrono_tz::Tz::Asia__Tokyo;
    other.environment = Arc::new(environment);
    let numbers = "SELECT arrayJoin(range(500)) AS a";
    let query = async |target, text: &str| {
        engine
            .query(target, &parse_query(text).unwrap(), &Run::rows(100))
            .await
            .unwrap()
    };
    let first = query(&target, numbers).await;
    assert_eq!((first.rows.rows.len(), first.rows.has_more), (100, true));
    let limited = query(&target, &format!("{numbers} LIMIT 101")).await;
    assert_eq!(
        (limited.rows.rows.len(), limited.rows.has_more),
        (101, false)
    );
    assert_eq!(query(&target, numbers).await.rows.rows.len(), 100);
    let times = "SELECT created_at FROM persons";
    query(&target, times).await;
    let there = query(&other, times).await;
    assert_eq!(there.rows.rows, [[json!("2024-01-01T09:00:00+09:00")]]);
}

/// None of these is a fault of the server.
#[tokio::test]
async fn mistakes_are_answered_as_such() {
    let (_, engine, team) = setup(|_| {}).await;
    let mut wrong = Vec::new();
    for (query, expected) in [
        (
            "SELECT 1 FROM events WHERE properties.a",
            "This is a String, not a condition.",
        ),
        (
            "SELECT 1 FROM events WHERE event",
            "This is a String, not a condition.",
        ),
        (
            "SELECT count() FROM events HAVING 'a'",
            "This is a String, not a condition.",
        ),
        (
            "SELECT 1 FROM events WHERE [1]",
            "This is an Array, not a condition.",
        ),
        (
            "SELECT 1 FROM events WHERE arrayElement([[1]], 1)",
            "ClickHouse: ",
        ),
        ("SELECT toIPv4(properties.$browser) FROM events", ""),
        ("SELECT toIPv6(properties.$browser) FROM events", ""),
        ("SELECT tupleElement((1, 2), 7)", "ClickHouse: "),
        ("SELECT arrayReduce('quantile(5)', [1, 2])", ""),
        (
            "SELECT neighbor(event, 1) FROM events",
            "There is no function `neighbor`.",
        ),
        (
            "SELECT runningDifference(1) FROM events",
            "There is no function `runningDifference`.",
        ),
        ("SELECT arrayResize([1], 1000000000)", ""),
        ("SELECT repeat('a', 1000000000)", ""),
        (
            "SELECT toStartOfInterval(timestamp, INTERVAL 0 DAY) FROM events",
            "",
        ),
        ("SELECT accurateCast('x', 'UUID')", "A text cannot be read"),
        (
            "SELECT accurateCast('[1', 'Array(Int8)')",
            "A text cannot be read",
        ),
        ("SELECT unhex(event), char(1, 2), map(1) FROM events", ""),
        ("SELECT dateTrunc('nonsense', timestamp) FROM events", ""),
        ("SELECT formatDateTime(timestamp, '%') FROM events", ""),
        (
            "SELECT event FROM events ORDER BY 1 LIMIT 1 BY arrayJoin([1])",
            "",
        ),
        (
            "SELECT * FROM events e ASOF JOIN persons p ON e.person_id = p.id",
            "",
        ),
        (
            "SELECT sum(1) OVER (ORDER BY event RANGE 1 PRECEDING) FROM events",
            "",
        ),
        ("SELECT quantile(2)(1)", ""),
        ("SELECT topK(0)(event) FROM events", ""),
        ("SELECT windowFunnel(1)(event, 1) FROM events", ""),
        ("SELECT (SELECT event FROM events)", ""),
        ("SELECT 1 IN (SELECT 1, 2)", ""),
        ("SELECT arrayMap((a, b) -> a, [1], [1, 2])", ""),
    ] {
        match engine.run(team.id, hogql(query)).await {
            Ok(_) if expected.is_empty() => {}
            Ok(answer) => wrong.push(format!("{query}: {}", answer.results)),
            Err(ApiError::Invalid { detail, .. }) if detail.starts_with(expected) => {}
            Err(ApiError::Invalid { detail, .. }) => wrong.push(format!("{query}: {detail}")),
            Err(other) => wrong.push(format!("{query}: {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn editor() {
    let (context, _, team) = setup(|_| {}).await;
    for (sql, name) in [
        (
            "INSERT INTO event_definitions (project_id, name) VALUES ($1, $2)",
            "$pageview",
        ),
        (
            "INSERT INTO event_definitions (project_id, name) VALUES ($1, $2)",
            "it's",
        ),
        (
            "INSERT INTO property_definitions (project_id, type, name, property_type) VALUES ($1, 1, $2, 'String')",
            "$browser",
        ),
        (
            "INSERT INTO property_definitions (project_id, type, name) VALUES ($1, 1, $2)",
            "browser size",
        ),
        (
            "INSERT INTO property_definitions (project_id, type, name) VALUES ($1, 2, $2)",
            "email",
        ),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(team.project_id)
            .bind(name)
            .execute(&context.postgres)
            .await
            .unwrap();
    }
    let auth = format!("Test {}", team.id);
    let base = format!("/api/environments/{}/query/", team.id);
    let suggest = async |text: &str| {
        let position = text.split('|').next().unwrap().encode_utf16().count();
        let body = json!({"query": text.replacen('|', "", 1), "position": position});
        let (status, answer) =
            post(&context, &format!("{base}autocomplete/"), Some(&auth), body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let list = answer["suggestions"].as_array().unwrap().clone();
        list.iter()
            .take(3)
            .map(|item| item["insert"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        suggest("SELECT properties.brow| FROM events").await,
        ["$browser", "`browser size`"]
    );
    assert_eq!(
        suggest("SELECT '😀', e.person.properties.| FROM events e").await,
        ["email"]
    );
    assert_eq!(
        suggest("SELECT event FROM sess|").await,
        ["sessions", "session_replay_events"]
    );
    assert_eq!(suggest("SELECT tim| FROM events").await[0], "timestamp");
    assert_eq!(suggest("SELECT countI|").await[..0], [] as [&str; 0]);
    assert_eq!(
        suggest("SELECT quantileEx| FROM events").await[0],
        "quantileExact("
    );
    assert_eq!(
        suggest("SELECT 1 FROM events WHERE event = 'pag|").await,
        ["$pageview'"]
    );
    assert_eq!(
        suggest("SELECT 1 FROM events WHERE event = 'it|'").await,
        ["it\\'s"]
    );
    assert_eq!(suggest("SELECT p.| FROM persons p").await[0], "id");

    let validate = async |body: Value| {
        post(&context, &format!("{base}validate/"), Some(&auth), body)
            .await
            .1
    };
    let good = validate(
        json!({"query": "SELECT event, count() AS n FROM events WHERE {filters} GROUP BY event"}),
    )
    .await;
    assert_eq!(
        good,
        json!({"valid": true, "errors": [], "columns": ["event", "n"]})
    );
    let bad = validate(json!({"query": "SELECT '😀', evnt FROM events"})).await;
    assert_eq!(
        bad["errors"],
        json!([{"message": "There is no column `evnt`.", "suggestion": "Did you mean `event`?", "start": 13, "end": 17}])
    );
    let expression = validate(json!({"query": "properties.a = 1", "expression": true})).await;
    assert_eq!(expression["valid"], true);
}

async fn get(context: &Context, path: &str, auth: Option<&str>) -> (StatusCode, Body) {
    let routes = app_query::routes().split_for_parts().0;
    let mut request = Request::get(path);
    if let Some(auth) = auth {
        request = request.header(header::AUTHORIZATION, auth);
    }
    let request = request.body(Body::empty()).unwrap();
    let response = routes.with_state(context.clone()).oneshot(request);
    let response = response.await.unwrap();
    (response.status(), response.into_body())
}

#[tokio::test]
async fn schema_of_the_editor() {
    let (context, _, team) = setup(|_| {}).await;
    let path = format!("/api/environments/{}/query/schema/", team.id);
    let auth = format!("Test {} member readonly", team.id);
    let (status, body) = get(&context, &path, Some(&auth)).await;
    assert_eq!(status, StatusCode::OK);
    let body = body.collect().await.unwrap().to_bytes();
    let schema: Value = serde_json::from_slice(&body).unwrap();
    let until = app_core::schema::exchange_rates_until().to_string();
    assert_eq!(schema["exchange_rates_until"], until);
    let events = &schema["tables"][0];
    assert_eq!(events["name"], "events");
    let column = |name: &str| {
        let mut columns = events["columns"].as_array().unwrap().iter();
        columns.find(|column| column["name"] == name).unwrap()["type"].clone()
    };
    assert_eq!(
        [column("event"), column("timestamp"), column("properties")],
        ["String", "DateTime", "JSON"]
    );
    assert_eq!(
        events["joins"][0],
        json!({"name": "person", "table": "persons", "group_type_index": null})
    );
    assert_eq!(get(&context, &path, None).await.0, StatusCode::UNAUTHORIZED);
    let stranger = get(&context, &path, Some("Test 1")).await.0;
    assert_eq!(stranger, StatusCode::NOT_FOUND);
}

/// The unit tests of the queue have what it says while something waits.
#[tokio::test]
async fn what_a_query_waits_for() {
    let (context, _, team) = setup(|_| {}).await;
    let path = format!("/api/environments/{}/query/turn/?name=a-name", team.id);
    let auth = format!("Test {} member readonly", team.id);
    let (status, body) = get(&context, &path, Some(&auth)).await;
    assert_eq!(status, StatusCode::OK);
    let body = body.collect().await.unwrap().to_bytes();
    assert_eq!(body, r#"{"waits":null}"#);
    assert_eq!(get(&context, &path, None).await.0, StatusCode::UNAUTHORIZED);
    let stranger = get(&context, &path, Some("Test 1")).await.0;
    assert_eq!(stranger, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn live_events_of_one_team() {
    let (context, _, team) = setup(|_| {}).await;
    let path = format!("/api/projects/{}/live_events/", team.id);
    assert_eq!(get(&context, &path, None).await.0, StatusCode::UNAUTHORIZED);
    let stranger = get(&context, &path, Some("Test 1")).await.0;
    assert_eq!(stranger, StatusCode::NOT_FOUND);
    assert!(context.live.watched().is_empty());

    let auth = format!("Test {}", team.id);
    let filtered = format!("{path}?event=purchase&distinct_id=u1");
    let (status, mut all) = get(&context, &path, Some(&auth)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, mut some) = get(&context, &filtered, Some(&auth)).await;
    // Somebody looks at the other team at the same time.
    let elsewhere = "/api/projects/1/live_events/";
    let (status, mut other) = get(&context, elsewhere, Some("Test 1")).await;
    assert_eq!(status, StatusCode::OK);
    let send = |team_id, event: &str, distinct_id: &str| {
        let event = context.live.hold(LiveEvent {
            team_id,
            uuid: person(1),
            event: event.into(),
            distinct_id: distinct_id.into(),
            timestamp: "2024-03-01T09:00:00Z".parse().unwrap(),
            properties: r#"{"price":5}"#.into(),
        });
        if let Some(event) = event {
            context.live.send(event);
        }
    };
    send(TeamId(1), "purchase", "of the other team");
    send(team.id, "purchase", "u2");
    send(team.id, "purchase", "u1");
    let next = async |body: &mut Body| {
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame()).await;
        let data = frame.unwrap().unwrap().unwrap().into_data().unwrap();
        let text = String::from_utf8(data.to_vec()).unwrap();
        let text = text.strip_prefix("data: ").unwrap();
        serde_json::from_str::<Value>(text).unwrap()
    };
    let first = json!({
        "uuid": person(1), "event": "purchase", "distinct_id": "u2",
        "timestamp": "2024-03-01T09:00:00Z", "properties": {"price": 5},
    });
    assert_eq!(next(&mut all).await, first);
    assert_eq!(next(&mut all).await["distinct_id"], "u1");
    assert_eq!(next(&mut some).await["distinct_id"], "u1");
    assert_eq!(next(&mut other).await["distinct_id"], "of the other team");
    for body in [&mut all, &mut some, &mut other] {
        let more = tokio::time::timeout(Duration::from_millis(100), body.frame()).await;
        assert!(
            more.is_err(),
            "an event of another team, or one that came twice"
        );
    }
    drop((all, some, other));
    assert!(context.live.watched().is_empty());
}

/// A value means what the definition of its variable says, as in PostHog's `variables.py`.
#[tokio::test]
async fn variables_as_the_project_defines_them() {
    let (context, engine, team) = setup(|_| {}).await;
    let define = async |name: &str, kind: &str, default: Value, is_multi: bool| {
        sqlx::query(
            "INSERT INTO query_variables (project_id, name, code_name, type, default_value, is_multi)
             VALUES ($1, $2, $2, $3, $4, $5)",
        )
        .bind(team.project_id)
        .bind(name)
        .bind(kind)
        .bind(default)
        .bind(is_multi)
        .execute(&context.postgres)
        .await
        .unwrap();
    };
    define("several", "List", json!(["purchase"]), true).await;
    define("one", "List", json!("purchase"), false).await;
    define("since", "Date", json!("-1d"), false).await;
    let ask = async |query: &str, name: &str, more: Value| {
        let mut variable = json!({"variableId": "1", "code_name": name});
        variable
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let node = json!({"kind": "HogQLQuery", "query": query, "variables": {"1": variable}});
        let answer = engine.run(team.id, request(node)).await;
        answer
            .map(|answer| answer.results.to_string())
            .unwrap_or_else(detail)
    };
    let several = "SELECT count() FROM events WHERE event IN {variables.several}";
    let both = json!({"value": ["purchase", "$pageview"]});
    for (value, count) in [
        (both, 2),
        (json!({}), 1),
        (json!({"value": null}), 1),
        // From before the variable could have several.
        (json!({"value": "$pageview"}), 1),
        (json!({"value": []}), 0),
        (json!({"value": ["purchase"], "isNull": true}), 0),
    ] {
        let found = ask(several, "several", value.clone()).await;
        assert_eq!(found, format!("[[{count}]]"), "{value}");
    }
    let one = "SELECT count() FROM events WHERE event = {variables.one}";
    for (value, count) in [
        (json!({}), 1),
        // From when it could have several.
        (json!({"value": ["$pageview", "purchase"]}), 1),
        (json!({"value": []}), 0),
        (json!({"isNull": true}), 0),
    ] {
        let found = ask(one, "one", value.clone()).await;
        assert_eq!(found, format!("[[{count}]]"), "{value}");
    }
    let since = "SELECT dateDiff('hour', {variables.since}, now())";
    assert_eq!(ask(since, "since", json!({})).await, "[[24]]");
    assert_eq!(ask(since, "since", json!({"value": "-2h"})).await, "[[2]]");
    let day = "SELECT count() FROM events WHERE timestamp >= {variables.since}";
    let found = ask(day, "since", json!({"value": "2024-03-02"})).await;
    assert_eq!(found, "[[1]]");
    assert_eq!(ask(day, "since", json!({"value": "-1y"})).await, "[[0]]");
}
