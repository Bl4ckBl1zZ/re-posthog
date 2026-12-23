//! Retention, lifecycle, stickiness and paths, with results worked out by hand.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::query::{Freshness, QueryRequest, QueryResponse};
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams};
use app_query::engine::Engine;
use app_query::execute::Database;
use common::{event, insert, person, with};
use serde_json::{Value, json};

struct Server {
    context: Context,
    team: Team,
}

/// An event of person `who`: name, time in UTC, properties.
type Seen<'a> = (u128, &'a str, &'a str, Value);

async fn server(change: impl FnOnce(&mut Team), events: &[Seen<'_>]) -> Server {
    let mut context = common::context().await;
    let mut team = testing::new_team(&context).await;
    team.timezone = "UTC".to_owned();
    team.week_starts_monday = true;
    team.person_properties_current = false;
    change(&mut team);
    let mut teams = testing::teams();
    teams.push(team.clone());
    let teams = FakeTeams(teams.into_iter().map(Arc::new).collect());
    context.auth = Arc::new(FakeAuth(teams.clone()));
    context.teams = Arc::new(teams);
    context.query = Arc::new(Engine::new(
        context.postgres.clone(),
        Database::of(&context),
        context.teams.clone(),
        context.persons.clone(),
        10_000_000,
    ));
    let rows: Vec<Value> = events
        .iter()
        .map(|(who, name, time, properties)| {
            let group = properties["company"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            // Persons were created with their first event in the list.
            let first = events.iter().find(|other| other.0 == *who).unwrap();
            let session = properties["$session_id"].as_str().unwrap_or_default();
            let about = match &properties["$person"] {
                Value::Null => "{}".to_owned(),
                about => about.to_string(),
            };
            let mode = match properties["$process_person_profile"] {
                Value::Bool(false) => "propertyless",
                _ => "full",
            };
            with(
                event(team.id, name, &format!("u{who}"), time, properties.clone()),
                json!({"person_id": person(*who), "group_0": group, "person_created_at": first.2,
                    "session_id": session, "person_properties": about, "person_mode": mode}),
            )
        })
        .collect();
    if !rows.is_empty() {
        insert(&context.clickhouse, "events", &rows).await;
    }
    Server { context, team }
}

impl Server {
    async fn run(&self, query: Value) -> Result<QueryResponse, ApiError> {
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::CacheAllowed,
        };
        self.context.query.run(self.team.id, request).await
    }

    async fn results(&self, query: Value) -> Value {
        match self.run(query.clone()).await {
            Ok(response) => response.results,
            Err(error) => panic!("{query}: {error:?}"),
        }
    }

    /// The results with the filters of a dashboard.
    async fn on_dashboard(&self, query: Value, filters: Value) -> Value {
        let request = QueryRequest {
            query,
            filters_override: Some(filters),
            variables_override: None,
            freshness: Freshness::CacheAllowed,
        };
        let answer = self.context.query.run(self.team.id, request).await;
        answer.unwrap().results
    }

    async fn error(&self, query: Value) -> String {
        match self.run(query.clone()).await {
            Err(ApiError::Invalid { detail, .. }) => detail,
            Err(other) => panic!("{query}: {other:?}"),
            Ok(response) => panic!("{query}: {}", response.results),
        }
    }

    /// The numbers of the persons behind a number of an insight.
    async fn people(&self, source: Value) -> Vec<u128> {
        let query = json!({"kind": "ActorsQuery", "select": ["id"], "source": source});
        let rows = self.results(query).await;
        let number = |row: &Value| {
            let id: uuid::Uuid = row[0].as_str().unwrap().parse().unwrap();
            id.as_u128() - person(0).as_u128()
        };
        rows.as_array().unwrap().iter().map(number).collect()
    }
}

/// The counts of a retention table, a row for each interval.
fn counts(results: &Value) -> Value {
    let row = |row: &Value| -> Value {
        let values = row["values"].as_array().unwrap();
        values.iter().map(|value| value["count"].clone()).collect()
    };
    results.as_array().unwrap().iter().map(row).collect()
}

fn retention(from: &str, to: &str, filter: Value) -> Value {
    json!({"kind": "RetentionQuery", "retentionFilter": filter,
           "dateRange": {"date_from": from, "date_to": to}})
}

fn put(mut query: Value, name: &str, value: Value) -> Value {
    query[name] = value;
    query
}

fn entity(name: &str) -> Value {
    json!({"id": name, "type": "events", "name": name})
}

const A: &str = "$pageview";

/// 1 comes on the 1st, 2nd and 3rd; 2 on the 1st and 3rd; 3 on the 2nd.
fn three_days() -> Vec<Seen<'static>> {
    vec![
        (
            1,
            A,
            "2024-05-01 10:00:00",
            json!({"plan": "pro", "price": 5}),
        ),
        (
            1,
            A,
            "2024-05-02 10:00:00",
            json!({"plan": "pro", "price": 7}),
        ),
        (
            1,
            A,
            "2024-05-02 11:00:00",
            json!({"plan": "free", "price": 1}),
        ),
        (1, A, "2024-05-03 09:00:00", json!({"plan": "pro"})),
        (
            2,
            A,
            "2024-05-01 23:30:00",
            json!({"plan": "free", "price": 10}),
        ),
        (
            2,
            A,
            "2024-05-03 00:30:00",
            json!({"plan": "free", "price": 20}),
        ),
        (3, A, "2024-05-02 12:00:00", json!({})),
    ]
}

#[tokio::test]
async fn retention_by_day() {
    let server = server(|_| {}, &three_days()).await;
    let day = |filter: Value| retention("2024-05-01", "2024-05-03", filter);
    let response = server.run(day(json!({"totalIntervals": 3}))).await.unwrap();
    let results = &response.results;
    assert_eq!(counts(results), json!([[2, 1, 2], [2, 1, 0], [2, 0, 0]]));
    assert_eq!(results[1]["label"], "Day 1");
    assert_eq!(results[1]["date"], "2024-05-02T00:00:00Z");
    assert_eq!(results[1]["values"][2]["label"], "Day 2");
    assert_eq!(results[1]["breakdown_value"], Value::Null);
    assert_eq!(
        response.more["resolved_date_range"],
        json!({"date_from": "2024-05-01T00:00:00Z", "date_to": "2024-05-04T00:00:00Z"})
    );

    for (filter, expected) in [
        // Everyone begins once.
        (
            json!({"totalIntervals": 3, "retentionType": "retention_first_time"}),
            json!([[2, 1, 2], [1, 0, 0], [0, 0, 0]]),
        ),
        // Who comes on day 2 was there on day 1 too.
        (
            json!({"totalIntervals": 3, "cumulative": true}),
            json!([[2, 2, 2], [2, 1, 0], [2, 0, 0]]),
        ),
        // Only person 1 came twice in one day, the 2nd.
        (
            json!({"totalIntervals": 3, "minimumOccurrences": 2}),
            json!([[2, 1, 0], [2, 0, 0], [2, 0, 0]]),
        ),
        // One day after, and the two after that. As in PostHog, always counted from the first
        // day of a person, so 1 and 2 have their returns in the last row too.
        (
            json!({"totalIntervals": 3, "retentionCustomBrackets": [1, 2]}),
            json!([[2, 1, 2], [2, 1, 1], [2, 1, 2]]),
        ),
    ] {
        assert_eq!(
            counts(&server.results(day(filter.clone())).await),
            expected,
            "{filter}"
        );
    }
    let brackets = json!({"totalIntervals": 3, "retentionCustomBrackets": [1, 2]});
    let results = server.results(day(brackets)).await;
    let labels: Vec<&Value> = (0..3).map(|n| &results[0]["values"][n]["label"]).collect();
    assert_eq!(labels, ["Day 0", "Day 1", "Day 2-3"]);
}

