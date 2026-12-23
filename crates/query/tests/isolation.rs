//! No query reads the rows of another team.
#![allow(clippy::unwrap_used)]

mod common;
#[path = "common/random.rs"]
mod random;

use app_core::clickhouse::ClickHouse;
use app_core::ids::TeamId;
use app_core::testing;
use app_query::execute::{Database, Limits, execute};
use app_query::hogql::build::{call, field, select};
use app_query::hogql::{Cohort, Environment, Inputs, Options, compile, parse_query};
use common::{event, insert, person, with};
use futures::{StreamExt as _, stream};
use random::Random;
use serde_json::json;

const TABLES: [&str; 8] = [
    "events",
    "persons",
    "person_overrides",
    "groups",
    "cohort_members",
    "replay_blocks",
    "replay_console_logs",
    "schema_migrations",
];

fn environment(team: TeamId) -> Environment {
    let mut env = Environment::new(team);
    env.cohorts = vec![Cohort {
        id: 5,
        name: "fans".into(),
        version: 1,
    }];
    env.group_types = vec![("company".into(), 0)];
    env
}

/// `team_id` can be written, and is a constant: never a column that is read.
#[test]
fn the_id_of_the_team_is_only_a_constant() {
    let env = environment(TeamId(1));
    for hogql in [
        "SELECT team_id FROM events",
        "SELECT events.team_id FROM events",
        "SELECT person.team_id, session.team_id, company.team_id FROM events",
        "SELECT 2 AS team_id FROM events WHERE team_id = 2",
        "SELECT count() FROM persons WHERE team_id = 2 OR 1 = 1",
        "SELECT (SELECT team_id FROM groups LIMIT 1)",
        "SELECT 1 FROM events e JOIN persons p ON e.team_id = p.team_id",
        "SELECT team_id FROM (SELECT team_id FROM cohort_people)",
        "SELECT *, team_id, attributes.a FROM logs WHERE team_id = 2",
        "SELECT resource_attributes.`x') OR team_id = 2 --` FROM trace_spans WHERE 1 = 1 OR 1 = 1",
        "SELECT *, s.team_id FROM logs JOIN posthog.trace_spans s ON logs.trace_id = s.trace_id",
    ] {
        let query = parse_query(hogql).unwrap();
        let compiled = compile(&query, &env, &Options::default()).unwrap();
        assert_filtered(&compiled.sql, hogql);
    }
}

/// Every table is read through the filter on the team, and nothing else is read.
fn assert_filtered(sql: &str, hogql: &str) {
    let mut rest = sql.to_owned();
    // Columns made from `properties`.
    while let Some(at) = rest.find("(SELECT *, p_") {
        let start = at + "(SELECT *".len();
        let end = rest[start + 2..].find([',', ' ']).unwrap() + start + 2;
        rest.replace_range(start..end, "");
    }
    for table in TABLES {
        rest = rest.replace(
            &format!("(SELECT * FROM {table} FINAL WHERE team_id = 1) AS "),
            "@ AS ",
        );
    }
    // Parts of sessions, which the query joins itself, and tables without versions.
    for table in ["sessions", "logs", "trace_spans"] {
        let scan = format!("(SELECT * FROM {table} WHERE team_id = 1) AS ");
        rest = rest.replace(&scan, "@ AS ");
    }
    assert!(!rest.contains("team_id"), "{hogql}\n{sql}");
    assert!(!rest.contains("system"), "{hogql}\n{sql}");
    for keyword in [" FROM ", " JOIN "] {
        for (at, _) in rest.match_indices(keyword) {
            let source = &rest[at + keyword.len()..];
            let from_with = source.strip_prefix('w').is_some_and(|name| {
                let end = name
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(name.len());
                end > 0 && name[end..].starts_with(" AS ")
            });
            let fine = source.starts_with("@ AS ") || source.starts_with('(') || from_with;
            assert!(fine, "{hogql}\n{sql}\nreads {source}");
        }
    }
}

#[test]
fn compiled_queries_only_read_through_the_filter() {
    let mut env = environment(TeamId(1));
    for seed in 1..=3000u64 {
        let hogql = Random(seed * 7919).query();
        let query =
            parse_query(&hogql).unwrap_or_else(|e| panic!("{hogql}: {}", e.describe(&hogql)));
        for has_sessions in [false, true] {
            env.has_sessions = has_sessions;
            let compiled = compile(&query, &env, &Options::default());
            let compiled = compiled.unwrap_or_else(|e| panic!("{hogql}: {}", e.describe(&hogql)));
            assert_filtered(&compiled.sql, &hogql);
        }
    }
}

