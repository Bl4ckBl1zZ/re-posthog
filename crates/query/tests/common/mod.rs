//! Teams with known events in the lane's ClickHouse.
#![allow(clippy::unwrap_used, dead_code)]

use std::sync::Arc;

use app_core::clickhouse::ClickHouse;
use app_core::context::Context;
use app_core::ids::TeamId;
use app_core::teams::Team;
use app_core::testing::{self, FakeTeams};
use app_query::engine::{Engine, Target};
use app_query::execute::{Database, Limits, Rows, RunError, execute};
use app_query::hogql::{Environment, Options, compile, parse_query};
use serde_json::{Value, json};
use uuid::Uuid;

pub async fn context() -> Context {
    let context = testing::context();
    testing::seed(&context).await;
    context
}

pub async fn insert(clickhouse: &ClickHouse, table: &str, rows: &[Value]) {
    let data: Vec<String> = rows.iter().map(Value::to_string).collect();
    let statement = clickhouse.statement(format!("INSERT INTO {table} FORMAT JSONEachRow"));
    let statement = statement
        .setting("max_partitions_per_insert_block", 0)
        .setting("date_time_input_format", "best_effort");
    statement
        .insert(data.join("\n").into(), None)
        .await
        .unwrap();
}

pub fn person(number: u128) -> Uuid {
    Uuid::from_u128(0xaaaa_0000_0000_4000_8000_0000_0000_0000 + number)
}

/// An event with defaults for what the test does not name.
pub fn event(team: TeamId, name: &str, distinct_id: &str, time: &str, properties: Value) -> Value {
    json!({
        "team_id": team.0, "uuid": Uuid::new_v4(), "event": name, "distinct_id": distinct_id,
        "timestamp": time, "created_at": time, "properties": properties.to_string(),
        "elements_chain": "", "person_id": person(99), "person_created_at": "2024-01-01 00:00:00",
        "person_properties": "{}", "person_mode": "full", "group_0": "", "group_1": "",
        "group_2": "", "group_3": "", "group_4": "", "session_id": "",
        "historical_migration": false, "version": 1,
    })
}

pub fn with(mut row: Value, changes: Value) -> Value {
    let (Value::Object(row_map), Value::Object(changes)) = (&mut row, changes) else {
        panic!("not objects")
    };
    row_map.extend(changes);
    row
}

pub async fn run(context: &Context, env: &Environment, hogql: &str) -> Result<Rows, RunError> {
    let query = parse_query(hogql).unwrap_or_else(|e| panic!("{hogql}: {}", e.describe(hogql)));
    let compiled = compile(&query, env, &Options::default())
        .unwrap_or_else(|e| panic!("{hogql}: {}", e.describe(hogql)));
    let result = execute(
        &Database::of(context),
        &compiled,
        env.timezone,
        Limits::default(),
    )
    .await;
    if let Err(RunError::Other(app_core::clickhouse::Error::Rejected { message, .. })) = &result {
        // Test data only.
        eprintln!("{hogql}\n{}\n{message}", compiled.sql);
    }
    result
}

/// All rows as compact JSON.
pub async fn rows(context: &Context, env: &Environment, hogql: &str) -> String {
    match run(context, env, hogql).await {
        Ok(rows) => serde_json::to_string(&rows.rows).unwrap(),
        Err(error) => format!("error: {error}"),
    }
}

/// An engine that knows one new team.
pub async fn insight_engine(context: &Context, change: impl FnOnce(&mut Team)) -> (Engine, Target) {
    let mut team = testing::new_team(context).await;
    change(&mut team);
    let engine = engine_of(context, &team);
    let target = engine.target(team.id).await.unwrap();
    (engine, target)
}

pub fn engine_of(context: &Context, team: &Team) -> Engine {
    let teams = Arc::new(FakeTeams(vec![Arc::new(team.clone())]));
    let (postgres, persons) = (context.postgres.clone(), context.persons.clone());
    Engine::new(postgres, Database::of(context), teams, persons, 1_000_000)
}