#[tokio::test]
async fn retention_first_time_looks_before_the_range() {
    let server = server(
        |_| {},
        &[
            (
                1,
                "signed up",
                "2024-04-01 10:00:00",
                json!({"plan": "free"}),
            ),
            (
                1,
                "signed up",
                "2024-05-01 10:00:00",
                json!({"plan": "pro"}),
            ),
            (1, A, "2024-05-02 10:00:00", json!({})),
            (
                2,
                "signed up",
                "2024-05-01 10:00:00",
                json!({"plan": "pro"}),
            ),
            (2, A, "2024-05-02 10:00:00", json!({})),
            (2, A, "2024-04-02 10:00:00", json!({})),
        ],
    )
    .await;
    let query = |kind: &str, filters: Value| {
        let mut target = entity("signed up");
        target["properties"] = filters;
        retention(
            "2024-05-01",
            "2024-05-02",
            json!({
                "totalIntervals": 2, "retentionType": kind, "targetEntity": target,
                "returningEntity": entity(A),
            }),
        )
    };
    let pro = json!([{"key": "plan", "value": "pro", "type": "event"}]);
    for (kind, filters, expected) in [
        ("retention_recurring", json!([]), json!([[2, 2], [0, 0]])),
        ("retention_first_time", json!([]), json!([[1, 1], [0, 0]])),
        // The first one as pro is in May for both.
        ("retention_first_time", pro.clone(), json!([[2, 2], [0, 0]])),
        // The first one ever of person 1 was not as pro.
        (
            "retention_first_ever_occurrence",
            pro,
            json!([[1, 1], [0, 0]]),
        ),
    ] {
        let results = server.results(query(kind, filters.clone())).await;
        assert_eq!(counts(&results), expected, "{kind} {filters}");
    }
}

#[tokio::test]
async fn retention_breakdowns_and_sums() {
    let server = server(|_| {}, &three_days()).await;
    let day = |filter: Value| retention("2024-05-01", "2024-05-03", filter);
    let filter = || json!({"totalIntervals": 3});
    let named = |results: &Value| -> Vec<(String, Value)> {
        let rows = results.as_array().unwrap();
        rows.chunks(3)
            .map(|rows| {
                let name = rows[0]["breakdown_value"].as_str().unwrap().to_owned();
                (name, counts(&rows.to_vec().into()))
            })
            .collect()
    };
    let by = json!({"breakdown": "plan", "breakdown_type": "event"});
    let results = server
        .results(put(day(filter()), "breakdownFilter", by.clone()))
        .await;
    let free = json!([[1, 0, 1], [1, 0, 0], [1, 0, 0]]);
    let pro = json!([[1, 1, 1], [1, 1, 0], [1, 0, 0]]);
    let none = json!([[0, 0, 0], [1, 0, 0], [0, 0, 0]]);
    assert_eq!(
        named(&results),
        [
            ("free".to_owned(), free.clone()),
            ("pro".to_owned(), pro),
            (String::new(), none)
        ]
    );
    // All but the largest together.
    let one = json!({"breakdowns": [{"property": "plan", "type": "event"}], "breakdown_limit": 1});
    let results = server
        .results(put(day(filter()), "breakdownFilter", one))
        .await;
    let others = json!([[1, 1, 1], [2, 1, 0], [1, 0, 0]]);
    let other = "$$_posthog_breakdown_other_$$".to_owned();
    assert_eq!(
        named(&results),
        [("free".to_owned(), free), (other, others)]
    );

    let source = json!({"kind": "InsightActorsQuery", "interval": 1, "breakdown": ["free"],
        "source": put(day(filter()), "breakdownFilter", by)});
    assert_eq!(server.people(source).await, [1]);

    let sums = |results: &Value| -> Value {
        let row = |row: &Value| -> Value {
            let values = row["values"].as_array().unwrap();
            values
                .iter()
                .map(|value| value["aggregation_value"].clone())
                .collect()
        };
        results.as_array().unwrap().iter().map(row).collect()
    };
    let sum = |kind: &str| json!({"totalIntervals": 3, "aggregationType": kind, "aggregationProperty": "price"});
    let results = server.results(day(sum("sum"))).await;
    assert_eq!(counts(&results), json!([[2, 1, 2], [2, 1, 0], [2, 0, 0]]));
    assert_eq!(
        sums(&results),
        json!([[15.0, 8.0, 20.0], [8.0, 0.0, 0.0], [20.0, 0.0, 0.0]])
    );
    let results = server.results(day(sum("avg"))).await;
    assert_eq!(
        sums(&results),
        json!([[7.5, 8.0, 10.0], [4.0, 0.0, 0.0], [10.0, 0.0, 0.0]])
    );
}

#[tokio::test]
async fn retention_sum_of_another_event() {
    let server = server(
        |_| {},
        &[
            // Before they began, so it does not count.
            (1, "purchase", "2024-05-01 09:00:00", json!({"price": 100})),
            (1, A, "2024-05-01 10:00:00", json!({})),
            (1, "purchase", "2024-05-01 11:00:00", json!({"price": 3})),
            (1, "purchase", "2024-05-02 11:00:00", json!({"price": 4})),
        ],
    )
    .await;
    let results = server
        .results(retention(
            "2024-05-01",
            "2024-05-02",
            json!({
                "totalIntervals": 2, "aggregationType": "sum", "aggregationProperty": "price",
                "targetEntity": entity(A), "returningEntity": entity("purchase"),
            }),
        ))
        .await;
    let first = &results[0]["values"];
    assert_eq!(
        (&first[0]["count"], &first[0]["aggregation_value"]),
        (&json!(1), &json!(3.0))
    );
    assert_eq!(
        (&first[1]["count"], &first[1]["aggregation_value"]),
        (&json!(1), &json!(4.0))
    );
}