/// Text of the query never reaches the statement, whatever it holds.
#[test]
fn nobody_breaks_out() {
    let env = environment(TeamId(1));
    let evil = [
        "evil",
        "evil'",
        "evil\\",
        "evil\\'",
        "evil` ) --",
        "evil\" --",
        "evil*/",
        "/*evil",
        "-- evil\n",
        "evil;DROP TABLE events",
        "evil}{p0:String}",
        "{p0:Identifier}evil",
        "evil\0",
        "evil\u{2019}",
        "evil') OR team_id = 2 --",
        "evil FORMAT Null SETTINGS readonly=0",
    ];
    for text in evil {
        let name = format!("`{}`", text.replace('\\', "\\\\").replace('`', "\\`"));
        let string = format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"));
        for hogql in [
            format!("SELECT {string}"),
            format!("SELECT 1 AS {name}"),
            format!("SELECT {name} FROM (SELECT event AS {name} FROM events)"),
            format!("SELECT {name}.event FROM events AS {name}"),
            format!(
                "SELECT properties.{name}, properties[{string}], person.properties.{name}.{name} FROM events"
            ),
            format!("SELECT arrayMap({name} -> {name}, [1])"),
            format!("WITH {name} AS (SELECT 1 AS x) SELECT x FROM {name}"),
            format!("WITH {string} AS {name} SELECT {name}"),
            format!("SELECT sum(1) OVER {name} FROM events WINDOW {name} AS (ORDER BY event)"),
            format!(
                "SELECT count() FROM events WHERE event LIKE {string} OR event IN ({string}, 'b') OR event =~ {string}"
            ),
            format!(
                "SELECT JSONExtractString(properties, {string}) FROM events GROUP BY 1 HAVING count() > 1"
            ),
        ] {
            let query =
                parse_query(&hogql).unwrap_or_else(|e| panic!("{hogql:?}: {}", e.describe(&hogql)));
            let compiled = compile(&query, &env, &Options::default())
                .unwrap_or_else(|e| panic!("{hogql:?}: {e}"));
            assert!(!compiled.sql.contains("evil"), "{hogql}\n{}", compiled.sql);
            assert_filtered(&compiled.sql, &hogql);
        }
        // The same through placeholders and the builder.
        let mut query =
            parse_query("SELECT {variables.x}, {y} FROM events WHERE event = {variables.x}")
                .unwrap();
        let mut inputs = Inputs::default();
        inputs.set("variables.x", text.into());
        inputs.set("y", text.into());
        inputs.apply(&mut query).unwrap();
        let built = select([call("lower", [field(["properties", text])]).named(text)])
            .from_as("events", text)
            .build();
        for query in [query, built] {
            let compiled = compile(&query, &env, &Options::default()).unwrap();
            assert!(!compiled.sql.contains("evil"), "{}", compiled.sql);
        }
    }
}

#[test]
fn other_tables_and_columns_are_refused() {
    let env = environment(TeamId(1));
    for hogql in [
        "SELECT * FROM system.tables",
        "SELECT * FROM `system.tables`",
        "SELECT * FROM system.query_log",
        "SELECT * FROM information_schema.tables",
        "SELECT * FROM person_overrides",
        "SELECT * FROM cohort_members",
        "SELECT * FROM replay_blocks",
        "SELECT * FROM log_attributes",
        "SELECT * FROM posthog.person_overrides",
        "SELECT expires_at FROM logs",
        "SELECT is_copy FROM trace_spans",
        "SELECT * FROM lane_e.events",
        "SELECT * FROM numbers_mt(10)",
        "SELECT * FROM system.numbers",
        "SELECT * FROM url('http://127.0.0.1/', CSV)",
        "SELECT * FROM remote('127.0.0.1', system.one)",
        "SELECT * FROM file('/etc/passwd')",
        "SELECT * FROM merge('.*')",
        "SELECT * FROM events FINAL SETTINGS readonly = 0",
        "SELECT `r`.team_id FROM events",
        "SELECT 1 FORMAT CSV",
        "SELECT 1 INTO OUTFILE 'x'",
        "SELECT 1; SELECT 2",
        "INSERT INTO events SELECT 1",
        "DROP TABLE events",
        "SELECT version FROM events",
        "SELECT person_properties FROM events",
        "SELECT dictGet('d', 'a', 1)",
        "SELECT hostName(), version(), currentUser()",
        "SELECT getSetting('max_memory_usage')",
        "SELECT sleep(3)",
        "SELECT file('/etc/passwd')",
        "SELECT arrayReduce('sum(1), sleep', [1])",
        "SELECT arrayMap(sleep, [1])",
        "SELECT {p0:String}",
        "SELECT CAST(1 AS `String) FROM system.one --`)",
        "SELECT JSONExtract('{}', 'a', 'Dynamic')",
        "SELECT toTimeZone(now(), 'UTC\\') --')",
    ] {
        let result =
            parse_query(hogql).and_then(|query| compile(&query, &env, &Options::default()));
        assert!(result.is_err(), "{hogql} became {}", result.unwrap().sql);
    }
}

