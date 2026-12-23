//! Web analytics on a few visits, with results worked out by hand.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::query::{Freshness, QueryEngine, QueryRequest, QueryResponse};
use app_core::teams::Team;
use app_core::testing::{self, FakeAuth, FakeTeams};
use app_query::engine::Engine;
use app_query::execute::Database;
use axum::body::Body;
use axum::http::{Request, header};
use common::{event, insert, person, with};
use serde_json::{Value, json};
use tower::ServiceExt as _;

struct Site {
    context: Context,
    engine: Arc<Engine>,
    team: Team,
    /// A team whose data must never show up.
    other: Team,
}

/// Three visits on 10 and 11 March, and one on the 8th:
///
/// | | Person | Pages | From | |
/// |---|---|---|---|---|
/// | s1 | 1 | /home, /pricing | google.com | signs up after 60 s |
/// | s2 | 2 | /home | an e-mail | leaves at once |
/// | s3 | 1 | /user/42, 23:30 | an ad on Google | stays 20 s |
/// | s4 | 3 | /home | directly | leaves at once |
fn visits(team: &Team) -> Vec<Value> {
    let add = |session: &str, who: u128, name: &str, time: &str, path: &str, more: Value| {
        let mut properties = json!({
            "$pathname": path, "$host": "site.com", "$session_id": session,
            "$current_url": format!("https://site.com{path}?q=1"),
        });
        properties
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        with(
            event(
                team.id,
                name,
                &format!("u{who}"),
                &format!("2024-03-{time}"),
                properties,
            ),
            json!({"session_id": session, "person_id": person(who)}),
        )
    };
    let chrome = |more: Value| {
        with(
            json!({"$browser": "Chrome", "$device_type": "Desktop", "$geoip_country_code": "US",
            "$geoip_city_name": "Boston", "$browser_language": "en-US", "$timezone_offset": 300,
            "$viewport_width": 1440, "$viewport_height": 900, "$referring_domain": "www.google.com"}),
            more,
        )
    };
    let safari = json!({"$browser": "Safari", "$device_type": "Mobile", "$geoip_country_code": "DE",
        "$browser_language": "en-GB", "$referring_domain": "$direct", "utm_source": "News",
        "utm_medium": "email", "utm_campaign": "march"});
    let click = |url: &str| json!({"$event_type": "click", "$external_click_url": url});
    vec![
        add(
            "s1",
            1,
            "$pageview",
            "10 10:00:00",
            "/home",
            chrome(json!({})),
        ),
        add(
            "s1",
            1,
            "$pageview",
            "10 10:00:30",
            "/pricing",
            json!({"$browser": "Chrome", "$prev_pageview_pathname": "/home", "$prev_pageview_duration": 30}),
        ),
        add(
            "s1",
            1,
            "signup",
            "10 10:01:00",
            "/pricing",
            json!({"plan": "pro"}),
        ),
        add("s2", 2, "$pageview", "11 12:00:00", "/home", safari.clone()),
        add(
            "s3",
            1,
            "$pageview",
            "11 23:30:00",
            "/user/42",
            chrome(json!({"gclid": "x"})),
        ),
        add(
            "s3",
            1,
            "$autocapture",
            "11 23:30:10",
            "/user/42",
            click("https://shop.example.org/a?b=1"),
        ),
        add(
            "s3",
            1,
            "$autocapture",
            "11 23:30:11",
            "/user/42",
            click("https://shop.example.org/a?b=2"),
        ),
        add(
            "s3",
            1,
            "$autocapture",
            "11 23:30:12",
            "/user/42",
            click("https://docs.site.com/x"),
        ),
        add("s3", 1, "$rageclick", "11 23:30:13", "/user/42", json!({})),
        add(
            "s3",
            1,
            "$pageleave",
            "11 23:30:20",
            "/user/42",
            json!({"$prev_pageview_pathname": "/user/42", "$prev_pageview_duration": 20}),
        ),
        add(
            "s4",
            3,
            "$pageview",
            "08 09:00:00",
            "/home",
            json!({"$browser": "Firefox", "$geoip_country_code": "US", "$referring_domain": "$direct"}),
        ),
        add(
            "s1",
            1,
            "$web_vitals",
            "10 10:00:05",
            "/home",
            json!({"$web_vitals_LCP_value": 1000}),
        ),
        add(
            "s2",
            2,
            "$web_vitals",
            "11 12:00:00",
            "/home",
            // At the same time as the page, so the first event can be this one.
            with(safari, json!({"$web_vitals_LCP_value": 2000})),
        ),
        add(
            "s3",
            1,
            "$web_vitals",
            "11 23:30:01",
            "/user/42",
            json!({"$web_vitals_LCP_value": 9000}),
        ),
    ]
}