#[tokio::test]
async fn retention_persons() {
    let server = server(|_| {}, &three_days()).await;
    insert(&server.context.clickhouse, "persons", &[json!({
        "team_id": server.team.id, "id": person(1), "properties": "{\"email\":\"one@example.com\"}",
        "is_identified": true, "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0,
    })]).await;
    let source = json!({"kind": "InsightActorsQuery", "interval": 0,
        "source": retention("2024-05-01", "2024-05-03", json!({"totalIntervals": 3}))});
    let query = json!({"kind": "ActorsQuery", "source": source, "select": ["person", "appearances"],
        "orderBy": ["length(appearances) DESC", "actor_id"]});
    let response = server.run(query.clone()).await.unwrap();
    let rows = &response.results;
    assert_eq!(rows[0][0]["properties"]["email"], "one@example.com");
    assert_eq!(rows[0][0]["is_identified"], true);
    assert_eq!(rows[0][1], json!([0, 1, 2]));
    // The table of persons does not have this one.
    assert_eq!(
        rows[1],
        json!([{"id": person(2), "is_unresolved": true}, [0, 2]])
    );
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(response.columns.unwrap(), ["person", "appearances"]);
    assert_eq!(response.more["missing_actors_count"], 1);

    let page = server
        .run(put(query.clone(), "limit", json!(1)))
        .await
        .unwrap();
    assert!(page.has_more);
    assert_eq!(page.results.as_array().unwrap().len(), 1);
    let next = put(put(query.clone(), "limit", json!(1)), "offset", json!(1));
    assert_eq!(server.results(next).await[0][0]["id"], json!(person(2)));
    let found = server.results(put(query, "search", json!("ONE@"))).await;
    assert_eq!(found.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn retention_time_zones_and_weeks() {
    // In Berlin the first event is on the 2nd, and the second one too.
    let events = [
        (1, A, "2024-05-01 22:30:00", json!({})),
        (1, A, "2024-05-02 21:30:00", json!({})),
        // Sunday the 5th at 23:00 UTC is Monday in Berlin.
        (1, A, "2024-05-05 23:00:00", json!({})),
    ];
    let berlin = |team: &mut Team| team.timezone = "Europe/Berlin".to_owned();
    let server_berlin = server(berlin, &events).await;
    let day = retention("2024-05-01", "2024-05-03", json!({"totalIntervals": 2}));
    let results = server_berlin.results(day.clone()).await;
    assert_eq!(counts(&results), json!([[0, 0], [1, 0], [0, 0]]));
    assert_eq!(results[1]["date"], "2024-05-02T00:00:00+02:00");
    let week = retention(
        "2024-05-01",
        "2024-05-08",
        json!({"totalIntervals": 2, "period": "Week"}),
    );
    let results = server_berlin.results(week.clone()).await;
    assert_eq!(counts(&results), json!([[1, 1], [1, 0]]));
    assert_eq!(results[0]["date"], "2024-04-29T00:00:00+02:00");

    let server_utc = server(|team| team.week_starts_monday = false, &events).await;
    assert_eq!(
        counts(&server_utc.results(day).await),
        json!([[1, 1], [1, 0], [0, 0]])
    );
    let results = server_utc.results(week).await;
    // Weeks begin on Sunday the 28th and the 5th.
    assert_eq!(counts(&results), json!([[1, 1], [1, 0]]));
    assert_eq!(results[0]["date"], "2024-04-28T00:00:00Z");
}

#[tokio::test]
async fn retention_with_the_change_of_the_clock() {
    // Summer time begins on the 31st: that day has 23 hours.
    let server = server(
        |team| team.timezone = "Europe/Berlin".to_owned(),
        &[
            (1, A, "2024-03-30 23:30:00", json!({})),
            (1, A, "2024-03-31 21:30:00", json!({})),
            (1, A, "2024-03-31 22:30:00", json!({})),
        ],
    )
    .await;
    let results = server
        .results(retention(
            "2024-03-30",
            "2024-04-01",
            json!({"totalIntervals": 3}),
        ))
        .await;
    assert_eq!(counts(&results), json!([[0, 0, 0], [1, 1, 0], [1, 0, 0]]));
    let months = retention(
        "2024-03-01",
        "2024-04-30",
        json!({"totalIntervals": 2, "period": "Month"}),
    );
    let results = server.results(months).await;
    assert_eq!(counts(&results), json!([[1, 1], [1, 0]]));
    assert_eq!(results[1]["date"], "2024-04-01T00:00:00+02:00");
}

#[tokio::test]
async fn retention_in_windows_of_24_hours() {
    let server = server(|_| {}, &three_days()).await;
    let filter = json!({"totalIntervals": 3, "timeWindowMode": "24_hour_windows"});
    let query = retention("2024-05-01", "2024-05-03", filter.clone());
    // Person 1 began at 10:00: 24 and 25 hours later is window 1, and 47 hours is too.
    // Person 2 began at 23:30 and came back 25 changes of the hour later.
    assert_eq!(
        counts(&server.results(query.clone()).await),
        json!([[2, 2, 0], [1, 0, 0], [0, 0, 0]])
    );
    let source = json!({"kind": "InsightActorsQuery", "interval": 0, "source": query});
    assert_eq!(server.people(source).await, [1, 2]);
    let both = put(filter, "cumulative", json!(true));
    let error = server
        .error(retention("2024-05-01", "2024-05-03", both))
        .await;
    assert!(error.contains("24 hour windows"), "{error}");
}

#[tokio::test]
async fn retention_of_groups_with_filters() {
    let server = server(
        |_| {},
        &[
            (
                1,
                A,
                "2024-05-01 10:00:00",
                json!({"company": "a", "plan": "pro"}),
            ),
            (
                2,
                A,
                "2024-05-02 10:00:00",
                json!({"company": "a", "plan": "pro"}),
            ),
            (
                3,
                A,
                "2024-05-01 10:00:00",
                json!({"company": "", "plan": "pro"}),
            ),
            (
                4,
                A,
                "2024-05-01 10:00:00",
                json!({"company": "b", "plan": "free"}),
            ),
        ],
    )
    .await;
    let query = retention("2024-05-01", "2024-05-02", json!({"totalIntervals": 2}));
    let query = put(query, "aggregation_group_type_index", json!(0));
    assert_eq!(
        counts(&server.results(query.clone()).await),
        json!([[2, 1], [1, 0]])
    );
    let query = put(
        query,
        "properties",
        json!([{"key": "plan", "value": ["pro"], "type": "event"}]),
    );
    assert_eq!(
        counts(&server.results(query.clone()).await),
        json!([[1, 1], [1, 0]])
    );
    let source = json!({"kind": "InsightActorsQuery", "interval": 0, "source": query});
    let rows = server
        .results(json!({"kind": "ActorsQuery", "source": source}))
        .await;
    assert_eq!(rows, json!([[{"id": "a", "group_type_index": 0}]]));
}

fn lifecycle(from: &str, to: &str, interval: &str) -> Value {
    json!({"kind": "LifecycleQuery", "interval": interval, "series": [{"kind": "EventsNode", "event": A}],
           "dateRange": {"date_from": from, "date_to": to}})
}

/// The data of each status.
fn statuses(results: &Value) -> Value {
    let mut all = json!({});
    for row in results.as_array().unwrap() {
        all[row["status"].as_str().unwrap()] = row["data"].clone();
    }
    all
}

#[tokio::test]
async fn lifecycle_by_day() {
    let server = server(
        |_| {},
        &[
            // New on the 2nd, there on the 3rd, away on the 4th, back on the 5th.
            (1, A, "2024-05-02 10:00:00", json!({})),
            (1, A, "2024-05-03 10:00:00", json!({})),
            (1, A, "2024-05-05 10:00:00", json!({})),
            // From before: there on the day before the range, and on its first day.
            (2, A, "2024-04-01 10:00:00", json!({})),
            (2, A, "2024-05-01 10:00:00", json!({})),
            (2, A, "2024-05-02 10:00:00", json!({})),
            // Only on the day before the range.
            (3, A, "2024-05-01 10:00:00", json!({})),
            // Events without a person do not count.
            (
                4,
                A,
                "2024-05-02 10:00:00",
                json!({"$process_person_profile": false}),
            ),
        ],
    )
    .await;
    let query = lifecycle("2024-05-02", "2024-05-05", "day");
    let results = server.results(query.clone()).await;
    assert_eq!(
        statuses(&results),
        json!({
            "new": [1.0, 0.0, 0.0, 0.0], "returning": [1.0, 1.0, 0.0, 0.0],
            "resurrecting": [0.0, 0.0, 0.0, 1.0], "dormant": [-1.0, -1.0, -1.0, 0.0],
        })
    );
    let new = &results[0];
    assert_eq!(new["label"], "$pageview - new");
    assert_eq!(new["count"], 1.0);
    assert_eq!(
        new["days"],
        json!(["2024-05-02", "2024-05-03", "2024-05-04", "2024-05-05"])
    );
    assert_eq!(new["labels"][0], "2-May-2024");
    for (day, status, expected) in [
        ("2024-05-02", "new", vec![1]),
        ("2024-05-02", "dormant", vec![3]),
        ("2024-05-03", "dormant", vec![2]),
        ("2024-05-05T00:00:00Z", "resurrecting", vec![1]),
        ("2024-05-04", "new", vec![]),
        ("2024-06-04", "new", vec![]),
    ] {
        let source =
            json!({"kind": "InsightActorsQuery", "day": day, "status": status, "source": query});
        assert_eq!(server.people(source).await, expected, "{day} {status}");
    }
}

#[tokio::test]
async fn lifecycle_in_local_weeks() {
    let events = [
        // Sunday the 5th at 23:00 UTC is Monday the 6th in Berlin.
        (1, A, "2024-05-05 23:00:00", json!({})),
        (1, A, "2024-05-13 10:00:00", json!({})),
    ];
    let berlin = server(|team| team.timezone = "Europe/Berlin".to_owned(), &events).await;
    let query = lifecycle("2024-04-29", "2024-05-19", "week");
    let results = berlin.results(query.clone()).await;
    let found = statuses(&results);
    assert_eq!(
        (&found["new"], &found["returning"]),
        (&json!([0.0, 1.0, 0.0]), &json!([0.0, 0.0, 1.0]))
    );
    assert_eq!(
        results[0]["days"],
        json!(["2024-04-29", "2024-05-06", "2024-05-13"])
    );
    assert_eq!(results[0]["labels"][0], "29-Apr – 5-May");
    let utc = server(|_| {}, &events).await;
    let found = statuses(&utc.results(query).await);
    assert_eq!(
        (&found["new"], &found["returning"]),
        (&json!([1.0, 0.0, 0.0]), &json!([0.0, 0.0, 0.0]))
    );
    assert_eq!(found["resurrecting"], json!([0.0, 0.0, 1.0]));
    assert_eq!(found["dormant"], json!([0.0, -1.0, 0.0]));
}

#[tokio::test]
async fn lifecycle_by_hour() {
    let server = server(
        |_| {},
        &[
            (1, A, "2024-05-02 10:10:00", json!({})),
            (1, A, "2024-05-02 11:50:00", json!({})),
        ],
    )
    .await;
    let query = lifecycle("2024-05-02T10:00:00", "2024-05-02T12:30:00", "hour");
    let results = server.results(query).await;
    assert_eq!(
        statuses(&results),
        json!({
            "new": [1.0, 0.0, 0.0], "returning": [0.0, 1.0, 0.0],
            "resurrecting": [0.0, 0.0, 0.0], "dormant": [0.0, 0.0, -1.0],
        })
    );
    assert_eq!(results[0]["days"][2], "2024-05-02 12:00:00");
    assert_eq!(results[0]["labels"][2], "2-May 12:00");
}

fn stickiness(from: &str, to: &str) -> Value {
    json!({"kind": "StickinessQuery", "series": [{"kind": "EventsNode", "event": A, "custom_name": "Views"}],
           "interval": "day", "dateRange": {"date_from": from, "date_to": to}})
}

#[tokio::test]
async fn stickiness_by_day() {
    let server = server(|_| {}, &three_days()).await;
    let query = stickiness("2024-05-01", "2024-05-03");
    // Person 3 on one day, 2 on two, 1 on three.
    let results = server.results(query.clone()).await;
    assert_eq!(
        results,
        json!([{
            "count": 3, "data": [1, 1, 1], "days": [1, 2, 3], "order": 0, "custom_name": "Views",
            "label": "$pageview", "labels": ["1 day", "2 days", "3 days"],
        }])
    );
    let more = put(
        query.clone(),
        "stickinessFilter",
        json!({"computedAs": "cumulative"}),
    );
    let results = server.results(more.clone()).await;
    assert_eq!(
        (&results[0]["data"], &results[0]["count"]),
        (&json!([3, 2, 1]), &json!(3))
    );
    assert_eq!(results[0]["labels"][1], "2 days or more");
    // Only days with two events: the 2nd of person 1.
    let twice = json!({"stickinessCriteria": {"operator": "gte", "value": 2}});
    let results = server
        .results(put(query.clone(), "stickinessFilter", twice))
        .await;
    assert_eq!(results[0]["data"], json!([1, 0, 0]));
    // Two days at a time, back from the end: the 2nd and 3rd, and the 1st.
    let results = server
        .results(put(query.clone(), "intervalCount", json!(2)))
        .await;
    assert_eq!(results[0]["data"], json!([1, 2]));
    // Wednesday the 1st and Friday the 3rd.
    let range = json!({"date_from": "2024-05-01", "date_to": "2024-05-03", "daysOfWeek": [3, 5]});
    let results = server.results(put(query.clone(), "dateRange", range)).await;
    assert_eq!(results[0]["data"], json!([0, 2, 0]));

    let source = |query: &Value, day: i64| json!({"kind": "StickinessActorsQuery", "day": day, "source": query});
    assert_eq!(server.people(source(&query, 2)).await, [2]);
    assert_eq!(server.people(source(&more, 2)).await, [1, 2]);
}

#[tokio::test]
async fn stickiness_of_pairs_of_days_before() {
    let days = [(1, 28), (1, 29), (2, 29), (2, 30), (3, 28), (3, 29)];
    let times = days.map(|(person, day)| (person, format!("2024-04-{day} 12:00:00")));
    let events = times
        .each_ref()
        .map(|(person, time)| (*person, A, time.as_str(), json!({})));
    let server = server(|_| {}, &events).await;
    let mut query = stickiness("2024-05-01", "2024-05-03");
    query["intervalCount"] = json!(2);
    query["compareFilter"] = json!({"compare": true});
    // The pairs are counted back from the 3rd of May, also for the days before: the 28th
    // and the 29th are together, and the 30th is with the 1st.
    let results = server.results(query.clone()).await;
    assert_eq!(results[1]["compare_label"], "previous");
    assert_eq!(results[1]["data"], json!([2, 1]));
    let source = |day: i64| json!({"kind": "StickinessActorsQuery", "day": day, "compare": "previous", "source": query});
    assert_eq!(server.people(source(2)).await, [2]);
}

#[tokio::test]
async fn lifecycle_without_an_interval() {
    let server = server(|_| {}, &[(1, A, "2024-05-02 10:10:00", json!({}))]).await;
    // The month begins before the range, and exact dates leave it out.
    let mut query = lifecycle("2024-05-02T10:00:00", "2024-05-02T12:30:00", "month");
    query["dateRange"]["explicitDate"] = json!(true);
    assert_eq!(server.results(query).await, json!([]));
}

/// More equal edges than are read at first: the names decide which ones are shown.
#[tokio::test]
async fn paths_with_thousands_of_equal_edges() {
    let pages: Vec<(u128, String, Value)> = (0..5100)
        .flat_map(|who: u128| {
            let page = |minute, url: String| {
                (
                    who,
                    format!("2024-05-01 10:0{minute}:00"),
                    json!({"$current_url": url}),
                )
            };
            [
                page(0, format!("/from-{who:04}")),
                page(1, format!("/to-{who:04}")),
            ]
        })
        .collect();
    let events: Vec<_> = pages
        .iter()
        .map(|(who, time, about)| (*who, A, time.as_str(), about.clone()))
        .collect();
    let server = server(|_| {}, &events).await;
    let query = json!({"kind": "PathsQuery", "pathsFilter": {"edgeLimit": 3},
        "dateRange": {"date_from": "2024-05-01", "date_to": "2024-05-02"}});
    let results = server.results(query).await;
    let sources: Vec<_> = results
        .as_array()
        .unwrap()
        .iter()
        .map(|edge| &edge["source"])
        .collect();
    assert_eq!(sources, ["1_/from-0000", "1_/from-0001", "1_/from-0002"]);
}

#[tokio::test]
async fn paths_begin_with_the_whole_day() {
    let server = server(|_| {}, &walks()).await;
    let paths = |from: &str| {
        json!({"kind": "PathsQuery", "pathsFilter": {},
               "dateRange": {"date_from": from, "date_to": "2024-05-01T23:00:00", "explicitDate": true}})
    };
    let all = server.results(paths("2024-05-01T00:00:00")).await;
    assert!(!all.as_array().unwrap().is_empty());
    assert_eq!(server.results(paths("2024-05-01T22:30:00")).await, all);
}

#[tokio::test]
async fn stickiness_compared_in_a_time_zone() {
    let server = server(
        |team| team.timezone = "America/New_York".to_owned(),
        &[
            // The 1st and the 2nd in UTC, but only the 1st in New York.
            (1, A, "2024-05-01 20:00:00", json!({})),
            (1, A, "2024-05-02 03:00:00", json!({})),
            // The 2nd and the 3rd at its first minute.
            (2, A, "2024-05-02 12:00:00", json!({})),
            (2, A, "2024-05-03 03:59:00", json!({})),
            // The two days before.
            (3, A, "2024-04-29 12:00:00", json!({})),
            (3, A, "2024-05-01 03:59:59", json!({})),
        ],
    )
    .await;
    let query = put(
        stickiness("2024-05-01", "2024-05-02"),
        "compareFilter",
        json!({"compare": true}),
    );
    let results = server.results(query.clone()).await;
    let found = |n: usize| {
        (
            results[n]["compare_label"].clone(),
            results[n]["data"].clone(),
        )
    };
    assert_eq!(found(0), (json!("current"), json!([2, 0])));
    assert_eq!(found(1), (json!("previous"), json!([0, 1])));
    let source =
        json!({"kind": "InsightActorsQuery", "day": 2, "compare": "previous", "source": query});
    assert_eq!(server.people(source).await, [3]);
    let week = put(
        query,
        "compareFilter",
        json!({"compare": true, "compare_to": "-1w"}),
    );
    assert_eq!(server.results(week).await[1]["data"], json!([0, 0]));
}

fn url(path: &str) -> Value {
    json!({"$current_url": path})
}

fn paths(filter: Value) -> Value {
    json!({"kind": "PathsQuery", "pathsFilter": filter,
           "dateRange": {"date_from": "2024-05-01", "date_to": "2024-05-02"}})
}

/// `source target value milliseconds` for each edge.
fn edges(results: &Value) -> Vec<String> {
    let edge = |edge: &Value| {
        let text = |name: &str| edge[name].as_str().unwrap().to_owned();
        let time = edge["average_conversion_time"].as_f64().unwrap();
        format!(
            "{} {} {} {time}",
            text("source"),
            text("target"),
            edge["value"]
        )
    };
    results.as_array().unwrap().iter().map(edge).collect()
}

fn walks() -> Vec<Seen<'static>> {
    vec![
        (1, A, "2024-05-01 10:00:00", url("/")),
        (1, A, "2024-05-01 10:00:10", url("/a/?x=1")),
        // Again: the last one counts.
        (1, A, "2024-05-01 10:00:20", url("/a/?x=1")),
        (1, "clicked", "2024-05-01 10:00:50", json!({})),
        // Half an hour later is a new path.
        (1, A, "2024-05-01 10:30:50", url("/")),
        (1, A, "2024-05-01 10:31:00", url("/b")),
        (2, A, "2024-05-01 10:00:00", url("/")),
        (2, A, "2024-05-01 10:00:20", url("/b")),
        (
            2,
            "$screen",
            "2024-05-01 10:00:30",
            json!({"$screen_name": "Home"}),
        ),
        (2, "$feature_flag_called", "2024-05-01 10:00:40", json!({})),
    ]
}

#[tokio::test]
async fn paths_and_their_limits() {
    let server = server(|_| {}, &walks()).await;
    for (filter, expected) in [
        (
            json!({}),
            vec![
                "1_/ 2_/b 2 15000",
                "1_/ 2_/a/?x=1 1 20000",
                "2_/a/?x=1 3_clicked 1 30000",
                "2_/b 3_Home 1 10000",
            ],
        ),
        (
            json!({"includeEventTypes": ["$pageview"]}),
            vec!["1_/ 2_/b 2 15000", "1_/ 2_/a/?x=1 1 20000"],
        ),
        (
            json!({"includeEventTypes": ["$pageview"], "excludeEvents": ["/a?x=1", "/b"]}),
            vec!["1_/ 2_/a/?x=1 1 20000"],
        ),
        (
            json!({"includeEventTypes": ["$pageview"], "stripQueryString": true, "excludeEvents": ["/b"]}),
            vec!["1_/ 2_/a 1 20000"],
        ),
        (
            json!({"includeEventTypes": ["custom_event", "$screen"]}),
            vec![],
        ),
        (
            json!({"stepLimit": 2, "minEdgeWeight": 2}),
            vec!["1_/ 2_/b 2 15000"],
        ),
        (
            json!({"stepLimit": 2, "maxEdgeWeight": 1}),
            vec!["1_/ 2_/a/?x=1 1 20000"],
        ),
        // The step to the screen is found, but not the way there.
        (json!({"edgeLimit": 1}), vec!["1_/ 2_/b 2 15000"]),
        (json!({"startPoint": "/b"}), vec!["1_/b 2_Home 1 10000"]),
        (
            json!({"startPoint": "/a/?x=1"}),
            vec!["1_/a/?x=1 2_clicked 1 30000"],
        ),
        (json!({"endPoint": "/b/"}), vec!["1_/ 2_/b 2 15000"]),
        (
            json!({"endPoint": "Home", "stepLimit": 2}),
            vec!["1_/b 2_Home 1 10000"],
        ),
        (
            json!({"startPoint": "/", "endPoint": "Home"}),
            vec!["1_/ 2_/b 1 20000", "2_/b 3_Home 1 10000"],
        ),
        (
            json!({"startPoint": "/", "endPoint": "Home", "stepLimit": 2}),
            vec!["1_/ 2_... 1 20000", "2_... 3_Home 1 10000"],
        ),
        (
            json!({"includeEventTypes": ["$pageview"], "pathGroupings": ["/a*", "/b"]}),
            vec!["1_/ 2_/b 2 15000", "1_/ 2_/a* 1 20000"],
        ),
        (
            json!({"includeEventTypes": ["$pageview"],
                "localPathCleaningFilters": [{"regex": "/[ab].*", "alias": "/page"}]}),
            vec!["1_/ 2_/page 3 16666.666666666664"],
        ),
        (
            json!({"includeEventTypes": ["hogql"], "pathsHogQLExpression": "upper(event)", "stepLimit": 3}),
            vec![
                "1_$PAGEVIEW 2_CLICKED 1 30000",
                "1_$PAGEVIEW 2_$SCREEN 1 10000",
            ],
        ),
    ] {
        let mut found = edges(&server.results(paths(filter.clone())).await);
        let mut expected: Vec<String> = expected.into_iter().map(str::to_owned).collect();
        if filter.get("pathsHogQLExpression").is_some() {
            found.sort();
            expected.sort();
        }
        assert_eq!(found, expected, "{filter}");
    }
}

/// Person 1 did all steps, 2 left after the cart, and 3 only looked.
fn shoppers() -> Vec<Seen<'static>> {
    vec![
        (1, "news", "2024-05-01 09:00:00", json!({})),
        (1, "view", "2024-05-01 10:00:00", json!({})),
        (1, "help", "2024-05-01 10:00:10", json!({})),
        // More than half an hour later: still the same path, since the funnel has a day.
        (1, "cart", "2024-05-01 12:00:10", json!({})),
        (1, "buy", "2024-05-01 12:00:20", json!({})),
        (1, "bye", "2024-05-01 12:01:20", json!({})),
        (2, "view", "2024-05-01 10:00:00", json!({})),
        (2, "cart", "2024-05-01 10:00:20", json!({})),
        (2, "help", "2024-05-01 10:00:30", json!({})),
        (2, "help", "2024-05-02 11:00:00", json!({})),
        (2, "news", "2024-05-02 11:00:05", json!({})),
        (3, "view", "2024-05-01 10:00:00", json!({})),
        (3, "help", "2024-05-01 10:00:01", json!({})),
    ]
}

