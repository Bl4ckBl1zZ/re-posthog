//! Many funnels over random events. The answers are those of the first way to count,
//! which later ones must keep: `funnels_random.txt` has a number for each answer.
//! `RECORD=1` writes the file, for a change of the answers that is wanted.
#![allow(clippy::unwrap_used)]

mod common;

use std::fmt::Write as _;

use app_core::query::{Freshness, QueryEngine as _, QueryRequest};
use common::{event, insert, insight_engine, person, with};
use serde_json::{Value, json};
use uuid::Uuid;

const PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/funnels_random.txt");

/// The same numbers each time.
struct Random(u64);

impl Random {
    fn below(&mut self, end: u64) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (x ^ (x >> 31)) % end
    }
}

/// FNV-1a.
fn number(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |all, byte| {
        (all ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// People with one to three distinct ids, some of them merged later. Several events can
/// have the same time, and some rows are stored twice.
fn events(team: app_core::ids::TeamId) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut random = Random(1);
    let (mut rows, mut again, mut merged) = (vec![], vec![], vec![]);
    let start = chrono::DateTime::parse_from_rfc3339("2024-02-28T00:00:00Z").unwrap();
    for who in 0..400u64 {
        let ids = 1 + random.below(3);
        for id in 1..ids {
            if random.below(2) == 0 {
                merged.push(
                    json!({"team_id": team.0, "distinct_id": format!("{who}-{id}"),
                    "person_id": person(u128::from(who) + 1), "version": 1, "is_deleted": 0}),
                );
            }
        }
        let count = 1 + random.below(24);
        let mut time = random.below(5 * 86_400);
        let mut browser = json!(null);
        for _ in 0..count {
            // One in six is at the time of the one before, and the breaks differ a lot.
            if random.below(6) > 0 {
                let most = [60, 1800, 20_000, 90_000][random.below(4) as usize];
                time += 1 + random.below(most);
                browser = [
                    json!("Chrome"),
                    json!("Safari"),
                    json!("Firefox"),
                    json!(null),
                    json!(""),
                ][random.below(5) as usize]
                    .clone();
            }
            let name =
                ["view", "view", "view", "cart", "cart", "buy", "other"][random.below(7) as usize];
            let id = random.below(ids);
            let at = start + chrono::Duration::seconds(time as i64);
            let at = at.format("%Y-%m-%d %H:%M:%S").to_string();
            let own = json!({"$browser": browser, "price": random.below(50)});
            let row = event(team, name, &format!("{who}-{id}"), &at, own);
            // A second id has a person of its own until it is merged.
            let owner = u128::from(who) + 1 + if id == 0 { 0 } else { 1000 * u128::from(id) };
            let uuid = Uuid::from_u64_pair(random.below(u64::MAX), random.below(u64::MAX));
            let row = with(
                row,
                json!({"uuid": uuid, "person_id": person(owner), "group_0": format!("g{}", who % 40),
                    "session_id": format!("s{who}-{}", time / 1800)}),
            );
            if random.below(10) == 0 {
                again.push(row.clone());
            }
            rows.push(row);
        }
    }
    (rows, again, merged)
}

fn queries() -> Vec<(String, Value)> {
    let step = |event: &str| json!({"kind": "EventsNode", "event": event});
    let cheap = json!({"kind": "EventsNode", "event": "cart", "properties":
        [{"type": "event", "key": "price", "operator": "lt", "value": 25}]});
    let all = json!({"kind": "EventsNode", "event": null});
    let series = [
        ("three", json!([step("view"), step("cart"), step("buy")])),
        ("two alike", json!([step("view"), step("view")])),
        ("filtered", json!([step("view"), cheap, step("buy")])),
        ("any", json!([step("view"), all, step("buy")])),
        (
            "optional",
            json!([
                step("view"),
                with(step("cart"), json!({"optionalInFunnel": true})),
                step("buy")
            ]),
        ),
    ];
    let hour = json!({"funnelWindowInterval": 1, "funnelWindowIntervalUnit": "hour"});
    let ways = [
        ("", json!({})),
        ("hour", hour.clone()),
        (
            "without other",
            with(
                hour,
                json!({"exclusions": [{"kind": "FunnelExclusionEventsNode",
                "event": "other", "funnelFromStep": 0, "funnelToStep": 1}]}),
            ),
        ),
        ("trend", json!({"funnelVizType": "trends"})),
        ("time", json!({"funnelVizType": "time_to_convert"})),
    ];
    let browser = json!({"breakdown": "$browser", "breakdown_type": "event"});
    let mut list = vec![];
    for (name, series) in &series {
        for order in ["ordered", "strict", "unordered"] {
            for (way, own) in &ways {
                let own = with(own.clone(), json!({"funnelOrderType": order}));
                let query = json!({"series": series, "funnelsFilter": own});
                list.push((format!("{name}, {order}, {way}"), query));
            }
            for attribution in ["first_touch", "last_touch", "all_events", "step"] {
                let own = json!({"funnelOrderType": order, "breakdownAttributionType": attribution,
                    "breakdownAttributionValue": 0});
                let query =
                    json!({"series": series, "funnelsFilter": own, "breakdownFilter": browser});
                list.push((format!("{name}, {order}, {attribution}"), query));
            }
        }
    }
    let three = &series[0].1;
    list.push((
        "groups".into(),
        json!({"series": three, "aggregation_group_type_index": 0}),
    ));
    list.push((
        "sessions".into(),
        json!({"series": three, "funnelsFilter": {"funnelAggregateByHogQL": "properties.$session_id"}}),
    ));
    list
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_stay_the_same() {
    let context = common::context().await;
    let (engine, target) = insight_engine(&context, |_| {}).await;
    let team = target.team.id;
    let (rows, again, merged) = events(team);
    insert(&context.clickhouse, "events", &rows).await;
    insert(&context.clickhouse, "events", &again).await;
    insert(&context.clickhouse, "person_overrides", &merged).await;
    let mut answers = String::new();
    for (name, own) in queries() {
        let source = with(
            json!({"kind": "FunnelsQuery",
                "dateRange": {"date_from": "2024-02-29", "date_to": "2024-03-06"}}),
            own,
        );
        let mut asked = vec![(name.clone(), source.clone())];
        if !name.contains("trend") && !name.contains("time") {
            for step in [2, -2] {
                asked.push((
                    format!("{name}, people of {step}"),
                    json!({"kind": "ActorsQuery", "select": ["id"], "limit": 1000, "orderBy": ["id"],
                        "source": {"kind": "FunnelsActorsQuery", "source": source, "funnelStep": step}}),
                ));
            }
        }
        for (name, query) in asked {
            let request = QueryRequest {
                query,
                filters_override: None,
                variables_override: None,
                freshness: Freshness::Recalculate,
            };
            let text = match engine.run(team, request).await {
                Ok(answer) => answer.results.to_string(),
                Err(error) => format!("{error:?}"),
            };
            writeln!(answers, "{:016x} {:>6} {name}", number(&text), text.len()).unwrap();
        }
    }
    if std::env::var("RECORD").is_ok() {
        std::fs::write(PATH, &answers).unwrap();
        return;
    }
    let known = std::fs::read_to_string(PATH).unwrap();
    let changed: Vec<_> = known
        .lines()
        .zip(answers.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(known.lines().count(), answers.lines().count());
    assert!(
        changed.is_empty(),
        "{} changed: {changed:#?}",
        changed.len()
    );
}
