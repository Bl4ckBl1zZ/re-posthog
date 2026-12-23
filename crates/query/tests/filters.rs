//! Every operator of property filters, on data.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;

use app_core::context::Context;
use app_core::teams::Team;
use app_core::testing::{self, FakeTeams};
use app_query::engine::{Engine, Run, Target};
use app_query::execute::Database;
use app_query::filters::Scope;
use app_query::hogql::build::*;
use common::{event, insert, person};
use serde_json::{Value, json};

async fn engine(context: &Context, change: impl FnOnce(&mut Team)) -> (Engine, Target) {
    let mut team = testing::new_team(context).await;
    change(&mut team);
    let id = team.id;
    let teams = Arc::new(FakeTeams(vec![Arc::new(team)]));
    let (postgres, persons) = (context.postgres.clone(), context.persons.clone());
    let engine = Engine::new(postgres, Database::of(context), teams, persons, 1_000_000);
    let target = engine.target(id).await.unwrap();
    (engine, target)
}

/// The numbers of the rows that meet each filter.
async fn check(
    engine: &Engine,
    target: &Target,
    (table, name, scope): (&str, &str, Scope),
    cases: Vec<(Value, Vec<i64>)>,
) {
    let mut wrong = String::new();
    for (filter, expected) in cases {
        let condition = target.filter(table, scope, &filter).unwrap();
        let query = select([call("toInt", [field([table, name])]).named("n")])
            .from(table)
            .filter(condition)
            .order_by(field(["n"]), Order::Asc);
        let answer = engine.query(target, &query.build(), &Run::rows(100)).await;
        let rows = answer.unwrap_or_else(|e| panic!("{filter}: {e}")).rows.rows;
        let rows: Vec<i64> = rows.iter().map(|row| row[0].as_i64().unwrap()).collect();
        if rows != expected {
            wrong.push_str(&format!(
                "{filter}\n  expected {expected:?}\n  found    {rows:?}\n"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// All but these.
fn but(all: i64, not: &[i64]) -> Vec<i64> {
    (1..=all).filter(|n| !not.contains(n)).collect()
}

#[tokio::test]
async fn operators() {
    let context = common::context().await;
    let (engine, target) = engine(&context, |team| {
        team.path_cleaning_filters = json!([
            {"regex": r"/user/\d+", "alias": "/user/<id>"},
            {"alias": "no pattern"},
            {"regex": "/x$", "alias": "/y"},
        ]);
    })
    .await;
    let values = [
        json!({}),
        json!({"v": null}),
        json!({"v": ""}),
        json!({"v": "Apple"}),
        json!({"v": "apple pie"}),
        json!({"v": 5}),
        json!({"v": "10"}),
        json!({"v": true}),
        json!({"v": "1.2.0"}),
        json!({"v": "0.3.1"}),
        json!({"v": "0.4.0"}),
        json!({"v": "2024-03-01"}),
        json!({"v": "/user/12/x"}),
        json!({"v": "v0.3.5-beta"}),
    ];
    let count = values.len() as i64;
    let rows = values.into_iter().enumerate().map(|(index, properties)| {
        let id = (index + 1).to_string();
        event(target.team.id, "x", &id, "2024-03-01 09:00:00", properties)
    });
    insert(&context.clickhouse, "events", &rows.collect::<Vec<_>>()).await;
    let but = |not: &[i64]| but(count, not);
    let v =
        |operator: &str, value: Value| json!({"key": "v", "operator": operator, "value": value});
    let cases = vec![
        (json!({"key": "v", "value": "Apple"}), vec![4]),
        (v("exact", json!("Apple")), vec![4]),
        (v("exact", json!(["Apple", 10])), vec![4, 7]),
        (v("exact", json!([5])), vec![6]),
        (v("exact", json!(["true"])), vec![8]),
        (v("exact", json!([])), but(&[])),
        (v("is_not", json!("Apple")), but(&[4])),
        (v("is_not", json!(["Apple", "10"])), but(&[4, 7])),
        (v("is_not", json!(["Apple", null])), but(&[1, 2, 4])),
        (v("in", json!(["Apple", "10"])), vec![4, 7]),
        (v("not_in", json!(["Apple", "10"])), but(&[4, 7])),
        (v("is_set", json!(null)), but(&[1, 2])),
        (v("is_set", json!("is_set")), but(&[1, 2])),
        (v("is_not_set", json!("is_not_set")), vec![1, 2]),
        (v("icontains", json!("APP")), vec![4, 5]),
        (v("icontains", json!("a%i")), vec![5]),
        (v("icontains", json!(["PIE", "a%i", "user"])), vec![5, 13]),
        (v("icontains_multi", json!(["a%i"])), vec![]),
        (v("not_icontains", json!("app")), but(&[4, 5])),
        (
            v("not_icontains", json!(["PIE", "a%i", "user"])),
            but(&[5, 13]),
        ),
        (v("not_icontains_multi", json!(["pie"])), but(&[5])),
        (v("starts_with", json!("AP")), vec![4, 5]),
        (v("starts_with", json!(["10", "/"])), vec![7, 13]),
        (v("not_starts_with", json!("AP")), but(&[4, 5])),
        (v("not_starts_with", json!(["10", "/"])), but(&[7, 13])),
        (v("ends_with", json!("E")), vec![4, 5, 8]),
        (v("not_ends_with", json!("E")), but(&[4, 5, 8])),
        (v("regex", json!("^[0-9]+$")), vec![6, 7]),
        (v("not_regex", json!("^[0-9]+$")), but(&[6, 7])),
        (v("gt", json!("6")), vec![7]),
        (v("gte", json!(5)), vec![6, 7]),
        (v("min", json!(5)), vec![6, 7]),
        (v("lt", json!(10)), vec![6]),
        (v("lte", json!("10")), vec![6, 7]),
        (v("max", json!(10)), vec![6, 7]),
        (v("between", json!([5, 9])), vec![6]),
        (v("not_between", json!([5, 9])), but(&[6])),
        (v("is_date_exact", json!("2024-03-01")), vec![12]),
        (v("semver_eq", json!("1.2.0")), vec![9]),
        (v("semver_neq", json!("1.2.0")), vec![10, 11, 14]),
        (v("semver_gt", json!("0.3.1")), vec![9, 11, 14]),
        (v("semver_gte", json!("0.3.5")), vec![9, 11, 14]),
        (v("semver_lt", json!("0.4.0")), vec![10, 14]),
        (v("semver_lte", json!("0.4.0")), vec![10, 11, 14]),
        (v("semver_tilde", json!("0.3.2")), vec![14]),
        (v("semver_caret", json!("0.3.1")), vec![10, 14]),
        (v("semver_caret", json!("0.0.0")), vec![]),
        (v("semver_caret", json!("1.0.0")), vec![9]),
        (v("semver_wildcard", json!("0.*")), vec![10, 11, 14]),
        (v("semver_wildcard", json!("0.3.*")), vec![10, 14]),
        (v("is_cleaned_path_exact", json!("/user/99/x")), vec![13]),
        (
            v("is_cleaned_path_exact", json!(["/user/<id>/y", "10"])),
            vec![7, 13],
        ),
        (
            v("is_cleaned_path_not_exact", json!("/user/99/x")),
            but(&[13]),
        ),
        (json!({"key": "v"}), but(&[])),
        (
            json!({"type": "OR", "values": [v("exact", json!("Apple")), v("gt", json!(6))]}),
            vec![4, 7],
        ),
        (
            json!([
                v("icontains", json!("app")),
                v("not_ends_with", json!("pie"))
            ]),
            vec![4],
        ),
        (
            json!({"type": "person", "key": "distinct_id", "value": ["3", "4"]}),
            vec![3, 4],
        ),
        // The names in a subquery are not those of the table outside.
        (
            json!({"type": "hogql", "key": "distinct_id IN (SELECT distinct_id FROM events WHERE properties.v = 'Apple')"}),
            vec![4],
        ),
        (
            json!({"type": "hogql", "key": "arrayExists(event -> event = 'Apple', [properties.v])"}),
            vec![4],
        ),
    ];
    let place = ("events", "distinct_id", Scope::Event);
    check(&engine, &target, place, cases).await;
}

#[tokio::test]
async fn exception_lists() {
    let context = common::context().await;
    let (engine, target) = engine(&context, |_| {}).await;
    let rows = [
        json!({"$exception_types": ["TypeError", "RangeError"]}),
        json!({"$exception_types": ["Error"]}),
        json!({"$exception_types": []}),
        json!({}),
    ];
    let rows = rows.into_iter().enumerate().map(|(index, properties)| {
        let id = (index + 1).to_string();
        event(
            target.team.id,
            "$exception",
            &id,
            "2024-03-01 09:00:00",
            properties,
        )
    });
    insert(&context.clickhouse, "events", &rows.collect::<Vec<_>>()).await;
    let types = |operator: &str, value: Value| json!({"key": "$exception_types", "type": "event", "operator": operator, "value": value});
    let cases = vec![
        (types("exact", json!("Error")), vec![2]),
        (types("exact", json!(["Error", "TypeError"])), vec![1, 2]),
        (types("is_not", json!("TypeError")), vec![2, 3, 4]),
        (types("icontains", json!("range")), vec![1]),
        (types("not_icontains", json!("error")), vec![3, 4]),
        (types("regex", json!("^T")), vec![1]),
        (types("is_set", json!(null)), vec![1, 2]),
        (types("is_not_set", json!(null)), vec![3, 4]),
        (types("exact", json!([])), vec![1, 2, 3, 4]),
    ];
    let place = ("events", "distinct_id", Scope::Event);
    check(&engine, &target, place, cases).await;
}

#[tokio::test]
async fn persons_and_groups() {
    let context = common::context().await;
    let (engine, target) = engine(&context, |_| {}).await;
    let team = target.team.id;
    let mut events = Vec::new();
    for (id, distinct_id) in [(1, "a"), (1, "b"), (2, "c"), (3, "old")] {
        let mut row = event(team, "x", distinct_id, "2024-03-01 09:00:00", json!({}));
        row["person_id"] = json!(person(id));
        events.push(row);
    }
    insert(&context.clickhouse, "events", &events).await;
    // `old` now belongs to person 2.
    insert(&context.clickhouse, "person_overrides", &[json!({
        "team_id": team, "distinct_id": "old", "person_id": person(2), "version": 1, "is_deleted": 0,
    })]).await;
    let persons = [1, 2, 4].map(|n| {
        json!({"team_id": team, "id": person(n), "properties": json!({"n": n.to_string()}).to_string(),
            "is_identified": true, "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0})
    });
    insert(&context.clickhouse, "persons", &persons).await;
    // Only what this person has or had is read, with the same result.
    for (id, expected) in [(1, vec!["a", "b"]), (2, vec!["c", "old"]), (3, vec![])] {
        let is_person = eq(field(["person_id"]), person(id).parse::<uuid::Uuid>().unwrap());
        let query = select([field(["distinct_id"])])
            .from("events")
            .filter(is_person)
            .order_by(field(["distinct_id"]), Order::Asc);
        let run = Run::rows(100);
        let answer = engine.query(&target, &query.build(), &run).await.unwrap();
        let expected: Vec<Vec<Value>> = expected.iter().map(|id| vec![json!(id)]).collect();
        assert_eq!(answer.rows.rows, expected, "events of person {id}");
    }
    let by = |operator: &str, value: Value| json!({"type": "person", "key": "distinct_id", "operator": operator, "value": value});
    for (filter, expected) in [
        (by("exact", json!("a")), vec!["1"]),
        (by("exact", json!(["b", "old"])), vec!["1", "2"]),
        (by("is_not", json!("a")), vec!["2", "4"]),
        (by("is_set", json!(null)), vec!["1", "2"]),
        (by("is_not_set", json!(null)), vec!["4"]),
        (
            json!({"type": "person_metadata", "key": "created_at", "operator": "is_date_after", "value": "2025-01-01"}),
            vec![],
        ),
    ] {
        let condition = target.filter("p", Scope::Person, &filter).unwrap();
        let query = select([field(["p", "properties", "n"])])
            .from_as("persons", "p")
            .filter(condition)
            .order_by(field(["p", "properties", "n"]), Order::Asc);
        let answer = engine
            .query(&target, &query.build(), &Run::rows(100))
            .await
            .unwrap();
        let expected: Vec<Vec<Value>> = expected.iter().map(|n| vec![json!(n)]).collect();
        assert_eq!(answer.rows.rows, expected, "{filter}");
    }
    let groups = [(0, "1"), (0, "2"), (1, "1"), (1, "3")].map(|(index, key)| {
        json!({"team_id": team, "type_index": index, "group_key": key, "properties": "{}",
            "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0})
    });
    insert(&context.clickhouse, "groups", &groups).await;
    let cases = vec![
        (
            json!({"type": "event_metadata", "key": "$group_1", "value": ["1"]}),
            vec![1],
        ),
        (
            json!({"type": "event_metadata", "key": "$group_1", "operator": "is_not", "value": 1}),
            vec![3],
        ),
        (
            json!({"type": "group", "group_type_index": 0, "key": "$group_key", "value": 1.0}),
            vec![1, 1],
        ),
    ];
    check(&engine, &target, ("groups", "key", Scope::Group), cases).await;
    for (filter, scope) in [
        (
            json!({"type": "event_metadata", "key": "event", "value": "x"}),
            Scope::Group,
        ),
        (
            json!({"type": "person_metadata", "key": "nonsense", "value": "x"}),
            Scope::Person,
        ),
        (
            json!({"type": "event", "key": "a", "value": "x"}),
            Scope::Person,
        ),
        (
            json!({"type": "recording", "key": "a", "value": "x"}),
            Scope::Event,
        ),
    ] {
        assert!(target.filter("t", scope, &filter).is_err(), "{filter}");
    }
}