#[tokio::test]
async fn paths_of_a_funnel() {
    let server = server(|_| {}, &shoppers()).await;
    let steps: Vec<Value> = ["view", "cart", "buy"]
        .iter()
        .map(|event| json!({"kind": "EventsNode", "event": event}))
        .collect();
    let funnel = json!({"kind": "FunnelsQuery", "series": steps,
        "dateRange": {"date_from": "2024-05-01", "date_to": "2024-05-02"},
        "funnelsFilter": {"funnelWindowInterval": 1, "funnelWindowIntervalUnit": "day"}});
    let query = |kind: &str, step: i64| {
        let of = json!({"funnelPathType": kind, "funnelStep": step, "funnelSource": funnel});
        put(paths(json!({})), "funnelPathsFilter", of)
    };
    for (kind, step, expected) in [
        (
            "funnel_path_after_step",
            2,
            vec![
                "1_cart 2_buy 1 10000",
                "1_cart 2_help 1 10000",
                // After a break of more than a day.
                "1_help 2_news 1 5000",
                "2_buy 3_bye 1 60000",
            ],
        ),
        (
            "funnel_path_before_step",
            2,
            vec![
                "1_news 2_view 1 3600000",
                "1_view 2_cart 1 20000",
                "2_view 3_help 1 10000",
                "3_help 4_cart 1 7200000",
            ],
        ),
        (
            "funnel_path_between_steps",
            2,
            vec![
                "1_view 2_cart 1 20000",
                "1_view 2_help 1 10000",
                "2_help 3_cart 1 7200000",
            ],
        ),
        ("funnel_path_between_steps", 3, vec!["1_cart 2_buy 1 10000"]),
        // Person 2 had a day to buy, and what they did after that is their path.
        ("funnel_path_after_step", -3, vec!["1_help 2_news 1 5000"]),
        ("funnel_path_before_step", -2, vec![]),
        ("funnel_path_before_step", -3, vec!["1_view 2_cart 1 20000"]),
    ] {
        let results = server.results(query(kind, step)).await;
        assert_eq!(edges(&results), expected, "{kind} {step}");
    }
    let mut after = query("funnel_path_after_step", 2);
    after["pathsFilter"] = json!({"pathStartKey": "1_cart", "pathEndKey": "2_help"});
    let source = json!({"kind": "InsightActorsQuery", "source": after});
    assert_eq!(server.people(source).await, [2]);
    after["pathsFilter"] = json!({"pathDropoffKey": "3_bye"});
    let source = json!({"kind": "InsightActorsQuery", "source": after});
    assert_eq!(server.people(source).await, [1]);

    let first = query("funnel_path_between_steps", 1);
    assert_eq!(
        server.error(first).await,
        "There is no step before the first one."
    );
    let error = server.error(query("sideways", 2)).await;
    assert_eq!(error, "There is no such `funnelPathType`.");
    let error = server.error(query("funnel_path_after_step", 9)).await;
    assert_eq!(error, "The funnel does not have this step.");
}

