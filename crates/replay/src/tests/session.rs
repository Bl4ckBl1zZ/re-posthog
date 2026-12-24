//! Events and console messages of one recording.

use super::*;

#[tokio::test]
async fn events_of_the_session() {
    let s = setup().await;
    let start = now() - 60_000;
    s.store(&[upload(
        &s.team,
        "s",
        &json!([click(start), click(start + 9000)]),
    )])
    .await;
    let id = Uuid::new_v4();
    let event = |id: Uuid, session: &str, name: &str, at: i64, team: &Team, properties: Value| {
        json!({"team_id": team.id, "uuid": id, "event": name, "distinct_id": "x",
            "timestamp": time(at).format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
            "session_id": session, "properties": properties.to_string()})
        .to_string()
    };
    let day = 24 * 3600 * 1000;
    let chosen = "INSERT INTO event_definitions (project_id, name, primary_property) \
                  SELECT project_id, unnest($2::text[]), 'plan' FROM teams WHERE id = $1";
    let named = ["last", "$pageview"];
    let chosen = sqlx::query(chosen).bind(s.team.id).bind(&named[..]);
    chosen.execute(&s.context.postgres).await.unwrap();
    let page = json!({"$current_url": "https://a.example/ü?x='1'", "$el_text": "Buy \u{0}now"});
    let app = json!({"$screen_name": "Home", "$exception_message": "broken"});
    let rows = [
        event(id, "s", "$autocapture", start + 5000, &s.team, page.clone()),
        event(id, "s", "$autocapture", start + 5000, &s.team, page),
        event(Uuid::new_v4(), "s", "first", start + 1000, &s.team, app),
        event(
            Uuid::new_v4(),
            "s",
            "last",
            start + 6000,
            &s.team,
            json!({"plan": ["pro", 5]}),
        ),
        event(
            Uuid::new_v4(),
            "s",
            "$pageview",
            start + 7000,
            &s.team,
            json!({"$pathname": "/pay", "plan": "no"}),
        ),
        event(
            Uuid::new_v4(),
            "s",
            "far",
            start - 2 * day,
            &s.team,
            json!({}),
        ),
        event(Uuid::new_v4(), "t", "no", start, &s.team, json!({})),
        event(Uuid::new_v4(), "s", "no", start, &s.other, json!({})),
    ];
    let insert = "INSERT INTO events FORMAT JSONEachRow";
    let insert = s.context.clickhouse.statement(insert);
    insert.insert(rows.join("\n").into(), None).await.unwrap();

    let all = s.get("/s/events").await;
    let results = all["results"].as_array().unwrap();
    let names: Vec<_> = results.iter().map(|event| &event["event"]).collect();
    assert_eq!(names, ["first", "$autocapture", "last", "$pageview"]);
    // What the project has chosen, but not for events of the libraries.
    let primary: Vec<_> = results.iter().map(|event| &event["primary"]).collect();
    assert_eq!(primary, ["", "", "[\"pro\",5]", "/pay"]);
    assert_eq!(all["next"], Value::Null);
    assert_eq!(
        (&results[0]["url"], &results[0]["text"]),
        (&json!("Home"), &json!("broken"))
    );
    assert_eq!(results[1]["uuid"], json!(id));
    assert_eq!(results[1]["url"], "https://a.example/ü?x='1'");
    assert_eq!(results[1]["text"], "Buy \u{0}now");
    let shown: DateTime<Utc> = serde_json::from_value(results[1]["timestamp"].clone()).unwrap();
    assert_eq!(shown, time(start + 5000));

    let mut paged = vec![];
    let mut path = "/s/events?limit=1".to_owned();
    loop {
        let page = s.get(&path).await;
        paged.extend(page["results"].as_array().unwrap().clone());
        let Some(next) = page["next"].as_str() else {
            break;
        };
        path = format!("/s/events?limit=1&after={next}");
    }
    assert_eq!(&paged, results);
    for query in ["limit=0", "limit=5001", "after=x", "after=1:2", "other=1"] {
        for path in ["events", "console"] {
            let answer = s
                .call(Method::GET, &format!("/s/{path}?{query}"), None)
                .await;
            // For the console, the second part is a number.
            let is_valid = (path, query) == ("console", "after=1:2");
            let expected = if is_valid { 200 } else { 400 };
            assert_eq!(answer.status.as_u16(), expected, "{path} {query}");
        }
    }
}