async fn site(change: impl FnOnce(&mut Team)) -> Site {
    let mut context = common::context().await;
    let mut team = testing::new_team(&context).await;
    let other = testing::new_team(&context).await;
    change(&mut team);
    let teams = [testing::teams(), vec![team.clone(), other.clone()]].concat();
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
    insert(&context.clickhouse, "events", &visits(&team)).await;
    let foreign: Vec<Value> = visits(&other)
        .into_iter()
        .map(|row| {
            with(
                row,
                json!({"person_id": person(77), "session_id": "foreign"}),
            )
        })
        .collect();
    insert(&context.clickhouse, "events", &foreign).await;
    Site {
        context,
        engine,
        team,
        other,
    }
}

impl Site {
    /// The query for 10 and 11 March, which `more` can change.
    async fn run(&self, kind: &str, more: Value) -> Result<QueryResponse, ApiError> {
        let node = json!({"kind": kind, "properties": [],
            "dateRange": {"date_from": "2024-03-10", "date_to": "2024-03-11"}});
        let request = QueryRequest {
            query: with(node, more),
            filters_override: None,
            variables_override: None,
            freshness: Freshness::CacheAllowed,
        };
        // Both ways to read sessions must say the same.
        let again = QueryRequest {
            query: request.query.clone(),
            filters_override: None,
            variables_override: None,
            freshness: Freshness::CacheAllowed,
        };
        self.engine.read_stored_sessions(false);
        let from_events = self.engine.run(self.team.id, again).await;
        self.engine.read_stored_sessions(true);
        let stored = self.engine.run(self.team.id, request).await;
        if let (Ok(one), Ok(other)) = (&from_events, &stored) {
            assert_eq!(sorted(&one.results), sorted(&other.results), "{kind}");
        }
        stored
    }

    async fn overview(&self, more: Value) -> Value {
        let answer = self.run("WebOverviewQuery", more).await.unwrap();
        let items = answer.results.as_array().unwrap().iter();
        let round = |value: &Value| value.as_f64().map(|value| (value * 10.0).round() / 10.0);
        let items =
            items.map(|item| json!([item["key"], round(&item["value"]), round(&item["previous"])]));
        items.collect()
    }

    async fn stats(&self, breakdown: &str, more: Value) -> Value {
        let node = with(json!({"breakdownBy": breakdown}), more);
        self.run("WebStatsTableQuery", node).await.unwrap().results
    }

    /// Values and visitors.
    async fn values(&self, breakdown: &str) -> Value {
        let rows = self.stats(breakdown, json!({})).await;
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| json!([row[0], row[1][0]])).collect()
    }

    async fn action(&self, team: &Team, name: &str, steps: Value) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO actions (project_id, name, steps) VALUES ($1, $2, $3) RETURNING id",
        )
        .bind(team.project_id)
        .bind(name)
        .bind(steps)
        .fetch_one(&self.context.postgres)
        .await
        .unwrap()
    }
}

/// The most common values of a session have no fixed order if they are equally common.
fn sorted(value: &Value) -> Value {
    let Value::Array(list) = value else {
        return value.clone();
    };
    let mut list: Vec<Value> = list.iter().map(sorted).collect();
    if list.iter().all(Value::is_string) {
        list.sort_by_key(Value::to_string);
    }
    list.into()
}

/// 1 and 1.0 are the same here.
fn same(value: &Value) -> Value {
    match value {
        Value::Number(number) => number.as_f64().into(),
        Value::Array(list) => list.iter().map(same).collect(),
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| (key.clone(), same(value)))
            .collect(),
        other => other.clone(),
    }
}

macro_rules! assert_same {
    ($found:expr, $expected:expr $(,)?) => {
        assert_eq!(same(&$found), same(&$expected))
    };
}

fn compare() -> Value {
    json!({"compareFilter": {"compare": true}})
}