/// Some events belong to no visit, and so to no path.
#[tokio::test]
async fn paths_of_a_funnel_of_something_else() {
    let visit = |name: &str| json!({"visit": name});
    let seen: Vec<Seen<'static>> = vec![
        (1, "view", "2024-05-01 10:00:00", visit("a")),
        (1, "cart", "2024-05-01 10:00:20", visit("a")),
        (1, "buy", "2024-05-01 10:00:30", visit("a")),
        (2, "view", "2024-05-01 10:00:00", visit("b")),
        (2, "cart", "2024-05-01 10:00:10", json!({})),
        (2, "help", "2024-05-01 10:00:20", visit("")),
        (2, "help", "2024-05-01 10:00:25", json!({"visit": null})),
        // The path of a person goes on in the next visit, from its own step on.
        (3, "view", "2024-05-01 11:00:00", visit("c")),
        (3, "early", "2024-05-01 11:00:05", visit("d")),
        (3, "cart", "2024-05-01 11:00:10", visit("c")),
        (3, "view", "2024-05-01 11:00:20", visit("d")),
        (3, "help", "2024-05-01 11:00:30", visit("d")),
    ];
    let server = server(|_| {}, &seen).await;
    let steps = ["view", "cart"].map(|event| json!({"kind": "EventsNode", "event": event}));
    let funnel = json!({"kind": "FunnelsQuery", "series": steps,
        "dateRange": {"date_from": "2024-05-01", "date_to": "2024-05-02"},
        "funnelsFilter": {"funnelAggregateByHogQL": "properties.visit"}});
    let of = json!({"funnelPathType": "funnel_path_after_step", "funnelStep": 1, "funnelSource": funnel});
    let query = put(paths(json!({})), "funnelPathsFilter", of);
    let mut found = edges(&server.results(query).await);
    found.sort();
    let expected = [
        "1_view 2_cart 2 15000",
        "2_cart 3_buy 1 10000",
        "2_cart 3_view 1 10000",
        "3_view 4_help 1 10000",
    ];
    assert_eq!(found, expected);
}