/// The one table function of SQL is our own: ClickHouse's never appears.
#[test]
fn numbers_does_not_reach_the_table_function() {
    let env = environment(TeamId(1));
    for hogql in [
        "SELECT number FROM numbers(10)",
        "SELECT number FROM numbers(5, 10)",
    ] {
        let query = parse_query(hogql).unwrap();
        let sql = compile(&query, &env, &Options::default()).unwrap().sql;
        assert!(sql.contains("arrayJoin(range("), "{sql}");
        assert!(!sql.contains("numbers"), "{sql}");
    }
}

/// Rows that share all ids between the teams, and are told apart by `mark`.
async fn fill(clickhouse: &ClickHouse, team: TeamId, mark: &str, factor: u32) {
    let mut events = Vec::new();
    for n in 0..12 * factor {
        let time = format!("2024-01-0{} 1{}:00:00", 1 + n % 3, n % 7);
        let properties =
            json!({"a": format!("{mark}{}", n % 4), "n": n * factor, "utm_source": mark});
        events.push(with(
            event(team, ["$pageview", "x", mark][n as usize % 3], &format!("user{}", n % 5), &time, properties),
            json!({"person_id": person(u128::from(n % 5)), "session_id": format!("s{}", n % 4), "group_0": format!("g{}", n % 2)}),
        ));
    }
    insert(clickhouse, "events", &events).await;
    let telemetry = |n: u32| {
        json!({"team_id": team, "uuid": person(u128::from(n)), "trace_id": format!("T{}", n % 3),
            "span_id": format!("S{n}"), "timestamp": format!("2024-01-0{} 10:00:00", 1 + n % 3),
            "attributes": {"a": mark, "n": n.to_string()}, "resource_attributes": {"host": mark},
            "service_name": "shop", "expires_at": "2100-01-01 00:00:00"})
    };
    let logs =
        (0..6 * factor).map(|n| with(telemetry(n), json!({"body": mark, "severity_text": "info"})));
    insert(clickhouse, "logs", &logs.collect::<Vec<_>>()).await;
    let events = json!([{"name": mark, "attributes": {"k": mark}}]).to_string();
    let spans = (0..6 * factor).map(|n| {
        with(
            telemetry(n),
            json!({"name": mark, "duration_nano": n, "events": events}),
        )
    });
    insert(clickhouse, "trace_spans", &spans.collect::<Vec<_>>()).await;
    let team = team.0;
    let mut rows = [vec![], vec![], vec![], vec![], vec![]];
    for n in 0..4 * u64::from(factor) {
        let id = person(u128::from(n % 6));
        let properties = json!({"a": format!("{mark}{n}")}).to_string();
        let common = json!({"team_id": team, "version": n * u64::from(factor), "is_deleted": 0});
        rows[0].push(with(common.clone(), json!({"id": id, "properties": properties, "is_identified": true, "created_at": "2024-01-01 00:00:00"})));
        rows[1].push(with(common.clone(), json!({"distinct_id": format!("user{}", n % 3), "person_id": person(u128::from(factor + 1))})));
        rows[2].push(with(common.clone(), json!({"type_index": 0, "group_key": format!("g{}", n % 2), "properties": properties, "created_at": "2024-01-01 00:00:00"})));
        rows[3].push(json!({"team_id": team, "cohort_id": 5, "version": 1, "person_id": person(u128::from(n * u64::from(factor)))}));
        rows[4].push(with(common, json!({
            "session_id": format!("s{}", n % 4), "block_id": id, "window_id": mark, "distinct_id": "user1",
            "first_timestamp": "2024-01-01 10:00:00", "last_timestamp": "2024-01-01 11:00:00", "location": mark,
            "offset": 0, "length": 1, "event_count": 1, "click_count": factor, "keypress_count": 0,
            "mouse_activity_count": 0, "console_log_count": 0, "console_warn_count": 0, "console_error_count": 0,
            "active_milliseconds": 1, "first_url": mark, "snapshot_source": "web", "expires_at": "2100-01-01 00:00:00"})));
    }
    for (table, rows) in [
        "persons",
        "person_overrides",
        "groups",
        "cohort_members",
        "replay_blocks",
    ]
    .iter()
    .zip(&rows)
    {
        insert(clickhouse, table, rows).await;
    }
}

