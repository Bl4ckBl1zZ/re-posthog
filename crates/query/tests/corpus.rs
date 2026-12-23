//! HogQL on real ClickHouse: every query has the rows it must give.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::context::Context;
use app_core::ids::TeamId;
use app_core::testing;
use app_query::execute::{Database, Limits, execute};
use app_query::filters::Filters;
use app_query::hogql::{Cohort, Environment, Options, PropertyOwner, PropertyType};
use app_query::hogql::{compile, parse_query};
use common::{event, insert, person, rows, with};
use serde_json::json;

/// One team with a little of everything, and its environment.
async fn team(context: &Context) -> Environment {
    let team = testing::new_team(context).await.id;
    let table = |name, rows: Vec<serde_json::Value>| async move {
        insert(&context.clickhouse, name, &rows).await
    };
    let on = |number: u128, session: &str, group: &str| {
        json!({"person_id": person(number), "session_id": session, "group_0": group,
            "person_properties": json!({"plan": "old"}).to_string()})
    };
    let page = |path: &str, browser: &str| {
        json!({"$current_url": format!("https://example.com{path}"), "$pathname": path,
            "$browser": browser, "price": 10.5, "count": "7", "ok": true, "nothing": null,
            "list": [1, "two"], "deep": {"a": {"b": "c"}}, "when": "2024-03-01T12:00:00Z",
            "utm_source": "news", "$window_id": "w1", "quote": "a\"b'c\\d\u{1}é"})
    };
    let double = with(
        event(
            team,
            "purchase",
            "u2",
            "2024-03-02 10:00:00",
            json!({"price": 20, "count": 9}),
        ),
        on(2, "s2", "acme"),
    );
    table("events", vec![
        with(event(team, "$pageview", "u1", "2024-03-01 09:00:00", page("/", "Chrome")), on(1, "s1", "acme")),
        with(event(team, "$pageview", "u1", "2024-03-01 09:00:20", page("/docs", "Chrome")), on(1, "s1", "acme")),
        with(event(team, "purchase", "u1", "2024-03-01 23:30:00", json!({"price": 5, "count": "10", "ok": false})), on(1, "s1b", "acme")),
        with(event(team, "$pageview", "u2", "2024-03-02 09:00:00", page("/", "Safari")), on(2, "s2", "")),
        double.clone(),
        // Merged into person 1 later.
        with(event(team, "$autocapture", "anon", "2024-02-29 12:00:00", json!({"$browser": ""})),
            with(on(3, "", "other"), json!({"elements_chain": "a.btn:href=\"/buy\"text=\"Buy\"nth-child=\"1\";div:nth-child=\"2\""}))),
    ]).await;
    // The same event again, with a higher version.
    table(
        "events",
        vec![with(double, json!({"version": 2, "elements_chain": "new"}))],
    )
    .await;
    let row = |id: u128, properties: serde_json::Value, version: u64, deleted: u8| {
        json!({"team_id": team.0, "id": person(id), "properties": properties.to_string(),
            "is_identified": true, "created_at": "2024-01-01 00:00:00", "version": version, "is_deleted": deleted})
    };
    table(
        "persons",
        vec![
            row(1, json!({"plan": "stale"}), 1, 0),
            row(
                1,
                json!({"plan": "pro", "email": "one@example.com", "age": 30}),
                2,
                0,
            ),
            row(2, json!({"plan": "free", "age": 8}), 1, 0),
            row(3, json!({"plan": "gone"}), 1, 0),
            row(3, json!({"plan": "gone"}), 2, 1),
        ],
    )
    .await;
    table("person_overrides", vec![
        json!({"team_id": team.0, "distinct_id": "anon", "person_id": person(1), "version": 1, "is_deleted": 0}),
        json!({"team_id": team.0, "distinct_id": "u2", "person_id": person(9), "version": 1, "is_deleted": 0}),
        json!({"team_id": team.0, "distinct_id": "u2", "person_id": person(9), "version": 2, "is_deleted": 1}),
    ]).await;
    table("groups", vec![
        json!({"team_id": team.0, "type_index": 0, "group_key": "acme", "properties": "{\"size\":50}",
            "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0}),
        json!({"team_id": team.0, "type_index": 1, "group_key": "acme", "properties": "{\"size\":1}",
            "created_at": "2024-01-01 00:00:00", "version": 1, "is_deleted": 0}),
    ]).await;
    let member = |version, id| json!({"team_id": team.0, "cohort_id": 5, "version": version, "person_id": person(id)});
    table("cohort_members", vec![member(1, 2), member(2, 1)]).await;
    let block = |id: u128, first: &str, last: &str, clicks| {
        json!({"team_id": team.0, "session_id": "s1", "block_id": person(id), "window_id": "w", "distinct_id": "u1",
            "first_timestamp": first, "last_timestamp": last, "location": "x", "offset": 0, "length": 100,
            "event_count": 5, "click_count": clicks, "keypress_count": 1, "mouse_activity_count": 2,
            "console_log_count": 0, "console_warn_count": 0, "console_error_count": 1, "active_milliseconds": 900,
            "first_url": "https://example.com/", "snapshot_source": "web", "expires_at": "2100-01-01 00:00:00",
            "version": 1, "is_deleted": 0})
    };
    table(
        "replay_blocks",
        vec![
            block(1, "2024-03-01 09:00:00", "2024-03-01 09:00:10", 2),
            block(2, "2024-03-01 09:00:10", "2024-03-01 09:00:30", 3),
            with(
                block(3, "2024-03-01 08:00:00", "2024-03-01 09:00:30", 30),
                json!({"is_deleted": 1}),
            ),
            with(
                block(4, "2024-03-01 08:00:00", "2024-03-01 09:00:30", 30),
                json!({"expires_at": "2020-01-01 00:00:00"}),
            ),
        ],
    )
    .await;
    let mut env = Environment::new(team);
    env.group_types = vec![("company".into(), 0)];
    env.cohorts = vec![Cohort {
        id: 5,
        name: "fans".into(),
        version: 2,
    }];
    env.property_types = [
        (
            (PropertyOwner::Event, "price".into()),
            PropertyType::Numeric,
        ),
        ((PropertyOwner::Event, "ok".into()), PropertyType::Boolean),
        (
            (PropertyOwner::Event, "when".into()),
            PropertyType::DateTime,
        ),
        ((PropertyOwner::Person, "age".into()), PropertyType::Numeric),
        (
            (PropertyOwner::Group(0), "size".into()),
            PropertyType::Numeric,
        ),
    ]
    .into();
    env
}

/// Runs all, and reports every one that is wrong.
async fn check(context: &Context, env: &Environment, cases: &[(&str, &str)]) {
    let mut wrong = String::new();
    for (hogql, expected) in cases {
        let found = rows(context, env, hogql).await;
        if found != *expected {
            wrong.push_str(&format!(
                "{hogql}\n  expected {expected}\n  found    {found}\n"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

#[tokio::test]
async fn events_and_properties() {
    let context = common::context().await;
    let env = team(&context).await;
    check(&context, &env, &[
        ("SELECT count() FROM events", "[[6]]"),
        ("SELECT count(*), uniq(distinct_id), count(DISTINCT person_id) FROM events", "[[6,3,2]]"),
        ("SELECT elements_chain FROM events WHERE event = 'purchase' AND distinct_id = 'u2'", r#"[["new"]]"#),
        ("SELECT event, count() AS c FROM events GROUP BY event ORDER BY c DESC, event", r#"[["$pageview",3],["purchase",2],["$autocapture",1]]"#),
        ("SELECT properties.$browser AS b, count() FROM events GROUP BY 1 ORDER BY 2 DESC, 1", r#"[["Chrome",2],[null,2],["",1],["Safari",1]]"#),
        ("SELECT properties.price, properties.count, properties.ok, properties.nothing, properties.list, properties.deep.a.b, properties.missing FROM events WHERE properties.$pathname = '/docs'",
            r#"[[10.5,"7",true,null,"[1,\"two\"]","c",null]]"#),
        ("SELECT properties['quote'], properties.list[2], properties.deep.a FROM events WHERE properties.$pathname = '/docs'", r#"[["a\"b'c\\d\u0001é","two","{\"b\":\"c\"}"]]"#),
        ("SELECT sum(properties.price), avg(properties.count), max(toFloat(properties.count)) FROM events", "[[56.5,8,10]]"),
        // Numbers and texts, by PostHog's rules.
        ("SELECT count() FROM events WHERE properties.count = 7", "[[3]]"),
        ("SELECT count() FROM events WHERE properties.count > 8", "[[2]]"),
        ("SELECT count() FROM events WHERE properties.count > '8'", "[[1]]"),
        ("SELECT count() FROM events WHERE properties.price > '9'", "[[4]]"),
        ("SELECT count() FROM events WHERE properties.price = '10.5' AND properties.ok = 'true' AND properties.ok", "[[3]]"),
        ("SELECT count() FROM events WHERE properties.count IN (7, 9)", "[[4]]"),
        ("SELECT count() FROM events WHERE properties.price IN ('5', 20)", "[[2]]"),
        // A missing value is unlike any other.
        ("SELECT count() FROM events WHERE properties.$browser != 'Chrome'", "[[4]]"),
        ("SELECT count() FROM events WHERE properties.$browser NOT IN ('Chrome', 'Safari')", "[[3]]"),
        ("SELECT count() FROM events WHERE properties.$browser NOT LIKE '%rom%'", "[[4]]"),
        ("SELECT count() FROM events WHERE NOT (properties.$browser = 'Chrome')", "[[4]]"),
        ("SELECT count() FROM events WHERE properties.$browser = NULL", "[[2]]"),
        ("SELECT count() FROM events WHERE properties.$browser IS NOT NULL", "[[4]]"),
        ("SELECT count() FROM events WHERE properties.$browser = properties.missing", "[[2]]"),
        ("SELECT count() FROM events WHERE properties.$browser ILIKE '%CHR%' AND properties.$browser =~ '^C' AND properties.$browser =~* '^c'", "[[2]]"),
        ("SELECT count() FROM events WHERE properties.when > '2024-01-01' AND properties.when < now()", "[[3]]"),
        ("SELECT DISTINCT properties.when FROM events WHERE properties.when IS NOT NULL", r#"[["2024-03-01T12:00:00Z"]]"#),
        ("SELECT JSONExtractString(properties, '$browser') AS b, JSONExtract(properties, 'price', 'Float64') FROM events WHERE b = 'Safari'", r#"[["Safari",10.5]]"#),
        ("SELECT elements_chain_href, elements_chain_texts, elements_chain_elements FROM events WHERE event = '$autocapture'", r#"[["/buy",["Buy"],["a"]]]"#),
        ("SELECT count() FROM events WHERE $session_id = 's1' AND $window_id = 'w1' AND $group_0 = 'acme'", "[[2]]"),
    ]).await;
}

/// Some properties have a column. The answers must be those from the JSON.
#[tokio::test]
async fn property_columns_say_the_same_as_the_json() {
    let context = common::context().await;
    let team = testing::new_team(&context).await.id;
    let names = [
        "$current_url",
        "$pathname",
        "$host",
        "$referring_domain",
        "$browser",
        "$os",
        "$device_type",
        "$lib",
        "$screen_name",
        "$geoip_country_code",
        "$geoip_subdivision_1_code",
        "$geoip_city_name",
        "$browser_language",
        "$timezone",
        "utm_source",
        "utm_medium",
        "utm_campaign",
        "utm_content",
        "utm_term",
        "$window_id",
        "$event_type",
        "$feature_flag",
        "$feature_flag_response",
        "gclid",
    ];
    let values = [
        r#"null"#,
        r#""""#,
        r#""a""#,
        r#"" A b ""#,
        r#""null""#,
        "5",
        "5.0",
        "1e3",
        "-0.10",
        "12345678901234567890",
        "true",
        "false",
        "[]",
        r#"[1, "a", null]"#,
        "{}",
        r#"{"b": {"c": [1.50]}}"#,
        r#""q\"uo\\te\n""#,
        r#""\u00e9\u0000\ud83d\ude00""#,
        r#""é😀""#,
    ];
    let mut rows = Vec::new();
    for (index, value) in values.iter().enumerate() {
        let all: Vec<String> = names
            .iter()
            .map(|name| format!("\"{name}\": {value}"))
            .collect();
        let mut row = event(
            team,
            "x",
            &index.to_string(),
            "2024-03-01 09:00:00",
            json!({}),
        );
        row["properties"] = format!("{{{}}}", all.join(", ")).into();
        rows.push(row);
    }
    let strange = [
        "{}",
        "",
        "[]",
        r#"{"utm_source": "a", "utm_source": "b"}"#,
        r#"{"UTM_SOURCE": 1}"#,
    ];
    for (index, text) in strange.iter().enumerate() {
        let mut row = event(
            team,
            "x",
            &format!("s{index}"),
            "2024-03-01 09:00:00",
            json!({}),
        );
        row["properties"] = (*text).into();
        rows.push(row);
    }
    insert(&context.clickhouse, "events", &rows).await;
    let env = Environment::new(team);
    for name in names {
        let query = format!(
            "SELECT properties.{name}, JSONExtract(properties, '{name}', 'Nullable(String)') FROM events ORDER BY distinct_id"
        );
        let parsed = app_query::hogql::parse_query(&query).unwrap();
        let sql = app_query::hogql::compile(&parsed, &env, &Default::default())
            .unwrap()
            .sql;
        assert!(sql.contains("(SELECT *, p_"), "{name} has no column: {sql}");
        let found = common::run(&context, &env, &query).await.unwrap().rows;
        assert_eq!(found.len(), values.len() + strange.len());
        for row in &found {
            assert_eq!(row[0], row[1], "{name}");
        }
        assert!(found.iter().filter(|row| !row[0].is_null()).count() >= values.len() - 1);
    }
}

/// Only looking for a property in the JSON of all takes long, not showing some events.
#[test]
fn queries_say_if_they_read_the_whole_json() {
    let env = Environment::new(TeamId(1));
    for (query, expected) in [
        (
            "SELECT count() FROM events WHERE properties.$insert_id = 'a'",
            true,
        ),
        (
            "SELECT count() FROM events WHERE properties.$set.plan = 'a'",
            true,
        ),
        ("SELECT max(session.$entry_utm_source) FROM events", false),
        (
            "SELECT count() FROM events WHERE properties.$os_version = '1'",
            false,
        ),
        (
            "SELECT count() FROM events WHERE properties.plan = 'a'",
            false,
        ),
        ("SELECT properties FROM events LIMIT 10", false),
        (
            "SELECT properties.$set, properties.plan FROM persons",
            false,
        ),
    ] {
        let parsed = app_query::hogql::parse_query(query).unwrap();
        let compiled = app_query::hogql::compile(&parsed, &env, &Default::default()).unwrap();
        assert_eq!(compiled.reads_whole_json(), expected, "{query}");
    }
}

/// Those of the SDKs too, except for some that are large or that nobody filters by. The
/// answers must be the same from wherever they come.
#[tokio::test]
async fn dollar_properties_say_the_same_as_the_json() {
    let context = common::context().await;
    let team = testing::new_team(&context).await.id;
    let long = format!(r#"{{"$a": "{}"}}"#, "x".repeat(100_000));
    let texts = [
        r#"{"$a": "x", "a": "no", "$b": {"$a": "deep"}, "$raw_user_agent": "Mozilla/5.0"}"#,
        r#"{"$a": 1.50, "$set": {"$a": "inner"}, "$insert_id": "id-1"}"#,
        r#"{"$a": 12345678901234567890123, "$b": true, "$browser": {"name": "nested"}}"#,
        r#"{"$a": null, "$b": [1, {"c": null}], "$raw_user_agent": null}"#,
        r#"{"$a": "", "$raw_user_agent": ""}"#,
        r#"{"$a": "q\"uo\\te\n\u00e9\u0000", "$q\"u.o": "odd", "$ключ": "é😀", "$": "only"}"#,
        r#"{"$a": "first", "$a": "second"}"#,
        r#"{"$\u0061": "escaped name"}"#,
        r#"{"$feature/beta": "test", "$groups": {"company": "acme"}}"#,
        r#"{"$a": false, "$b": 0, "$insert_id": 0, "$groups": {"company": false}}"#,
        r#"{"$a": {}, "$b": [], "$insert_id": "", "$groups": {}}"#,
        r#"{"$insert_id": null, "$groups": null, "$set": null}"#,
        long.as_str(),
        "{}",
        "[]",
        "",
        "not json",
        r#"{"$a": "cut"#,
    ];
    let rows: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let id = format!("{index:02}");
            let mut row = event(team, "x", &id, "2024-03-01 09:00:00", json!({}));
            row["properties"] = (*text).into();
            row
        })
        .collect();
    insert(&context.clickhouse, "events", &rows).await;
    let env = Environment::new(team);
    for (column, path) in [
        ("p_dollar", vec!["$a"]),
        ("p_dollar", vec!["$b"]),
        ("p_dollar", vec!["$b", "$a"]),
        ("p_dollar", vec!["$q\"u.o"]),
        ("p_dollar", vec!["$ключ"]),
        ("p_dollar", vec!["$"]),
        ("p_dollar", vec!["$feature/beta"]),
        ("p_dollar", vec!["$missing"]),
        ("p_raw_user_agent", vec!["$raw_user_agent"]),
        // These are not in the smaller JSON.
        ("properties", vec!["$set", "$a"]),
        ("properties", vec!["$insert_id"]),
        ("properties", vec!["$groups", "company"]),
        ("properties", vec!["$browser", "name"]),
    ] {
        let (mut own, mut whole) = ("properties".to_owned(), String::new());
        for part in &path {
            own += &format!(".`{part}`");
            whole += &format!("'{part}', ");
        }
        let query = format!(
            "SELECT {own}, JSONExtract(properties, {whole}'Nullable(String)') FROM events ORDER BY distinct_id"
        );
        let only = app_query::hogql::parse_query(&format!("SELECT {own} FROM events")).unwrap();
        let only = app_query::hogql::compile(&only, &env, &Default::default()).unwrap();
        assert!(only.sql.contains(&format!("r.{column}")), "{}", only.sql);
        assert_eq!(only.reads_whole_json(), column == "properties", "{path:?}");
        let found = common::run(&context, &env, &query).await.unwrap().rows;
        assert_eq!(found.len(), texts.len());
        for row in &found {
            assert_eq!(row[0], row[1], "{path:?}");
        }
        let known = found.iter().filter(|row| !row[0].is_null()).count();
        assert_eq!(known > 0, path != ["$missing"], "{path:?}");
    }
}

/// Those of the team itself are in a smaller JSON. The answers must be the same.
#[tokio::test]
async fn custom_properties_say_the_same_as_the_json() {
    let context = common::context().await;
    let team = testing::new_team(&context).await.id;
    let texts = [
        r#"{"$a": "x", "plan": "pro", "$b": {"plan": "no"}}"#,
        r#"{"plan": "q\"uo\\te\n\u00e9\u0000", "$plan": 1}"#,
        r#"{"plan": 1.50, "n": {"list": [1, {"deep $x": null}]}}"#,
        r#"{"plan": null, "pl\"an": 1, "p,l:a}n": "z", "": "nothing", "ключ": "é😀"}"#,
        r#"{"plan": "first", "plan": "second"}"#,
        r#"{"plan": [], "n": {}}"#,
        r#"{"$only": "ours"}"#,
        "{}",
        "[]",
        "",
        "not json",
    ];
    let rows: Vec<_> = texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let id = format!("{index:02}");
            let mut row = event(team, "x", &id, "2024-03-01 09:00:00", json!({}));
            row["properties"] = (*text).into();
            row
        })
        .collect();
    insert(&context.clickhouse, "events", &rows).await;
    let env = Environment::new(team);
    for path in [
        vec!["plan"],
        vec!["n"],
        vec!["n", "list"],
        vec!["pl\"an"],
        vec!["p,l:a}n"],
        vec!["ключ"],
        vec!["missing"],
    ] {
        let (mut own, mut whole) = ("properties".to_owned(), String::new());
        for part in &path {
            own += &format!(".`{part}`");
            whole += &format!("'{part}', ");
        }
        let query = format!(
            "SELECT {own}, JSONExtract(properties, {whole}'Nullable(String)') FROM events ORDER BY distinct_id"
        );
        let parsed = app_query::hogql::parse_query(&query).unwrap();
        let compiled = app_query::hogql::compile(&parsed, &env, &Default::default()).unwrap();
        assert!(compiled.sql.contains("r.p_custom"), "{}", compiled.sql);
        let found = common::run(&context, &env, &query).await.unwrap().rows;
        assert_eq!(found.len(), texts.len());
        for row in &found {
            assert_eq!(row[0], row[1], "{path:?}");
        }
        let known = found.iter().filter(|row| !row[0].is_null()).count();
        assert_eq!(known > 0, path != ["missing"], "{path:?}");
    }
}

#[tokio::test]
async fn persons_groups_cohorts() {
    let context = common::context().await;
    let mut env = team(&context).await;
    check(&context, &env, &[
        ("SELECT person.properties.plan AS plan, count() FROM events GROUP BY plan ORDER BY plan", r#"[["free",2],["pro",4]]"#),
        ("SELECT person.properties.email, uniq(person_id), any(person.id = person_id) FROM events WHERE person.properties.age > 10 GROUP BY 1", r#"[["one@example.com",1,1]]"#),
        ("SELECT id, properties.plan, created_at FROM persons ORDER BY properties.age", &format!(
            r#"[["{}","free","2024-01-01T00:00:00Z"],["{}","pro","2024-01-01T00:00:00Z"]]"#, person(2), person(1))),
        ("SELECT count() FROM events WHERE event_person_id != person_id", "[[1]]"),
        ("SELECT company.properties.size AS s, count() FROM events GROUP BY s ORDER BY s", "[[50,4],[null,2]]"),
        ("SELECT group_0.properties.size + 1 FROM events WHERE $group_0 = 'acme' LIMIT 1", "[[51]]"),
        // Group type 0 has a size that is a number. Here all types are together.
        ("SELECT toTypeName(properties.size) FROM groups LIMIT 1", r#"[["Nullable(String)"]]"#),
        ("SELECT index, key, properties.size FROM groups ORDER BY index", r#"[[0,"acme","50"],[1,"acme","1"]]"#),
        ("SELECT count() FROM events WHERE person_id IN COHORT 5", "[[4]]"),
        ("SELECT count() FROM events WHERE person_id NOT IN COHORT 'fans'", "[[2]]"),
        ("SELECT count(), any(cohort_id) FROM cohort_people", "[[1,5]]"),
        ("SELECT p.properties.plan, count() FROM events e JOIN persons p ON e.person_id = p.id GROUP BY 1 ORDER BY 1", r#"[["free",2],["pro",4]]"#),
    ]).await;
    env.person_properties_current = false;
    check(&context, &env, &[
        ("SELECT person.properties.plan AS plan, count() FROM events GROUP BY plan ORDER BY plan", r#"[["old",6]]"#),
        ("SELECT count() FROM events WHERE person.id IN COHORT 5", "[[4]]"),
    ]).await;
}

#[tokio::test]
async fn sessions_and_replays() {
    let context = common::context().await;
    let env = team(&context).await;
    check(&context, &env, &[
        ("SELECT session_id, $session_duration, $pageview_count, $is_bounce, $entry_pathname, $end_pathname, $num_uniq_urls FROM sessions ORDER BY $start_timestamp",
            r#"[["s1",20,2,false,"/","/docs",2],["s1b",0,0,null,null,null,0],["s2",3600,1,false,"/","/",1]]"#),
        ("SELECT session_id, distinct_id, $entry_utm_source, $entry_hostname FROM sessions WHERE $start_timestamp >= '2024-03-02'", r#"[["s2","u2","news","example.com"]]"#),
        // Only limits that every row must meet can limit what is read.
        ("SELECT count() FROM sessions WHERE $start_timestamp > '2030-01-01' OR $pageview_count > 0", "[[2]]"),
        ("SELECT count() FROM sessions WHERE NOT ($start_timestamp > '2030-01-01')", "[[3]]"),
        ("SELECT session.$session_duration, count() FROM events WHERE timestamp >= '2024-03-01' AND timestamp < '2024-03-02' GROUP BY 1 ORDER BY 1", "[[0,1],[20,2]]"),
        ("SELECT session_id, start_time, end_time, click_count, console_error_count, message_count, first_url FROM session_replay_events",
            r#"[["s1","2024-03-01T09:00:00Z","2024-03-01T09:00:30Z",5,2,2,"https://example.com/"]]"#),
        ("SELECT count() FROM session_replay_events WHERE start_time > '2024-03-01 09:00:05'", "[[0]]"),
        ("SELECT count() FROM events e JOIN session_replay_events r ON r.session_id = e.$session_id", "[[2]]"),
        ("SELECT session_id, argMinMerge(first_url) AS first_url, argMinMerge(r.snapshot_source) = 'web' FROM raw_session_replay_events r GROUP BY session_id",
            r#"[["s1","https://example.com/",1]]"#),
        ("SELECT session_id, person.properties.email, person_id = person.id, click_count FROM session_replay_events WHERE start_time > '2024-03-01'",
            r#"[["s1","one@example.com",1,5]]"#),
        ("SELECT count() FROM session_replay_events r WHERE r.person.properties.plan = 'free' AND start_time > '2024-01-01'", "[[0]]"),
    ]).await;
}

/// Tables that PostHog has and we make from others.
#[tokio::test]
async fn distinct_ids_members_and_moved_times() {
    let context = common::context().await;
    let env = team(&context).await;
    let (one, two) = (person(1), person(2));
    let ids = format!(r#"[["anon","{one}"],["u1","{one}"],["u2","{two}"]]"#);
    let member = format!(r#"[["{one}",1]]"#);
    check(&context, &env, &[
        ("SELECT distinct_id, person_id FROM person_distinct_ids ORDER BY distinct_id", &ids),
        ("SELECT distinct_id, argMax(person_id, version) FROM raw_person_distinct_ids GROUP BY distinct_id HAVING argMax(is_deleted, version) = 0 ORDER BY 1", &ids),
        ("SELECT p.properties.plan, count() FROM person_distinct_ids d JOIN persons p ON p.id = d.person_id GROUP BY 1 ORDER BY 1",
            r#"[["free",1],["pro",2]]"#),
        ("SELECT properties.plan, last_seen_at FROM persons ORDER BY 1",
            r#"[["free","2024-03-02T10:00:00Z"],["pro","2024-03-01T23:30:00Z"]]"#),
        // A missing value is found if the subquery has one too.
        ("SELECT count() FROM events WHERE properties.$browser IN (SELECT properties.$browser FROM events WHERE event = 'purchase')", "[[2]]"),
        ("SELECT count() FROM events WHERE properties.$browser NOT IN (SELECT properties.$browser FROM events WHERE event = 'purchase')", "[[4]]"),
        ("SELECT count() FROM events WHERE properties.$browser NOT IN (SELECT 'Chrome')", "[[4]]"),
        ("SELECT person_id, sum(sign) FROM raw_cohort_people WHERE cohort_id = 5 AND version = 2 GROUP BY person_id", &member),
        ("SELECT count() FROM events WHERE timestamp >= '2024-03-08' - INTERVAL 7 DAY AND timestamp < INTERVAL 1 DAY + '2024-03-01 00:00:00'", "[[3]]"),
    ]).await;
}

/// Nobody for a recording without events, and one person if there were several.
#[tokio::test]
async fn people_of_recordings() {
    let context = common::context().await;
    let env = Environment::new(testing::new_team(&context).await.id);
    let block = |id: u128, session: &str, distinct_id: &str, first: &str| {
        json!({"team_id": env.team.0, "session_id": session, "block_id": person(id), "window_id": "w",
            "distinct_id": distinct_id, "first_timestamp": first, "last_timestamp": first, "location": "x",
            "offset": 0, "length": 1, "event_count": 1, "click_count": 1, "keypress_count": 0,
            "mouse_activity_count": 0, "console_log_count": 0, "console_warn_count": 0,
            "console_error_count": 0, "active_milliseconds": 1, "first_url": "", "snapshot_source": "web",
            "expires_at": "2100-01-01 00:00:00", "version": 1, "is_deleted": 0})
    };
    let blocks = [
        block(1, "quiet", "silent", "2024-03-01 09:00:00"),
        block(2, "two", "before", "2024-03-01 09:00:00"),
        block(3, "two", "after", "2024-03-01 09:05:00"),
    ];
    insert(&context.clickhouse, "replay_blocks", &blocks).await;
    // The event is of the day before the recording.
    let seen = |name: &str, id| {
        with(
            event(env.team, "e", name, "2024-02-29 23:00:00", json!({})),
            json!({"person_id": person(id)}),
        )
    };
    let events = [seen("before", 4), seen("after", 5), seen("before", 4)];
    insert(&context.clickhouse, "events", &events).await;
    let expected = format!(r#"[["quiet",null,null,1],["two","{}",null,2]]"#, person(5));
    check(&context, &env, &[(
        "SELECT session_id, person_id, person.properties.email, click_count FROM session_replay_events \
         WHERE start_time >= '2024-03-01' ORDER BY session_id",
        &expected,
    )]).await;
}

/// What PostHog's users expect to be there, and what to write in its place.
#[test]
fn errors_say_what_to_write() {
    let env = Environment::new(TeamId(1));
    for (hogql, expected) in [
        ("SELECT day FROM events", "Write `toDate(timestamp)`."),
        (
            "SELECT month FROM sessions",
            "Write `toStartOfMonth($start_timestamp)`.",
        ),
        ("SELECT id FROM events", "The id of an event is `uuid`."),
        ("SELECT browser FROM events", "Write `properties.$browser`."),
        (
            "SELECT revenue FROM events",
            "For a property, write `properties.revenue`.",
        ),
        (
            "SELECT project_id FROM events",
            "A query only sees its own project.",
        ),
        ("SELECT group_key FROM groups", "It is called `key`."),
        ("SELECT 1 FROM teams", "There are `events`, `persons`"),
        ("SELECT 1 FROM event", "Did you mean `events`?"),
        (
            "SELECT 1 FROM system.feature_flags",
            "only the API has them",
        ),
        ("SELECT 'x' - INTERVAL 7 DAY", "Write a time such as"),
        (
            "SELECT event + INTERVAL 7 DAY FROM events",
            "put `toDateTime(...)` around it",
        ),
        ("SELECT toIntervalDay('x')", "Write a number"),
        (
            "SELECT toStartOfWeek(timestamp, 'monday') FROM events",
            "Write `1` for weeks",
        ),
        (
            "SELECT <source> AS s FROM events",
            "If this is a gap of a template",
        ),
        (
            "SELECT 1 FROM events WHERE $session_id IN (<session ids>)",
            "If this is a gap of a template",
        ),
        (
            "SELECT 1 FROM <your corpus>",
            "If this is a gap of a template",
        ),
        (
            "SELECT 1 FROM events WHERE timestamp > %(start)s",
            "If this is a gap of a template",
        ),
        (
            "SELECT 1 FROM events WHERE team_id IN ({{team_ids}})",
            "If this is a gap of a template",
        ),
    ] {
        let made = parse_query(hogql).and_then(|query| compile(&query, &env, &Options::default()));
        let Err(error) = made else {
            panic!("{hogql} runs")
        };
        let text = error.describe(hogql);
        assert!(
            text.contains(expected) && text.contains("(line 1"),
            "{hogql}\n{text}"
        );
    }
}

/// What PostHog's own documentation tells people to write.
#[tokio::test]
async fn bots_issues_and_calls_of_models() {
    let context = common::context().await;
    let mut env = Environment::new(testing::new_team(&context).await.id);
    let (old, new) = (person(7).to_string(), person(8).to_string());
    let time = "2024-03-01 09:00:00";
    let google = "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
    let rows = [
        (
            "$pageview",
            json!({"$raw_user_agent": google, "$lib": "web"}),
        ),
        ("$exception", json!({"$exception_issue_id": old})),
        ("$exception", json!({"$exception_issue_id": new})),
        (
            "$ai_generation",
            json!({"$ai_trace_id": "t1", "$ai_model": "m", "$ai_input": [{"role": "user"}],
                "$ai_input_tokens": 12, "$ai_is_error": true}),
        ),
    ];
    let rows = rows.map(|(name, properties)| event(env.team, name, "u1", time, properties));
    insert(&context.clickhouse, "events", &rows).await;
    env.merged_issues = vec![(old, new.clone())];
    let merged = format!(r#"[["{new}",2]]"#);
    let agent = format!(
        "SELECT isLikelyBot('{google}'), getBotName('{google}'), getTrafficType('curl/8.1', '1.2.3.4'), \
         getBotType('Mozilla/5.0 (Macintosh)'), getTrafficCategory('')"
    );
    check(&context, &env, &[
        ("SELECT $virt_is_bot, $virt_bot_name, $virt_bot_operator FROM events WHERE $virt_traffic_type != 'Regular' AND event = '$pageview'",
            r#"[[true,"Googlebot","Google"]]"#),
        (&agent, r#"[[true,"Googlebot","Automation","","no_user_agent"]]"#),
        ("SELECT issue_id, count() FROM events WHERE issue_id IS NOT NULL GROUP BY issue_id", &merged),
        ("SELECT a.trace_id, a.model, a.input, a.input_tokens, a.output, a.is_error FROM posthog.ai_events AS a \
            WHERE a.trace_id IN (SELECT properties.$ai_trace_id FROM events) ORDER BY a.timestamp",
            r#"[["t1","m","[{\"role\":\"user\"}]",12,null,true]]"#),
    ]).await;
}

#[tokio::test]
async fn time_zones() {
    let context = common::context().await;
    let mut env = team(&context).await;
    env.timezone = chrono_tz::Tz::Europe__Berlin;
    check(&context, &env, &[
        ("SELECT toStartOfDay(timestamp) AS day, count() FROM events GROUP BY day ORDER BY day",
            r#"[["2024-02-29T00:00:00+01:00",1],["2024-03-01T00:00:00+01:00",2],["2024-03-02T00:00:00+01:00",3]]"#),
        ("SELECT toStartOfDay(timestamp, 'UTC') AS day, count() FROM events GROUP BY day ORDER BY day",
            r#"[["2024-02-29T01:00:00+01:00",1],["2024-03-01T01:00:00+01:00",3],["2024-03-02T01:00:00+01:00",2]]"#),
        ("SELECT toHour(timestamp, 'Asia/Tokyo'), toStartOfHour(timestamp, 'UTC') = toStartOfHour(timestamp), toStartOfWeek(timestamp, 1, 'UTC') FROM events ORDER BY timestamp LIMIT 1", r#"[[21,1,"2024-02-26"]]"#),
        ("SELECT toDate(timestamp) AS day, count() FROM events GROUP BY day ORDER BY day", r#"[["2024-02-29",1],["2024-03-01",2],["2024-03-02",3]]"#),
        ("SELECT timestamp, toHour(timestamp), toString(timestamp) FROM events WHERE event = 'purchase' ORDER BY timestamp LIMIT 1",
            r#"[["2024-03-02T00:30:00+01:00",0,"2024-03-02 00:30:00.000000"]]"#),
        ("SELECT count() FROM events WHERE timestamp >= '2024-03-02'", "[[3]]"),
        ("SELECT count() FROM events WHERE timestamp >= toDateTime('2024-03-02 00:00:00', 'UTC')", "[[2]]"),
        ("SELECT count() FROM events WHERE toDate(timestamp) = '2024-03-02'", "[[3]]"),
        ("SELECT t FROM (SELECT min(timestamp) AS t FROM events)", r#"[["2024-02-29T13:00:00+01:00"]]"#),
        ("SELECT groupArray(t) FROM (SELECT timestamp AS t FROM events ORDER BY t LIMIT 1)", r#"[[["2024-02-29T13:00:00+01:00"]]]"#),
        ("SELECT toStartOfWeek(timestamp) AS w, dateTrunc('month', timestamp) AS m, count() FROM events GROUP BY w, m ORDER BY m", r#"[["2024-02-25","2024-02-01",1],["2024-02-25","2024-03-01",5]]"#),
        ("SELECT timestamp + INTERVAL 1 DAY, timestamp - 60 FROM events ORDER BY timestamp LIMIT 1", r#"[["2024-03-01T13:00:00+01:00","2024-02-29T12:59:00+01:00"]]"#),
        ("SELECT toDateTime('2024-07-01 12:00:00'), toDate('2024-07-01')", r#"[["2024-07-01T12:00:00+02:00","2024-07-01"]]"#),
    ]).await;
    env.week_starts_monday = true;
    check(
        &context,
        &env,
        &[(
            "SELECT DISTINCT toStartOfWeek(timestamp) FROM events",
            r#"[["2024-02-26"]]"#,
        )],
    )
    .await;
}

#[tokio::test]
async fn shapes_of_queries() {
    let context = common::context().await;
    let env = team(&context).await;
    check(&context, &env, &[
        ("SELECT 1, 'a', 1.5, true, NULL, [1, 2], (1, 'b'), -3", r#"[[1,"a",1.5,true,null,[1,2],[1,"b"],-3]]"#),
        ("WITH a AS (SELECT event, count() AS c FROM events GROUP BY event) SELECT event FROM a WHERE c = 2", r#"[["purchase"]]"#),
        ("WITH a AS (SELECT distinct_id AS id FROM events WHERE event = 'purchase') SELECT count() FROM events WHERE distinct_id IN a", "[[5]]"),
        ("WITH 2 AS two, two * 3 AS six SELECT six, two", "[[6,2]]"),
        ("WITH a AS (SELECT 1 AS x), b AS (SELECT x + 1 AS y FROM a) SELECT x, y FROM a CROSS JOIN b", "[[1,2]]"),
        ("SELECT count() FROM events WHERE distinct_id IN (SELECT distinct_id FROM events WHERE event = 'purchase')", "[[5]]"),
        ("SELECT (SELECT count() FROM events) AS n", "[[6]]"),
        ("(SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 2) ORDER BY x", "[[1],[2],[2]]"),
        ("SELECT dateAdd('day', 1, toDate('2024-01-31')), dateSub(toDate('2024-01-31'), INTERVAL 1 MONTH)", r#"[["2024-02-01","2023-12-31"]]"#),
("SELECT y FROM (WITH a AS (SELECT 1 AS x) SELECT x AS y FROM a UNION ALL SELECT x + 1 FROM a) ORDER BY y", "[[1],[2]]"),
("(SELECT 1 AS x UNION ALL WITH a AS (SELECT 2 AS y) SELECT y FROM a) ORDER BY x", "[[1],[2]]"),
("SELECT * FROM (SELECT 1 AS x UNION DISTINCT SELECT 1) AS u", "[[1]]"),
        ("(SELECT 1 AS x UNION ALL SELECT 2) ORDER BY x DESC LIMIT 1", "[[2]]"),
        ("SELECT a.event, b.n FROM (SELECT DISTINCT event FROM events) a LEFT JOIN (SELECT 'purchase' AS event, 7 AS n) b ON a.event = b.event ORDER BY 1", r#"[["$autocapture",0],["$pageview",0],["purchase",7]]"#),
        ("SELECT event, n FROM (SELECT DISTINCT event FROM events) a JOIN (SELECT 'purchase' AS event, 7 AS n) b USING (event)", r#"[["purchase",7]]"#),
        ("SELECT distinct_id, row_number() OVER (PARTITION BY distinct_id ORDER BY timestamp) AS n FROM events ORDER BY 1, 2", r#"[["anon",1],["u1",1],["u1",2],["u1",3],["u2",1],["u2",2]]"#),
        ("SELECT distinct_id, sum(1) OVER w FROM events WINDOW w AS (PARTITION BY distinct_id) ORDER BY 1 LIMIT 1", r#"[["anon",1]]"#),
        ("SELECT distinct_id, lagInFrame(event) OVER (PARTITION BY distinct_id ORDER BY timestamp ROWS BETWEEN 1 PRECEDING AND 1 PRECEDING) FROM events WHERE distinct_id = 'u2' ORDER BY timestamp", r#"[["u2",""],["u2","$pageview"]]"#),
        ("SELECT arrayMap(x -> x * 2, [1, 2]), arrayFilter((x, i) -> i > 1, ['a', 'b'], [1, 2]), arrayJoin([1, 2])", r#"[[[2,4],["b"],1],[[2,4],["b"],2]]"#),
        ("SELECT x, y FROM (SELECT [1, 2] AS a) ARRAY JOIN a AS x, arrayEnumerate(a) AS y", "[[1,1],[2,2]]"),
        ("SELECT CASE WHEN event = 'purchase' THEN 'buy' ELSE 'other' END AS k, count() FROM events GROUP BY k ORDER BY k", r#"[["buy",2],["other",4]]"#),
        ("SELECT CASE event WHEN 'purchase' THEN 1 END AS k, count() FROM events GROUP BY k ORDER BY k", "[[1,2],[null,4]]"),
        ("SELECT event, count() FROM events GROUP BY event HAVING count() > 2", r#"[["$pageview",3]]"#),
        ("SELECT countIf(event = 'purchase'), sumIf(properties.price, event = 'purchase'), count() FILTER (WHERE event = 'purchase') FROM events", "[[2,25,2]]"),
        ("SELECT quantile(0.5)(properties.price), topK(1)(event) FROM events", r#"[[10.5,["$pageview"]]]"#),
        ("SELECT uniqMerge(s) FROM (SELECT uniqState(distinct_id) AS s FROM events GROUP BY event)", "[[3]]"),
        ("SELECT event, timestamp FROM events ORDER BY timestamp LIMIT 1 BY event", r#"[["$autocapture","2024-02-29T12:00:00Z"],["$pageview","2024-03-01T09:00:00Z"],["purchase","2024-03-01T23:30:00Z"]]"#),
        ("SELECT event FROM events ORDER BY timestamp LIMIT 1 OFFSET 1", r#"[["$pageview"]]"#),
        ("SELECT concat('a', NULL, 1, properties.missing) FROM events LIMIT 1", r#"[["a1"]]"#),
        ("SELECT 'a' || 'b', ifNull(NULL, 3), 5 % 3, 7 / 2, coalesce(NULL, 'x'), if(1 > 2, 'a', 'b')", r#"[["ab",3,2,3.5,"x","b"]]"#),
        ("SELECT t.1, t.2 FROM (SELECT (1, 'a') AS t)", r#"[[1,"a"]]"#),
        ("SELECT event AS properties FROM events WHERE properties = 'purchase' LIMIT 1", r#"[["purchase"]]"#),
        ("SELECT toInt('5'), toInt('x'), toFloat('1.5'), toString(5), 'a'::String, '7'::int, toUUID('x')", r#"[[5,null,1.5,"5","a",7,null]]"#),
        ("SELECT arraySum([1, 2]), arrayReduce('sum', [1, 2]), arrayReduce('quantile(0.5)', [1, 3])", "[[3,3,2]]"),
        ("SELECT sortableSemver('1.10.0') > sortableSemver('1.9.0'), sortableSemver('v2.0.0-rc1')", "[[1,[2,0,0]]]"),
        ("SELECT windowFunnel(86400)(toDateTime(timestamp), event = '$pageview', event = 'purchase') AS l, distinct_id FROM events GROUP BY distinct_id ORDER BY distinct_id", r#"[[0,"anon"],[2,"u1"],[2,"u2"]]"#),
        ("SELECT split_part('a/b/c', '/', 2), split_part('a', '/', 2), split_part(NULL, '/', 1), port('http://example.com:81/'), positionCaseInsensitive('xAB', 'ab'), positionCaseInsensitiveUTF8('éÄb', 'äB'), countSubstringsCaseInsensitive('aAa', 'A'), mapExists((k, v) -> v > 1, map('a', 2))", r#"[["b","","",81,2,2,3,1]]"#),
        ("SELECT 'ÄbC' ILIKE 'äB%', ilike('x', 'X'), notILike('a', '%B'), multiSearchAnyCaseInsensitive('xAb', ['AB', 'z']), multiSearchFirstIndexCaseInsensitive('xAb', arrayMap(x -> x, ['z', 'AB'])), hasTokenCaseInsensitive('a Bc', 'bC')", "[[1,1,1,1,2,1]]"),
        ("SELECT date_part('month', toDate('2024-02-03')), concat_ws('-', 'a', 'b'), every(x > 0), regexpExtract('a1b2', '([a-z])([0-9])', 2) FROM (SELECT arrayJoin([1, 2]) AS x)", r#"[[2,"a-b",1,"1"]]"#),
        ("SELECT accurateCast((1, 'a'), 'Tuple(n Int64, s String)'), JSONExtract('{\"a\": [1]}', 'a', ' Array( Int64 )')", r#"[[{"n":1,"s":"a"},[1]]]"#),
        ("SELECT x BETWEEN 2 AND 3, x NOT BETWEEN 2 AND 3, CASE x WHEN 1 THEN 'one' WHEN NULL THEN 'none' ELSE 'more' END FROM (SELECT arrayJoin([1, 3, NULL]) AS x)", r#"[[0,1,"one"],[1,0,"more"],[0,0,"none"]]"#),
        ("SELECT a = b, a != b FROM (SELECT arrayJoin([(1, 1), (1, 2), (NULL, 1), (NULL, NULL)]) AS t, t.1 AS a, t.2 AS b)", "[[1,0],[0,1],[0,1],[1,0]]"),
        ("SELECT length(range(3)), 1 IN (1, 2), 3 NOT IN (1, 2), 1 IN [1], 5 BETWEEN 1 AND 9, (1, 2) IN ((1, 2), (3, 4))", "[[3,1,1,1,1,1]]"),
        ("SELECT dateDiff('day', toDate('2024-01-01'), toDate('2024-02-01')), formatDateTime(toDateTime('2024-01-02'), '%Y/%m')", r#"[[31,"2024/01"]]"#),
        ("SELECT number FROM numbers(3)", "[[0],[1],[2]]"),
        ("SELECT n.number FROM numbers(5, 2) AS n", "[[5],[6]]"),
        ("SELECT trimRight('/a/?#', '/?#'), trimLeft('  a')", "[[\"/a\",\"a\"]]"),
        ("SELECT number, number AS n FROM (SELECT arrayJoin(range(3)) AS number) ORDER BY n DESC", "[[2,2],[1,1],[0,0]]"),
    ]).await;
}

#[tokio::test]
async fn every_function_exists() {
    #[derive(serde::Deserialize)]
    struct Row {
        name: String,
    }
    let context = common::context().await;
    let known = context.clickhouse.statement(
        "SELECT name FROM system.functions UNION ALL SELECT alias_to AS name FROM system.functions",
    );
    let known: Vec<Row> = known.rows().await.unwrap();
    let known: std::collections::HashSet<String> = known.into_iter().map(|row| row.name).collect();
    let missing: Vec<_> = app_query::hogql::native_functions()
        .filter(|name| !known.contains(*name))
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[tokio::test]
async fn star_and_limits() {
    let context = common::context().await;
    let env = team(&context).await;
    let all = common::run(&context, &env, "SELECT * FROM events ORDER BY timestamp")
        .await
        .unwrap();
    assert_eq!(
        all.columns[..4],
        ["uuid", "event", "properties", "timestamp"]
    );
    assert_eq!((all.rows.len(), all.has_more), (6, false));
    for table in [
        "persons",
        "groups",
        "sessions",
        "cohort_people",
        "session_replay_events",
    ] {
        let all = common::run(&context, &env, &format!("SELECT * FROM {table}"))
            .await
            .unwrap();
        assert!(!all.rows.is_empty(), "{table}");
    }
    let many = "SELECT arrayJoin(range(200)) AS n";
    let first = common::run(&context, &env, many).await.unwrap();
    assert_eq!((first.rows.len(), first.has_more), (100, true));
    let own = common::run(
        &context,
        &env,
        "SELECT arrayJoin(range(200)) AS n LIMIT 150",
    )
    .await
    .unwrap();
    assert_eq!((own.rows.len(), own.has_more), (150, false));
    let largest = common::run(
        &context,
        &env,
        "SELECT arrayJoin(range(60000)) AS n LIMIT 55000",
    )
    .await
    .unwrap();
    assert_eq!((largest.rows.len(), largest.has_more), (50_000, true));
    let _: TeamId = env.team;
}

/// What saved insights of PostHog have, apart from plain SQL.
#[tokio::test]
async fn habits_of_posthog() {
    let context = common::context().await;
    let env = team(&context).await;
    let own = env.team.0;
    let answer = |question: &str, properties: serde_json::Value| {
        let time = format!("2024-03-05 1{question}:00:00");
        event(env.team, "survey sent", "u1", &time, properties)
    };
    let survey = [
        answer(
            "0",
            json!({"$survey_id": "s", "$survey_submission_id": "one", "$survey_response_a": "good"}),
        ),
        answer(
            "1",
            json!({"$survey_id": "s", "$survey_submission_id": "one", "$survey_response_a": "good",
            "$survey_response_b": ["x", "y"], "$survey_questions": [{"id": "a"}, {"id": "b"}]}),
        ),
        answer(
            "2",
            json!({"$survey_id": "s", "$survey_response": "old", "$survey_response_1": ["z"]}),
        ),
        answer(
            "3",
            json!({"$survey_id": "other", "$survey_response": "no"}),
        ),
    ];
    insert(&context.clickhouse, "events", &survey).await;
    let mine = format!("[[{own}]]");
    let of_survey = |select: &str| {
        format!(
            "SELECT {select} FROM events WHERE uniqueSurveySubmissionsFilter('s') ORDER BY timestamp"
        )
    };
    let first = of_survey("getSurveyResponse(0, 'a')");
    let by_position = of_survey("getSurveyResponse(0)");
    let several = of_survey("getSurveyResponse(1, 'b', true)");
    check(
        &context,
        &env,
        &[
            ("SELECT DISTINCT team_id FROM events", &mine),
            ("SELECT count() FROM events WHERE team_id = 1 AND event = 'purchase'", "[[0]]"),
            ("SELECT count() FROM persons FINAL", "[[2]]"),
            ("SELECT count() FROM events AS e FINAL WHERE e.event = 'purchase'", "[[2]]"),
            (
                "SELECT DISTINCT pdi.person_id = person_id, pdi.person.properties.email FROM events \
                 WHERE pdi.distinct_id = 'u1' AND event = 'purchase'",
                r#"[[1,"one@example.com"]]"#,
            ),
            (
                "SELECT session_id, max(is_deleted) FROM raw_session_replay_events \
                 WHERE min_first_timestamp > '2024-01-01' AND _timestamp > '2024-01-01' GROUP BY session_id",
                r#"[["s1",0]]"#,
            ),
            ("SELECT count() FROM raw_groups", "[[2]]"),
            (&first, r#"[["good"],["old"]]"#),
            (&by_position, r#"[["good"],["old"]]"#),
            (&several, r#"[[["\"x\"","\"y\""]],[["\"z\""]]]"#),
            (
                "SELECT <a href={f'https://example.com{properties.$pathname}'} target='_blank'>Open it {event}</a> AS link \
                 FROM events WHERE properties.$pathname = '/docs'",
                r#"[[["__hx_tag","a","href","https://example.com/docs","target","_blank","children",["Open it ","$pageview"]]]]"#,
            ),
            ("SELECT <Sparkline data={[1, 2]} />, sparkline([3])",
                r#"[[["__hx_tag","Sparkline","data",[1,2]],["__hx_tag","Sparkline","data",[3]]]]"#),
            ("SELECT recordingButton('s1')", r#"[[["__hx_tag","RecordingButton","sessionId","s1"]]]"#),
        ],
    )
    .await;
}

/// Without results to compare: they are above, for each part of the language.
#[tokio::test]
async fn saved_insights_run() {
    let context = common::context().await;
    let mut env = team(&context).await;
    env.group_types = vec![("organization".into(), 0)];
    let mut wrong = String::new();
    let mut count = 0;
    for hogql in include_str!("saved_insights.txt").split("\n\n").skip(1) {
        count += 1;
        let options = Options {
            filters: Some(Filters::default()),
            ..Options::default()
        };
        let compiled = parse_query(hogql).and_then(|query| compile(&query, &env, &options));
        let result = match compiled {
            Err(error) => Err(error.describe(hogql)),
            Ok(compiled) => {
                let database = Database::of(&context);
                let limits = Limits::default();
                let result = execute(&database, &compiled, env.timezone, limits).await;
                result.map(drop).map_err(|error| format!("{error:?}"))
            }
        };
        if let Err(error) = result {
            wrong.push_str(&format!("{hogql}\n  {error}\n"));
        }
    }
    assert!(count > 40, "{count}");
    assert!(wrong.is_empty(), "{wrong}");
}