#[tokio::test]
async fn persons_of_paths() {
    let server = server(|_| {}, &walks()).await;
    for (filter, expected) in [
        (
            json!({"pathStartKey": "1_/", "pathEndKey": "2_/b"}),
            vec![1, 2],
        ),
        (json!({"pathEndKey": "3_clicked"}), vec![1]),
        (json!({"pathDropoffKey": "3_Home"}), vec![2]),
        (json!({"pathDropoffKey": "2_/b"}), vec![1]),
    ] {
        let source = json!({"kind": "InsightActorsQuery", "source": paths(filter.clone())});
        assert_eq!(server.people(source).await, expected, "{filter}");
    }
}

#[tokio::test]
async fn bad_input_is_explained() {
    let server = server(|_| {}, &[]).await;
    let day = |filter: Value| retention("2024-05-01", "2024-05-03", filter);
    for (query, expected) in [
        (
            day(json!({"totalIntervals": 101})),
            "`totalIntervals` must be between 1 and 100.",
        ),
        (
            retention("soon", "2024-05-03", json!({})),
            "`soon` is not a date.",
        ),
        (
            json!({"kind": "LifecycleQuery", "series": []}),
            "The insight needs a series.",
        ),
        (
            json!({"kind": "StickinessQuery"}),
            "The insight needs a series.",
        ),
        (
            json!({"kind": "ActorsQuery", "source": {"kind": "InsightActorsQuery", "source": {"kind": "Nothing"}}}),
            "The persons of a `Nothing` are not supported.",
        ),
        (
            put(
                day(json!({})),
                "breakdownFilter",
                json!({"breakdown": "tag", "breakdown_type": "element"}),
            ),
            "Breakdowns by `element` are not supported here.",
        ),
        (
            put(day(json!({})), "aggregation_group_type_index", json!(7)),
            "Group types have the numbers 0 to 4.",
        ),
    ] {
        assert_eq!(server.error(query).await, expected);
    }
    // Without events there are still all rows.
    assert_eq!(
        counts(&server.results(day(json!({"totalIntervals": 1}))).await),
        json!([[0], [0], [0]])
    );
    let all = json!({"kind": "LifecycleQuery", "series": [{"kind": "EventsNode"}], "dateRange": {"date_from": "all"}});
    // Then all time is a week.
    assert_eq!(server.results(all).await[0]["data"], json!(vec![0.0; 8]));
}