#[tokio::test]
async fn overview() {
    let site = site(|_| {}).await;
    assert_eq!(
        site.overview(compare()).await,
        json!([
            ["visitors", 2.0, 1.0],
            ["views", 4.0, 1.0],
            ["sessions", 3.0, 1.0],
            // 60, 0 and 20 seconds.
            ["session duration", 26.7, 0.0],
            ["bounce rate", 33.3, 100.0],
        ])
    );
    let answer = site.run("WebOverviewQuery", compare()).await.unwrap();
    assert_eq!(answer.results[1]["changeFromPreviousPct"], 300);
    assert_eq!(answer.results[3]["changeFromPreviousPct"], Value::Null);
    assert_eq!(answer.results[4]["changeFromPreviousPct"], -67);
    assert_eq!(answer.results[4]["isIncreaseBad"], true);
    assert_eq!(answer.results[4]["kind"], "percentage");

    // Without a comparison, and with filters on the event, the session and own people.
    let visitors = async |more: Value| site.overview(more).await[0].clone();
    assert_eq!(visitors(json!({})).await, json!(["visitors", 2.0, null]));
    let chrome = json!({"properties": [{"key": "$browser", "value": "Chrome", "type": "event"}]});
    assert_eq!(visitors(chrome).await, json!(["visitors", 1.0, null]));
    let email =
        json!({"properties": [{"key": "$channel_type", "value": "Email", "type": "session"}]});
    assert_eq!(
        site.overview(email).await,
        json!([
            ["visitors", 1.0, null],
            ["views", 1.0, null],
            ["sessions", 1.0, null],
            ["session duration", 0.0, null],
            ["bounce rate", 100.0, null]
        ])
    );
    // The filters of a dashboard come on top, also when they are about the page.
    let request = QueryRequest {
        query: json!({"kind": "WebStatsTableQuery", "breakdownBy": "Page", "includeBounceRate": true, "properties": []}),
        filters_override: Some(json!({"date_from": "2024-03-10", "date_to": "2024-03-11",
            "properties": [{"key": "$pathname", "value": "/home", "type": "event"}]})),
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = site.engine.run(site.team.id, request).await.unwrap();
    assert_same!(
        answer.results,
        json!([["/home", [2, 0], [2, 0], [0.5, null], 1.0]])
    );
    let ever = json!({"dateRange": {"date_from": "all"}});
    assert_eq!(visitors(ever).await, json!(["visitors", 3.0, null]));
    // Two days in the week before have no visits.
    let week = json!({"compareFilter": {"compare": true, "compare_to": "-7d"}});
    assert_eq!(visitors(week).await, json!(["visitors", 2.0, 0.0]));
    let nothing = json!({"dateRange": {"date_from": "2020-01-01", "date_to": "2020-01-01"}});
    assert_eq!(
        site.overview(nothing).await[4],
        json!(["bounce rate", null, null])
    );
}

#[tokio::test]
async fn days_are_those_of_the_team() {
    // There s3 is on the 12th.
    let berlin = site(|team| team.timezone = "Europe/Berlin".into()).await;
    assert_eq!(
        berlin.overview(json!({})).await[2],
        json!(["sessions", 2.0, null])
    );
    // And there s1 to s3 are all on their days, but s2 is on the 11th at 7 in the morning.
    let york = site(|team| team.timezone = "America/New_York".into()).await;
    let one = json!({"dateRange": {"date_from": "2024-03-11", "date_to": "2024-03-11"}});
    assert_eq!(york.overview(one).await[2], json!(["sessions", 2.0, null]));
}

#[tokio::test]
async fn own_people_can_be_left_out() {
    let site = site(|team| {
        team.test_account_filters =
            json!([{"key": "$browser", "type": "event", "operator": "is_not", "value": "Safari"}]);
    })
    .await;
    let own = json!({"filterTestAccounts": true});
    assert_eq!(site.overview(own).await[0], json!(["visitors", 1.0, null]));
    assert_eq!(
        site.overview(json!({})).await[0],
        json!(["visitors", 2.0, null])
    );
}

#[tokio::test]
async fn pages() {
    let site = site(|team| {
        team.path_cleaning_filters = json!([{"regex": "/user/\\d+", "alias": "/user/<id>"}]);
    })
    .await;
    let all = json!({"includeBounceRate": true, "includeAvgTimeOnPage": true, "doPathCleaning": true,
        "compareFilter": {"compare": true}});
    let node = with(json!({"breakdownBy": "Page"}), all);
    let answer = site.run("WebStatsTableQuery", node).await.unwrap();
    assert_eq!(
        answer.columns.unwrap(),
        [
            "breakdown_value",
            "visitors",
            "views",
            "avg_time_on_page",
            "bounce_rate",
            "ui_fill_fraction"
        ]
        .map(|name| format!("context.columns.{name}"))
    );
    assert_same!(
        answer.results,
        json!([
            // s1 stayed and s2 left. s1 was there for 30 seconds.
            // What nobody knows is 0, as in PostHog.
            ["/home", [2, 1], [2, 1], [30.0, 0.0], [0.5, 1.0], 0.5],
            ["/pricing", [1, 0], [1, 0], [0.0, 0.0], [0.0, 0.0], 0.25],
            [
                "/user/<id>",
                [1, 0],
                [1, 0],
                [20.0, 0.0],
                [0.0, 0.0],
                0.25
            ],
        ])
    );
    // The bounce rate stays that of the entry page when only one page is shown.
    let one = json!({"includeBounceRate": true, "includeHost": true,
        "properties": [{"key": "$pathname", "value": "/home", "type": "event"}]});
    assert_same!(
        site.stats("Page", one).await,
        json!([["site.com/home", [2, 0], [2, 0], [0.5, null], 1.0]])
    );
    assert_eq!(
        site.values("InitialPage").await,
        json!([["/home", 2], ["/user/42", 1]])
    );
    assert_eq!(
        site.values("ExitPage").await,
        // Two views in the session that ends at /pricing.
        json!([["/pricing", 1], ["/home", 1], ["/user/42", 1]])
    );
    assert_eq!(site.values("PreviousPage").await, json!([["/home", 1]]));

    let sorted = json!({"orderBy": ["Views", "ASC"], "limit": 1});
    let node = with(json!({"breakdownBy": "Page"}), sorted);
    let answer = site.run("WebStatsTableQuery", node).await.unwrap();
    assert!(answer.has_more);
    assert_eq!(answer.results[0][0], "/pricing");
    assert_eq!(answer.results.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn sources_and_devices() {
    let site = site(|_| {}).await;
    for (breakdown, expected) in [
        (
            "InitialChannelType",
            json!([["Email", 1], ["Organic Search", 1], ["Paid Search", 1]]),
        ),
        (
            "InitialReferringDomain",
            json!([["$direct", 1], ["www.google.com", 1]]),
        ),
        ("InitialUTMSource", json!([["News", 1], [null, 1]])),
        ("InitialUTMMedium", json!([["email", 1], [null, 1]])),
        ("InitialUTMCampaign", json!([["march", 1], [null, 1]])),
        ("InitialUTMTerm", json!([[null, 2]])),
        (
            "InitialUTMSourceMediumCampaign",
            json!([
                ["News / email / march", 1],
                ["referrer:www.google.com / (none) / (none)", 1]
            ]),
        ),
        (
            "FirstPageviewChannelType",
            json!([["Email", 1], ["Organic Search", 1], ["Paid Search", 1]]),
        ),
        ("FirstPageviewUTMSource", json!([["News", 1], [null, 1]])),
        (
            "FirstPageviewUTMSourceMediumCampaign",
            json!([
                ["News / email / march", 1],
                ["referrer:www.google.com / (none) / (none)", 1]
            ]),
        ),
        ("Browser", json!([["Chrome", 1], ["Safari", 1]])),
        ("OS", json!([[null, 2]])),
        (
            "DeviceType",
            json!([["Desktop", 1], ["Mobile", 1], [null, 1]]),
        ),
        ("Viewport", json!([[[1440, 900], 1]])),
        ("Country", json!([["DE", 1], ["US", 1], [null, 1]])),
        ("City", json!([[["DE", null], 1], [["US", "Boston"], 1]])),
        ("Language", json!([["en-US", 2], [null, 1]])),
        ("Timezone", json!([[-5.0, 1], [null, 2]])),
        // The last event of s3 is no click, and only that one counts, as in PostHog.
        ("ExitClick", json!([])),
    ] {
        let mut found = site.values(breakdown).await;
        let rows = found.as_array_mut().unwrap();
        rows.sort_by_key(|row| (row[0].is_null(), row.to_string()));
        assert_eq!(same(&found), same(&expected), "{breakdown}");
    }
    // s1 is first seen with a referrer, s3 with an ad.
    assert_same!(
        site.stats(
            "InitialChannelType",
            with(
                compare(),
                json!({"includeBounceRate": true,
            "orderBy": ["BounceRate", "DESC"]})
            )
        )
        .await,
        json!([
            ["Email", [1, 0], [1, 0], [1.0, null], 1.0],
            ["Organic Search", [1, 0], [2, 0], [0.0, null], 0.0],
            ["Paid Search", [1, 0], [1, 0], [0.0, null], 0.0],
            ["Direct", [0, 1], [0, 1], [null, 1.0], null],
        ])
    );
    assert_same!(
        site.stats("FrustrationMetrics", json!({})).await,
        json!([["/user/42", [1, null], [0, null], [0, null]]])
    );
    let wrong = site
        .run("WebStatsTableQuery", json!({"breakdownBy": "Shoes"}))
        .await;
    assert!(matches!(wrong, Err(ApiError::Invalid { detail, .. }) if detail.contains("Shoes")));
}

#[tokio::test]
async fn rules_for_channels() {
    let site = site(|team| {
        team.settings = json!({"modifiers": {"customChannelTypeRules": [
            {"id": "1", "channel_type": "Letters", "combiner": "AND", "items": [
                {"id": "2", "key": "utm_source", "op": "icontains", "value": ["new", "old"]},
                {"id": "3", "key": "pathname", "op": "exact", "value": "/home"}]},
            {"id": "4", "channel_type": "Users", "combiner": "OR", "items": [
                {"id": "5", "key": "url", "op": "regex", "value": "/user/[0-9]+"},
                {"id": "6", "key": "hostname", "op": "is_not_set"}]},
        ]}});
    })
    .await;
    assert_eq!(
        site.values("InitialChannelType").await,
        json!([["Organic Search", 1], ["Letters", 1], ["Users", 1]])
    );
}

/// Channels of one visit each, as PostHog names them.
#[tokio::test]
async fn channels() {
    let site = site(|_| {}).await;
    let cases = [
        (json!({}), "Unknown"),
        (json!({"$referring_domain": "$direct"}), "Direct"),
        (json!({"$referring_domain": "blog.example.org"}), "Referral"),
        (
            json!({"$referring_domain": "$direct", "fbclid": "1"}),
            "Organic Social",
        ),
        (
            json!({"$referring_domain": "m.facebook.com"}),
            "Organic Social",
        ),
        (
            json!({"$referring_domain": "l.facebook.com", "utm_medium": "Paid"}),
            "Paid Social",
        ),
        (json!({"$referring_domain": "chatgpt.com"}), "AI"),
        (
            json!({"$referring_domain": "news.google.co.uk"}),
            "Organic Search",
        ),
        (
            json!({"$referring_domain": "www.youtube.com"}),
            "Organic Video",
        ),
        (json!({"utm_campaign": "Cross-Network"}), "Cross Network"),
        (
            json!({"utm_campaign": "summer shop", "utm_medium": "cpc"}),
            "Paid Shopping",
        ),
        (json!({"utm_campaign": "workshop"}), "Unknown"),
        (json!({"utm_medium": "display"}), "Display"),
        (json!({"utm_medium": "affiliate"}), "Affiliate"),
        (json!({"utm_medium": "mobile_push"}), "Push"),
        (json!({"gad_source": "1"}), "Paid Search"),
        (json!({"utm_medium": "cpc"}), "Paid Unknown"),
        (json!({"gclid": "null"}), "Unknown"),
        (
            json!({"$referring_domain": "$direct", "utm_source": "partner"}),
            "Direct",
        ),
    ];
    let rows: Vec<Value> = cases
        .iter()
        .enumerate()
        .map(|(index, (properties, _))| {
            let row = event(
                site.team.id,
                "$pageview",
                "v",
                "2024-06-01 10:00:00",
                properties.clone(),
            );
            with(row, json!({"session_id": format!("c{index:02}")}))
        })
        .collect();
    insert(&site.context.clickhouse, "events", &rows).await;
    let node = json!({"kind": "HogQLQuery", "query": "SELECT $channel_type FROM sessions \
        WHERE $start_timestamp > '2024-06-01' AND $start_timestamp < '2024-06-02' ORDER BY session_id"});
    let request = QueryRequest {
        query: node,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::CacheAllowed,
    };
    let found = site
        .engine
        .run(site.team.id, request)
        .await
        .unwrap()
        .results;
    for (index, (properties, expected)) in cases.iter().enumerate() {
        assert_eq!(found[index][0], *expected, "{properties}");
    }
    // Twice in one query it is one column.
    let node = json!({"kind": "HogQLQuery", "query": "SELECT $channel_type, $ad_ids, count() FROM sessions \
        WHERE $start_timestamp > '2024-06-01' AND $start_timestamp < '2024-06-02' AND $ad_ids IS NOT NULL \
        GROUP BY $channel_type, $ad_ids ORDER BY $channel_type, $ad_ids"});
    let request = QueryRequest {
        query: node,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::CacheAllowed,
    };
    let found = site.engine.run(site.team.id, request).await.unwrap();
    assert_eq!(
        found.results,
        json!([
            ["Organic Social", "fbclid", 1],
            ["Paid Search", "gad_source", 1],
            ["Unknown", "gclid", 1],
        ])
    );
}

#[tokio::test]
async fn bots_can_be_left_out() {
    let site = site(|_| {}).await;
    let rows = [
        json!({"$raw_user_agent": "Mozilla/5.0 (X11; Linux x86_64) Chrome/120.0.0.0 Safari/537.36"}),
        json!({"$raw_user_agent": "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)"}),
        json!({"$lib": "web"}),
        json!({"$lib": "posthog-python"}),
    ];
    let rows: Vec<Value> = rows
        .into_iter()
        .enumerate()
        .map(|(index, properties)| {
            let time = format!("2024-07-01 10:00:0{index}");
            let row = event(site.team.id, "$pageview", &format!("b{index}"), &time, properties);
            with(
                row,
                json!({"session_id": format!("b{index}"), "person_id": person(2000 + index as u128)}),
            )
        })
        .collect();
    insert(&site.context.clickhouse, "events", &rows).await;
    let sql =
        "SELECT properties.$virt_is_bot, properties.$virt_bot_name, properties.$virt_bot_operator,
            properties.$virt_traffic_type, properties.$virt_traffic_category
        FROM events WHERE timestamp > '2024-07-01' AND timestamp < '2024-07-02' ORDER BY timestamp";
    let request = QueryRequest {
        query: json!({"kind": "HogQLQuery", "query": sql}),
        filters_override: None,
        variables_override: None,
        freshness: Freshness::CacheAllowed,
    };
    let found = site.engine.run(site.team.id, request).await.unwrap();
    assert_eq!(
        found.results,
        json!([
            [false, "", "", "Regular", "regular"],
            [true, "Googlebot", "Google", "Bot", "search_crawler"],
            [true, "", "", "Automation", "no_user_agent"],
            [false, "", "", "Regular", "regular"],
        ])
    );
    // As PostHog saves the filter.
    for (value, expected) in [
        (json!(["false"]), 2.0),
        (json!(["true"]), 2.0),
        (json!(false), 2.0),
    ] {
        let node = json!({"dateRange": {"date_from": "2024-07-01", "date_to": "2024-07-01"},
            "properties": [{"key": "$virt_is_bot", "value": value, "operator": "exact", "type": "event"}]});
        assert_eq!(
            site.overview(node).await[0],
            json!(["visitors", expected, null])
        );
    }
}

#[tokio::test]
async fn goals() {
    let site = site(|_| {}).await;
    let empty = site.run("WebGoalsQuery", json!({})).await.unwrap();
    assert_eq!(empty.results, json!([]));
    let signup = site
        .action(&site.team, "Signed up", json!([{"event": "signup"}]))
        .await;
    let home = json!([{"event": "$pageview", "url": "/home", "url_matching": "contains"}]);
    site.action(&site.team, "Saw home", home).await;
    let foreign = site
        .action(&site.other, "Foreign", json!([{"event": "signup"}]))
        .await;
    let sorted = with(compare(), json!({"orderBy": ["ConvertingUsers", "DESC"]}));
    let answer = site.run("WebGoalsQuery", sorted).await.unwrap();
    assert_same!(
        answer.results,
        json!([
            ["Saw home", [2, 1], [2, 1], [1.0, 1.0]],
            ["Signed up", [1, 0], [1, 0], [0.5, 0.0]],
        ])
    );

    let expected = json!([
        ["visitors", 2.0, 1.0],
        ["total conversions", 1.0, 0.0],
        ["unique conversions", 1.0, 0.0],
        ["conversion rate", 50.0, 0.0],
    ]);
    for goal in [
        json!({"customEventName": "signup"}),
        json!({"actionId": signup}),
    ] {
        let node = with(compare(), json!({"conversionGoal": goal}));
        assert_eq!(site.overview(node).await, expected, "{goal}");
    }
    let goal = json!({"conversionGoal": {"customEventName": "signup"}});
    assert_same!(
        site.stats("InitialPage", goal).await,
        json!([
            ["/home", [2, null], [1, null], [1, null], [0.5, null], 1.0],
            [
                "/user/42",
                [1, null],
                [0, null],
                [0, null],
                [0.0, null],
                0.0
            ],
        ])
    );
    let other = json!({"conversionGoal": {"customEventName": "signup",
        "properties": [{"key": "plan", "value": "free", "type": "event"}]}});
    assert_eq!(
        site.overview(other).await[1],
        json!(["total conversions", 0.0, null])
    );
    let hidden = site.run("WebOverviewQuery", json!({})).await.unwrap();
    assert_eq!(
        hidden.more["resolved_date_range"]["date_from"],
        "2024-03-10T00:00:00Z"
    );
    // The action of another project does not exist here.
    let goal = json!({"conversionGoal": {"actionId": foreign}});
    let refused = site.run("WebOverviewQuery", goal).await;
    assert!(matches!(refused, Err(ApiError::Invalid { .. })));
}

#[tokio::test]
async fn pinned_actions_come_first() {
    let site = site(|_| {}).await;
    let mut ids = vec![];
    for name in ["A", "B", "C", "D", "E", "F", "G"] {
        ids.push(
            site.action(&site.team, name, json!([{"event": "signup"}]))
                .await,
        );
    }
    for (id, day) in [(ids[1], "2024-02-02"), (ids[0], "2024-02-03")] {
        sqlx::query("UPDATE actions SET pinned_at = $2::text::timestamptz WHERE id = $1")
            .bind(id)
            .bind(day)
            .execute(&site.context.postgres)
            .await
            .unwrap();
    }
    let answer = site.run("WebGoalsQuery", json!({})).await.unwrap();
    let names = answer.results.as_array().unwrap().iter();
    let names: Vec<_> = names.map(|goal| goal[0].as_str().unwrap()).collect();
    assert_eq!(names, ["B", "A", "G", "F", "E"]);
}

#[tokio::test]
async fn clicks_and_vitals() {
    let site = site(|_| {}).await;
    let kind = "WebExternalClicksTableQuery";
    let answer = site
        .run(kind, json!({"stripQueryParams": true}))
        .await
        .unwrap();
    // Links to a part of the same site are not to another one.
    assert_same!(
        answer.results,
        json!([["https://shop.example.org/a", [1, 0], [2, 0]]])
    );
    let answer = site.run(kind, compare()).await.unwrap();
    assert_same!(
        answer.results,
        json!([
            ["https://shop.example.org/a?b=1", [1, 0], [1, 0]],
            ["https://shop.example.org/a?b=2", [1, 0], [1, 0]],
        ])
    );

    let kind = "WebVitalsPathBreakdownQuery";
    let node = json!({"metric": "LCP", "percentile": "p75", "thresholds": [2500, 4000]});
    let answer = site.run(kind, node.clone()).await.unwrap();
    assert_same!(
        answer.results,
        json!([{
            "good": [{"path": "/home", "value": 1750.0, "count": 2}],
            "needs_improvements": [],
            "poor": [{"path": "/user/42", "value": 9000.0, "count": 1}],
        }])
    );
    let answer = site
        .run(kind, with(node, json!({"minSamples": 2})))
        .await
        .unwrap();
    assert_eq!(answer.results[0]["poor"], json!([]));
    let wrong = json!({"metric": "x' OR 1", "percentile": "p75", "thresholds": [1, 2]});
    assert!(matches!(
        site.run(kind, wrong).await,
        Err(ApiError::Invalid { .. })
    ));
}

#[tokio::test]
async fn attribution() {
    let site = site(|_| {}).await;
    let kind = "SessionAttributionExplorerQuery";
    let filters = json!({"dateRange": {"date_from": "2024-03-01", "date_to": "2024-03-31"}});
    let node = json!({"groupBy": ["ChannelType", "AdIds"], "filters": filters});
    let answer = site.run(kind, node).await.unwrap();
    let rows = answer.results.as_array().unwrap().iter();
    let rows: Value = rows.map(|row| json!([row[0], row[1], row[6]])).collect();
    assert_eq!(
        rows,
        json!([
            [1, "Direct", null],
            [1, "Email", null],
            [1, "Organic Search", null],
            [1, "Paid Search", "gclid"]
        ])
    );
    let node = json!({"groupBy": [], "filters": with(filters, json!({"properties": [
        {"type": "session", "key": "$entry_pathname", "value": "/home"}]}))});
    let answer = site.run(kind, node).await.unwrap();
    assert_eq!(answer.results[0][0], 3);
    assert_eq!(answer.results[0][3], json!(["News"]));
}

#[tokio::test]
async fn only_members_get_an_answer() {
    let site = site(|_| {}).await;
    let status = async |auth: Option<String>| {
        let path = format!("/api/environments/{}/query/", site.team.id);
        let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
        if let Some(auth) = auth {
            request = request.header(header::AUTHORIZATION, auth);
        }
        let body = json!({"query": {"kind": "WebOverviewQuery", "properties": []}}).to_string();
        let app = app_query::routes().split_for_parts().0;
        let app = app.with_state(site.context.clone());
        let answer = app.oneshot(request.body(Body::from(body)).unwrap()).await;
        answer.unwrap().status().as_u16()
    };
    assert_eq!(
        status(Some(format!("Test {} member readonly", site.team.id))).await,
        200
    );
    assert_eq!(status(Some(format!("Test {}", site.other.id))).await, 404);
    assert_eq!(status(None).await, 401);
}

/// One scan of the events gives what the slower join with the table `sessions` gives.
#[tokio::test]
async fn sessions_are_those_of_the_table() {
    let site = site(|_| {}).await;
    let mut seed = 7_u64;
    let mut random = |below: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % below
    };
    let mut rows = vec![];
    for session in 0..300 {
        // From the 1st to the 20th of April, and some over midnight.
        let start = random(20 * 24 * 60);
        let (person_id, device) = (random(120), random(3));
        for _ in 0..=random(6) {
            let minute = start + random(40) * random(2);
            let mut properties = json!({"$device_type": (["Desktop", "Mobile", "Tablet"][device as usize]),
                "$current_url": format!("https://site.com/{}", random(5)), "$pathname": format!("/{}", random(5))});
            if random(3) == 0 {
                properties["utm_source"] = ["News", "google", ""][random(3) as usize].into();
                properties["$referring_domain"] =
                    ["$direct", "bing.com"][random(2) as usize].into();
            }
            let name =
                ["$pageview", "$pageview", "$screen", "$autocapture", "other"][random(5) as usize];
            let time = format!(
                "2024-04-{:02} {:02}:{:02}:{:02}",
                1 + minute / 1440,
                minute / 60 % 24,
                minute % 60,
                random(60)
            );
            let row = event(
                site.team.id,
                name,
                &format!("d{person_id}"),
                &time,
                properties,
            );
            rows.push(with(
                row,
                json!({"session_id": format!("r{session}"), "person_id": person(1000 + u128::from(person_id))}),
            ));
        }
    }
    insert(&site.context.clickhouse, "events", &rows).await;
    let (now, before) = (
        "BETWEEN '2024-04-10' AND '2024-04-15 23:59:59.999999'",
        "BETWEEN '2024-04-04' AND '2024-04-09 23:59:59.999999'",
    );
    for (more, condition) in [
        (json!([]), "true"),
        (
            json!([{"key": "$device_type", "value": "Mobile", "type": "event"}]),
            "properties.$device_type = 'Mobile'",
        ),
        (
            json!([{"key": "$channel_type", "value": "Organic Search", "type": "session"}]),
            "session.$channel_type = 'Organic Search'",
        ),
        (
            json!([{"key": "$pathname", "value": "/1", "type": "event"},
                {"key": "$session_duration", "value": 60, "operator": "gt", "type": "session"}]),
            "properties.$pathname = '/1' AND session.$session_duration > 60",
        ),
    ] {
        let numbers = |when: &str| {
            format!(
                "uniqIf(p, s {when}), sumIf(v, s {when}), countIf(s {when}), avgIf(d, s {when}), 100 * avgIf(b, s {when})"
            )
        };
        let query = format!(
            "SELECT {}, {} FROM (SELECT any(person_id) AS p, min(session.$start_timestamp) AS s,
                any(session.$session_duration) AS d, count() AS v, any(session.$is_bounce) AS b
             FROM events WHERE timestamp BETWEEN '2024-03-30' AND '2024-04-25' AND $session_id != ''
                AND event IN ('$pageview', '$screen') AND {condition} GROUP BY $session_id)",
            numbers(now),
            numbers(before)
        );
        let request = QueryRequest {
            query: json!({"kind": "HogQLQuery", "query": query}),
            filters_override: None,
            variables_override: None,
            freshness: Freshness::CacheAllowed,
        };
        let table = site
            .engine
            .run(site.team.id, request)
            .await
            .unwrap()
            .results;
        let node = json!({"dateRange": {"date_from": "2024-04-10", "date_to": "2024-04-15"},
            "properties": more, "compareFilter": {"compare": true}});
        let found = site.run("WebOverviewQuery", node).await.unwrap().results;
        for index in 0..5 {
            for (place, name) in [(index, "value"), (index + 5, "previous")] {
                let (one, other) = (found[index][name].as_f64(), table[0][place].as_f64());
                let is_same = match (one, other) {
                    (Some(one), Some(other)) => (one - other).abs() < 1e-6,
                    (one, other) => one == other,
                };
                assert!(is_same, "{condition} {index} {name}: {one:?} {other:?}");
            }
        }
        assert!(table[0][2].as_f64().unwrap() > 3.0, "{condition}");
    }
}