#[tokio::test]
async fn console_messages() {
    let s = setup().await;
    let start = now() - 60_000;
    let logs = json!([
        console(start, "log", "Order 5 LOADED"),
        console(start + 1, "warn", "slow: 100% _x"),
        console(start + 2, "error", "Order 6 failed"),
        console(start + 2, "error", "Order 7 failed"),
        console(start + 3, "log", "é'\\")
    ]);
    s.store(&[
        upload(&s.team, "s", &logs),
        upload(
            &s.team,
            "other",
            &json!([console(start, "error", "Order 8")]),
        ),
    ])
    .await;
    let messages = async |query: &str| {
        let page = s.get(&format!("/s/console?{query}")).await;
        let results = page["results"].as_array().unwrap().iter();
        let mut all: Vec<_> = results
            .map(|log| log["message"].as_str().unwrap().to_owned())
            .collect();
        // Those of the same time have no order of their own.
        all.sort_unstable();
        all
    };
    let first = s.get("/s/console?limit=1").await["results"][0].clone();
    assert_eq!(
        (&first["level"], &first["message"]),
        (&json!("info"), &json!("Order 5 LOADED"))
    );
    assert_eq!(messages("").await.len(), 5);
    assert_eq!(
        messages("search=order").await,
        ["Order 5 LOADED", "Order 6 failed", "Order 7 failed"]
    );
    assert_eq!(
        messages("search=order&level=error").await,
        ["Order 6 failed", "Order 7 failed"]
    );
    assert_eq!(messages("search=%25%20_").await, ["slow: 100% _x"]);
    assert_eq!(messages("search=%C3%89%27%5C").await, ["é'\\"]);
    assert!(messages("search=8").await.is_empty());
    let (mut count, mut after) = (0, String::new());
    loop {
        let page = s.get(&format!("/s/console?limit=1{after}")).await;
        count += page["results"].as_array().unwrap().len();
        let Some(next) = page["next"].as_str() else {
            break;
        };
        after = format!("&after={next}");
    }
    assert_eq!(count, 5);
    let bad = s.call(Method::GET, "/s/console?level=loud", None).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

/// Anybody can send events of nearly 1 MB.
#[tokio::test]
async fn long_texts() {
    let s = setup().await;
    let start = now() - 60_000;
    s.store(&[upload(
        &s.team,
        "s",
        &json!([click(start), click(start + 9000)]),
    )])
    .await;
    let insert = async |count: i64, from: i64, properties: Value| {
        let properties = properties.to_string();
        let rows: Vec<String> = (0..count)
            .map(|n| {
                let at = time(start + from + n);
                json!({"team_id": s.team.id, "uuid": Uuid::new_v4(), "event": "$pageview",
                    "distinct_id": "x", "session_id": "s", "properties": properties,
                    "timestamp": at.format("%Y-%m-%d %H:%M:%S%.3f").to_string()})
                .to_string()
            })
            .collect();
        let insert = "INSERT INTO events FORMAT JSONEachRow";
        let insert = s.context.clickhouse.statement(insert);
        insert.insert(rows.join("\n").into(), None).await.unwrap();
    };
    let long = "ü".repeat(400_000);
    for part in 0..8 {
        insert(
            10,
            part * 10,
            json!({"$current_url": long, "$el_text": "Buy"}),
        )
        .await;
    }
    let all = s.get("/s/events").await;
    let results = all["results"].as_array().unwrap();
    assert_eq!((results.len(), &all["next"]), (80, &Value::Null));
    assert!(results[0]["url"] == *("ü".repeat(2000) + " …"));
    assert_eq!(results[0]["text"], "Buy");

    // Even the first characters of all of them are too much for one answer: each of these takes six.
    let odd = "\u{1}".repeat(2000);
    insert(3000, 1000, json!({"$current_url": odd, "$el_text": odd})).await;
    let mut path = "/s/events".to_owned();
    let mut ids = std::collections::HashSet::new();
    let mut pages = 0;
    loop {
        let page = s.get(&path).await;
        for event in page["results"].as_array().unwrap() {
            assert!(ids.insert(event["uuid"].as_str().unwrap().to_owned()));
        }
        pages += 1;
        let Some(next) = page["next"].as_str() else {
            break;
        };
        path = format!("/s/events?after={next}");
    }
    assert_eq!(ids.len(), 3080);
    assert!(pages > 1);

    // The same with messages.
    let messages = format!(
        "INSERT INTO replay_console_logs (team_id, session_id, timestamp, level, message, expires_at) \
         SELECT {}, 's', fromUnixTimestamp64Milli(toInt64({start} + number), 'UTC'), 'info', \
         concat(toString(number), repeat(char(1), 2900)), now() + 86400 FROM numbers(3000)",
        s.team.id
    );
    let messages = s.context.clickhouse.statement(messages);
    messages.execute().await.unwrap();
    let (mut count, mut pages, mut after) = (0, 0, String::new());
    loop {
        let page = s.get(&format!("/s/console{after}")).await;
        count += page["results"].as_array().unwrap().len();
        pages += 1;
        let Some(next) = page["next"].as_str() else {
            break;
        };
        after = format!("?after={next}");
    }
    assert_eq!(count, 3000);
    assert!(pages > 1);
}