#[tokio::test]
async fn actions_are_series_too() {
    let server = server(|_| {}, &three_days()).await;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO actions (project_id, name, steps) VALUES ($1, 'Pro view', $2) RETURNING id",
    )
    .bind(server.team.project_id)
    .bind(json!([{"event": A, "properties": [{"key": "plan", "value": "pro", "type": "event"}]}]))
    .fetch_one(&server.context.postgres)
    .await
    .unwrap();
    let entity = json!({"id": id, "type": "actions"});
    let filter = json!({"totalIntervals": 3, "targetEntity": entity, "returningEntity": entity});
    let results = server
        .results(retention("2024-05-01", "2024-05-03", filter))
        .await;
    assert_eq!(counts(&results), json!([[1, 1, 1], [1, 1, 0], [1, 0, 0]]));
    let series = json!([{"kind": "ActionsNode", "id": id}]);
    let query = put(
        stickiness("2024-05-01", "2024-05-03"),
        "series",
        series.clone(),
    );
    let results = server.results(query).await;
    assert_eq!(
        (&results[0]["label"], &results[0]["data"]),
        (&json!("Pro view"), &json!([0, 0, 1]))
    );
    let query = put(
        lifecycle("2024-05-01", "2024-05-03", "day"),
        "series",
        series,
    );
    assert_eq!(server.results(query).await[0]["label"], "Pro view - new");
}

/// 1 comes on two days, and 2 only on the first.
fn two_days() -> Vec<Seen<'static>> {
    let seen = |company: &str, session: &str, page: &str, plan: &str| {
        json!({"company": company, "$session_id": session, "$pathname": page,
               "$current_url": page, "kind": plan, "$person": {"plan": plan}})
    };
    vec![
        (1, A, "2024-05-01 10:00:00", seen("acme", "s1", "/a", "pro")),
        (1, A, "2024-05-02 10:00:00", seen("acme", "s2", "/b", "pro")),
        (
            2,
            A,
            "2024-05-01 10:00:00",
            seen("beta", "s3", "/a", "free"),
        ),
        (
            2,
            A,
            "2024-05-01 10:01:00",
            seen("beta", "s3", "/b", "free"),
        ),
    ]
}

/// The counts of each value of the breakdown.
fn by_value(results: &Value, rows: usize) -> Vec<(String, Value)> {
    let all = results.as_array().unwrap().chunks(rows);
    all.map(|rows| {
        let name = rows[0]["breakdown_value"].as_str().unwrap().to_owned();
        (name, counts(&rows.to_vec().into()))
    })
    .collect()
}

#[tokio::test]
async fn retention_by_person_group_session_and_cohort() {
    let server = server(|_| {}, &two_days()).await;
    let group = |key: &str, tier: &str| {
        json!({"team_id": server.team.id, "type_index": 0, "group_key": key, "version": 1,
            "properties": json!({"tier": tier}).to_string(), "is_deleted": 0,
            "created_at": "2024-01-01 00:00:00"})
    };
    insert(
        &server.context.clickhouse,
        "groups",
        &[group("acme", "gold"), group("beta", "silver")],
    )
    .await;
    let query = retention("2024-05-01", "2024-05-02", json!({"totalIntervals": 2}));
    let one = json!([[1, 1], [1, 0]]);
    let two = json!([[1, 0], [0, 0]]);
    for (breakdown, expected) in [
        (
            json!({"breakdown": "plan", "breakdown_type": "person"}),
            vec![("pro", one.clone()), ("free", two.clone())],
        ),
        (
            json!({"breakdowns": [{"property": "tier", "type": "group", "group_type_index": 0}]}),
            vec![("gold", one.clone()), ("silver", two.clone())],
        ),
        // The page of the first event, also for the second one of the session.
        (
            json!({"breakdown": "$entry_pathname", "breakdown_type": "session"}),
            vec![
                ("/a", json!([[2, 0], [0, 0]])),
                ("/b", json!([[0, 0], [1, 0]])),
            ],
        ),
        (
            json!({"breakdown": "concat('plan ', properties.kind) AS p", "breakdown_type": "hogql"}),
            vec![("plan pro", one.clone()), ("plan free", two)],
        ),
    ] {
        let results = server
            .results(put(query.clone(), "breakdownFilter", breakdown.clone()))
            .await;
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(name, counts)| (name.to_owned(), counts))
            .collect();
        assert_eq!(by_value(&results, 2), expected, "{breakdown}");
    }

    let cohort: i64 = sqlx::query_scalar(
        "INSERT INTO cohorts (project_id, name) VALUES ($1, 'fans') RETURNING id",
    )
    .bind(server.team.project_id)
    .fetch_one(&server.context.postgres)
    .await
    .unwrap();
    sqlx::query("INSERT INTO cohort_calculations (cohort_id, team_id, version) VALUES ($1, $2, 3)")
        .bind(cohort)
        .bind(server.team.id)
        .execute(&server.context.postgres)
        .await
        .unwrap();
    // The second one is from an older calculation.
    let member = |version: i64, who: u128| json!({"team_id": server.team.id, "cohort_id": cohort, "version": version, "person_id": person(who)});
    insert(
        &server.context.clickhouse,
        "cohort_members",
        &[member(3, 1), member(2, 2)],
    )
    .await;
    let by = json!({"breakdown": ["all", cohort], "breakdown_type": "cohort"});
    let query = put(query, "breakdownFilter", by);
    let results = server.results(query.clone()).await;
    let expected = [
        ("0".to_owned(), json!([[2, 1], [1, 0]])),
        (cohort.to_string(), one),
    ];
    assert_eq!(by_value(&results, 2), expected);
    for (value, expected) in [(cohort.to_string(), vec![1]), ("0".to_owned(), vec![1, 2])] {
        let source = json!({"kind": "InsightActorsQuery", "interval": 0, "breakdown": [value], "source": query});
        assert_eq!(server.people(source).await, expected);
    }
}