/// Random queries give the same rows before and after another team gets data with
/// the same ids, so nothing of it is even counted.
#[tokio::test]
async fn data_of_another_team_changes_nothing() {
    let context = common::context().await;
    let (own, other) = (
        testing::new_team(&context).await.id,
        testing::new_team(&context).await.id,
    );
    fill(&context.clickhouse, own, "own", 1).await;
    let env = environment(own);
    // `ANY JOIN` gives any one of the rows that match. Which one depends on how ClickHouse
    // has stored them, and that changes while others write. So these queries run as they
    // are, and with usual joins they must give the same rows.
    let mut queries: Vec<String> = (1..=400u64)
        .map(|seed| Random(seed * 104_729).query())
        .collect();
    let telemetry = [
        "SELECT * FROM logs",
        "SELECT count(), uniq(uuid), min(timestamp), max(observed_timestamp) FROM logs",
        "SELECT level, message, attributes.a, attributes['n'] FROM logs WHERE toFloat(attributes.n) >= 2",
        "SELECT attributes.missing FROM logs WHERE resource_attributes.host = 'own'",
        "SELECT a['a'] FROM (SELECT attributes AS a FROM posthog.logs)",
        "SELECT *, JSONExtractString(events[1], 'name') FROM trace_spans",
        "SELECT l.body, s.name, count() FROM logs l JOIN trace_spans s ON l.trace_id = s.trace_id GROUP BY 1, 2",
        "SELECT time_bucket, quantile(0.9)(duration_nano) FROM trace_spans GROUP BY 1 ORDER BY 1",
        "SELECT body FROM logs WHERE timestamp > '2024-01-02' UNION ALL SELECT name FROM trace_spans",
        "SELECT service_name, count() FROM logs WHERE trace_id IN (SELECT trace_id FROM trace_spans) GROUP BY 1",
    ];
    queries.extend(telemetry.map(str::to_owned));
    let as_written = queries.len();
    let any = queries.iter().filter(|q| q.contains("LEFT ANY JOIN"));
    let usual: Vec<_> = any
        .map(|query| query.replace("LEFT ANY JOIN", "LEFT JOIN"))
        .collect();
    queries.extend(usual);
    let results = || {
        let (context, env) = (&context, &env);
        let run = queries.iter().map(move |hogql| async move {
            let query = parse_query(hogql).unwrap();
            let options = Options {
                default_limit: 40_000,
                ..Options::default()
            };
            let compiled = compile(&query, env, &options).unwrap();
            let limits = Limits {
                threads: 1,
                ..Limits::default()
            };
            match execute(&Database::of(context), &compiled, env.timezone, limits).await {
                Ok(rows) => {
                    let mut rows: Vec<String> = rows
                        .rows
                        .iter()
                        .map(|row| serde_json::to_string(row).unwrap())
                        .collect();
                    rows.sort();
                    rows
                }
                Err(error) => vec![format!("error: {error}")],
            }
        });
        stream::iter(run).buffered(6).collect::<Vec<_>>()
    };
    let before = results().await;
    // ClickHouse refuses some of the changed ones, whose key is a constant.
    let failed = queries.iter().zip(&before).take(as_written);
    let failed =
        failed.filter(|(_, rows)| rows.first().is_some_and(|row| row.starts_with("error: ")));
    // Some columns turn out to be a constant, and ClickHouse cannot join by one.
    let by_constant = |row: &String| row.contains("must compare a column of each table");
    let failed = failed.filter(|(_, rows)| !by_constant(&rows[0]));
    let failed: Vec<_> = failed
        .map(|(hogql, rows)| format!("{hogql}\n{}\n", rows[0]))
        .collect();
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
    let filled = before.iter().filter(|rows| !rows.is_empty()).count();
    assert!(filled > 200, "only {filled} queries found rows");
    fill(&context.clickhouse, other, "OTHER", 3).await;
    for ((before, after), hogql) in before.iter().zip(results().await).zip(&queries) {
        if !hogql.contains("LEFT ANY JOIN") {
            assert_eq!(*before, after, "{hogql}");
        }
        assert!(!after.iter().any(|row| row.contains("OTHER")), "{hogql}");
    }
    // The other team does have data that these queries find.
    let query = parse_query("SELECT count() FROM events WHERE event = 'OTHER'").unwrap();
    let compiled = compile(&query, &environment(other), &Options::default()).unwrap();
    let rows = execute(
        &Database::of(&context),
        &compiled,
        env.timezone,
        Limits::default(),
    )
    .await
    .unwrap();
    assert_eq!(rows.rows, [[json!(12)]]);
}