#[tokio::test]
async fn filters_of_a_dashboard() {
    let tests = json!([{"key": "kind", "value": "free", "operator": "is_not", "type": "event"}]);
    let server = server(|team| team.test_account_filters = tests, &two_days()).await;
    let dates = |to: &str| json!({"date_from": "2024-05-01", "date_to": to});
    let free = json!([{"key": "kind", "value": "free", "type": "event"}]);
    // Its own dates have no events.
    let old = retention("2023-05-01", "2023-05-02", json!({"totalIntervals": 2}));
    assert_eq!(
        counts(&server.results(old.clone()).await),
        json!([[0, 0], [0, 0]])
    );
    let results = server.on_dashboard(old.clone(), dates("2024-05-02")).await;
    assert_eq!(counts(&results), json!([[2, 1], [1, 0]]));
    let mut more = dates("2024-05-02");
    more["properties"] = free.clone();
    let results = server.on_dashboard(old.clone(), more).await;
    assert_eq!(counts(&results), json!([[1, 0], [0, 0]]));
    // Both the filter of the insight and that of the dashboard must hold.
    let pro = json!([{"key": "kind", "value": "pro", "type": "event"}]);
    let mut more = dates("2024-05-02");
    more["properties"] = free;
    let results = server
        .on_dashboard(put(old.clone(), "properties", pro), more)
        .await;
    assert_eq!(counts(&results), json!([[0, 0], [0, 0]]));
    let mut more = dates("2024-05-02");
    more["filterTestAccounts"] = json!(true);
    more["breakdown_filter"] = json!({"breakdown": "kind", "breakdown_type": "event"});
    let results = server.on_dashboard(old, more).await;
    assert_eq!(
        by_value(&results, 2),
        [("pro".to_owned(), json!([[1, 1], [1, 0]]))]
    );

    let mut weekly = dates("2024-05-02");
    weekly["interval"] = json!("week");
    let results = server
        .on_dashboard(stickiness("2023-05-01", "2023-05-02"), weekly)
        .await;
    assert_eq!(
        (&results[0]["data"], &results[0]["labels"]),
        (&json!([2]), &json!(["1 week"]))
    );
    let results = server
        .on_dashboard(
            lifecycle("2023-05-01", "2023-05-02", "day"),
            dates("2024-05-02"),
        )
        .await;
    assert_eq!(statuses(&results)["new"], json!([2.0, 0.0]));
    let old = json!({"kind": "PathsQuery", "dateRange": {"date_from": "2023-05-01", "date_to": "2023-05-02"}});
    let results = server.on_dashboard(old, dates("2024-05-02")).await;
    assert_eq!(edges(&results), ["1_/a 2_/b 1 60000"]);
}

#[tokio::test]
async fn persons_were_last_seen() {
    let now = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let server = server(
        |_| {},
        &[
            (1, A, "2024-05-01 10:00:00", json!({})),
            (1, "other", "2024-06-01 10:00:00", json!({})),
            (2, A, "2024-05-01 10:00:00", json!({})),
            (2, "other", &now, json!({})),
        ],
    )
    .await;
    let row = |who: u128| {
        json!({"team_id": server.team.id, "id": person(who), "properties": "{}", "is_identified": true,
            "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0})
    };
    insert(&server.context.clickhouse, "persons", &[row(1), row(2)]).await;
    let source = json!({"kind": "InsightActorsQuery", "day": 1, "source": stickiness("2024-05-01", "2024-05-01")});
    let people = json!({"kind": "ActorsQuery", "select": ["person"], "source": source});
    let rows = server.results(people).await;
    assert_eq!(rows[0][0]["last_seen_at"], "2024-06-01T10:00:00Z");
    assert_eq!(
        rows[1][0]["last_seen_at"],
        format!("{}Z", now.replace(' ', "T"))
    );
}

/// Events from before a merge have the old person, and count for the new one only.
#[tokio::test]
async fn merged_persons_were_last_seen() {
    let server = server(
        |_| {},
        &[
            (1, A, "2024-05-01 10:00:00", json!({})),
            (2, A, "2024-05-01 10:00:00", json!({})),
            (3, "other", "2024-07-01 10:00:00", json!({})),
            (4, "other", "2024-08-01 10:00:00", json!({})),
        ],
    )
    .await;
    let clickhouse = &server.context.clickhouse;
    let team = server.team.id;
    let persons = [1, 2].map(|who| {
        json!({"team_id": team, "id": person(who), "properties": "{}", "is_identified": true,
            "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0})
    });
    insert(clickhouse, "persons", &persons).await;
    let ids =
        "SELECT distinct_id FROM events WHERE team_id = {team:Int64} AND person_id = {person:UUID}";
    let id_of = async |who: u128| {
        let id = clickhouse.statement(ids).param("team", team);
        let id = id.param("person", person(who)).execute().await.unwrap();
        String::from_utf8_lossy(&id).trim().to_owned()
    };
    // Person 3 became part of person 1, and the merge of person 4 into 2 was taken back.
    let merged = |old: String, new: u128, deleted: u8| json!({"team_id": team, "distinct_id": old, "person_id": person(new), "version": 1, "is_deleted": deleted});
    let overrides = [merged(id_of(3).await, 1, 0), merged(id_of(4).await, 2, 1)];
    insert(clickhouse, "person_overrides", &overrides).await;
    let source = json!({"kind": "InsightActorsQuery", "day": 1, "source": stickiness("2024-05-01", "2024-05-01")});
    let people = json!({"kind": "ActorsQuery", "select": ["person"], "source": source});
    let rows = server.results(people).await;
    let seen = |who: u128| {
        let rows = rows.as_array().unwrap();
        let row = rows.iter().find(|row| row[0]["id"] == json!(person(who)));
        row.unwrap()[0]["last_seen_at"].clone()
    };
    assert_eq!(seen(1), "2024-07-01T10:00:00Z");
    assert_eq!(seen(2), "2024-05-01T10:00:00Z");
}

#[tokio::test]
async fn steps_for_recordings() {
    let server = server(|_| {}, &two_days()).await;
    let query = paths(json!({"pathEndKey": "2_/b", "startPoint": "/a", "endPoint": "/b"}));
    let source = json!({"kind": "InsightActorsQuery", "includeRecordings": true, "source": query});
    let response = server.run(source).await.unwrap();
    assert_eq!(
        response.columns.unwrap(),
        ["actor_id", "event_count", "matching_events"]
    );
    let rows = &response.results;
    assert_eq!(
        (rows.as_array().unwrap().len(), &rows[0][0]),
        (1, &json!(person(2)))
    );
    let event = &rows[0][2][0];
    assert_eq!(
        (&event[0], &event[2]),
        (&json!("2024-05-01T10:01:00Z"), &json!("s3"))
    );
}

#[tokio::test]
async fn other_projects_are_not_seen() {
    let _other = server(|_| {}, &three_days()).await;
    let own = server(|_| {}, &[(9, A, "2024-05-01 10:00:00", json!({}))]).await;
    let results = own
        .results(retention(
            "2024-05-01",
            "2024-05-01",
            json!({"totalIntervals": 1}),
        ))
        .await;
    assert_eq!(counts(&results), json!([[1]]));
    assert_eq!(
        own.results(stickiness("2024-05-01", "2024-05-03")).await[0]["data"],
        json!([1, 0, 0])
    );
}
