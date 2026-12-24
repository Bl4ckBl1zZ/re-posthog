//! Sessions from the stored table are those of the events, whatever happened to these.
#![allow(clippy::unwrap_used)]

mod common;

use app_core::context::Context;
use app_core::testing;
use app_query::hogql::Environment;
use common::{event, insert, person, rows, with};
use serde_json::{Value, json};

/// Everything that the table has.
const COLUMNS: &str = "session_id, $start_timestamp, $end_timestamp, $session_duration, $is_bounce,
    $entry_current_url, $entry_pathname, $entry_hostname, $entry_referring_domain,
    $entry_utm_source, $entry_utm_medium, $entry_utm_campaign, $entry_utm_term,
    $entry_utm_content, $entry_gclid, $entry_fbclid, $entry_gad_source, $channel_type, $ad_ids,
    $last_external_click_url, $end_current_url, $end_pathname, $end_hostname, arraySort($pages),
    $person_id, $pageview_count, $autocapture_count, $screen_count, $num_uniq_urls";

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % limit
    }

    fn one<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len() as u64) as usize]
    }
}

/// Events around the end of a month, many at the same time, and some sessions of days.
fn events(context: &Environment, random: &mut Random) -> Vec<Value> {
    let mut all = vec![];
    // Not by chance: of two events at the same microsecond the hash of the id says which is first,
    // and one in 4,096 pairs has the same one. Then either can be the first of a session.
    let mut ids = Random(random.0 ^ 0x5eed);
    let mut id_of_event = || {
        let parts = [(); 4].map(|()| u128::from(ids.below(1 << 31)));
        let id = parts.iter().fold(0, |id, part| (id << 32) | part);
        uuid::Uuid::from_u128(id).to_string()
    };
    for session in 0..150 {
        let start = 24 * 60 + random.below(3 * 24 * 60);
        let person_id = person(3000 + u128::from(random.below(60)));
        let long = random.one(&[1, 1, 1, 60, 1500]);
        // Most ids have a time, which is not always that of the events.
        let days_off = random.one(&[0, 0, 0, 0, -1, 1, -2, 2, 5, -12]);
        let id_time = 1_706_400_000 + start as i64 * 60 + days_off * 86_400;
        let id_time = format!("{:012x}", id_time * 1000);
        let (high, low) = id_time.split_at(8);
        let session_id = match session % 4 {
            0 => format!("s{session:03}"),
            _ => format!("{high}-{low}-7000-8000-{session:012}"),
        };
        for _ in 0..=random.below(7) {
            let minute = start + random.below(4) * long;
            let time = format!(
                "2024-01-{:02} {:02}:{:02}:0{}",
                28 + minute / 1440,
                minute / 60 % 24,
                minute % 60,
                random.below(2)
            );
            let time = match time.strip_prefix("2024-01-") {
                Some(rest) if rest[..2].parse::<u32>().unwrap() > 31 => {
                    let day = rest[..2].parse::<u32>().unwrap() - 31;
                    format!("2024-02-{day:02}{}", &rest[2..])
                }
                _ => time,
            };
            let mut properties = json!({});
            for (name, values) in [
                (
                    "$current_url",
                    ["https://a.com/x?y=1", "https://b.com/", "/odd"],
                ),
                ("$referring_domain", ["$direct", "www.google.com", ""]),
                ("utm_source", ["google", "null", ""]),
                ("utm_medium", ["cpc", "email", ""]),
                ("utm_campaign", ["shopping", "video", "x"]),
                ("utm_term", ["1", "2", "3"]),
                ("utm_content", ["a", "b", "c"]),
                ("gclid", ["1", "null", ""]),
                ("fbclid", ["f", "null", ""]),
                ("gad_source", ["1", "2", ""]),
                ("msclkid", ["m", "n", ""]),
                (
                    "$external_click_url",
                    ["https://c.com", "https://d.com", ""],
                ),
            ] {
                if random.below(4) == 0 {
                    properties[name] = random.one(&values).into();
                }
            }
            let name = random.one(&["$pageview", "$pageview", "$screen", "$autocapture", "other"]);
            let id = format!("d{session}-{}", random.below(5) / 4);
            let session_id = match random.below(30) {
                0 => String::new(),
                _ => session_id.clone(),
            };
            all.push(with(
                event(context.team, name, &id, &time, properties),
                json!({"session_id": session_id, "person_id": person_id, "uuid": id_of_event()}),
            ));
        }
    }
    all
}

async fn compare(context: &Context, env: &Environment, what: &str) {
    let mut stored = env.clone();
    stored.has_sessions = true;
    stored.has_session_counts = true;
    // Until the counts are filled, they come from the events.
    let mut without_counts = stored.clone();
    without_counts.has_session_counts = false;
    for hogql in [
        format!("SELECT {COLUMNS} FROM sessions ORDER BY session_id"),
        "SELECT session_id, $start_timestamp FROM sessions \
         WHERE $start_timestamp >= '2024-01-30' AND $start_timestamp < '2024-02-01' ORDER BY session_id"
            .to_owned(),
        "SELECT session_id, $start_timestamp, $end_timestamp, $pageview_count FROM sessions \
         WHERE $start_timestamp >= '2024-02-01' ORDER BY session_id"
            .to_owned(),
        "SELECT session.session_id, session.$start_timestamp, session.$end_timestamp, count() FROM events \
         WHERE timestamp >= '2024-02-02' GROUP BY 1, 2, 3 ORDER BY 1"
            .to_owned(),
        "SELECT session.$channel_type, session.$is_bounce, count(), uniq(person_id) FROM events \
         WHERE timestamp >= '2024-01-30' AND timestamp < '2024-02-01' GROUP BY 1, 2 ORDER BY 1, 2"
            .to_owned(),
        "SELECT session.$session_duration > 60, session.session_id = '', count() FROM events GROUP BY 1, 2 ORDER BY 1, 2"
            .to_owned(),
        // Periods that touch, that overlap, and with a gap between them.
        "WITH sessionStartOfPeriods(toDateTime('2024-01-30'), toDateTime('2024-01-30 23:59:59'), toDateTime('2024-01-29'), toDateTime('2024-01-29 23:59:59')) AS start \
         SELECT uuid, start >= toDateTime('2024-01-30') AND start <= toDateTime('2024-01-30 23:59:59'), start >= toDateTime('2024-01-29') AND start <= toDateTime('2024-01-29 23:59:59') \
         FROM events WHERE timestamp >= toDateTime('2024-01-29') AND timestamp <= toDateTime('2024-01-30 23:59:59') ORDER BY uuid"
            .to_owned(),
        "WITH sessionStartOfPeriods(toDateTime('2024-01-30'), toDateTime('2024-02-01 12:00:00'), toDateTime('2024-01-29'), toDateTime('2024-01-31 12:00:00')) AS start \
         SELECT uuid, start >= toDateTime('2024-01-30') AND start <= toDateTime('2024-02-01 12:00:00'), start >= toDateTime('2024-01-29') AND start <= toDateTime('2024-01-31 12:00:00') \
         FROM events WHERE timestamp >= toDateTime('2024-01-29') AND timestamp <= toDateTime('2024-02-01 12:00:00') ORDER BY uuid"
            .to_owned(),
        "WITH sessionStartOfPeriods(toDateTime('2024-01-31 06:00:00'), toDateTime('2024-02-01'), toDateTime('2024-01-29'), toDateTime('2024-01-29 18:00:00')) AS start \
         SELECT uuid, start >= toDateTime('2024-01-31 06:00:00') AND start <= toDateTime('2024-02-01'), start >= toDateTime('2024-01-29') AND start <= toDateTime('2024-01-29 18:00:00') \
         FROM events WHERE timestamp >= toDateTime('2024-01-29') AND timestamp <= toDateTime('2024-02-01') ORDER BY uuid"
            .to_owned(),
        // Not all of it is stored.
        "SELECT session_id, $is_bounce, $pageview_count, $urls = [] FROM sessions ORDER BY session_id".to_owned(),
        "SELECT session_id, $pageview_count FROM sessions WHERE $autocapture_count > 0 \
         ORDER BY $pageview_count DESC, session_id LIMIT 20".to_owned(),
        // With several at the same time, either can be the last one.
        "SELECT session_id, distinct_id FROM sessions WHERE session_id IN \
         (SELECT $session_id FROM events GROUP BY $session_id HAVING uniq(distinct_id) = 1) ORDER BY session_id"
            .to_owned(),
        "SELECT session.$pageview_count > 1, session.$num_uniq_urls, count() FROM events \
         WHERE timestamp >= '2024-01-30' GROUP BY 1, 2 ORDER BY 1, 2".to_owned(),
    ] {
        let expected = rows(context, env, &hogql).await;
        assert!(expected.starts_with("[["), "{hogql}: {expected}");
        let found = rows(context, &without_counts, &hogql).await;
        assert_eq!(found, expected, "{what}: {hogql}: without counts");
        let found = rows(context, &stored, &hogql).await;
        // Only the rows that differ, since all of them are too many to read.
        let other: Vec<_> = found
            .split("],[")
            .zip(expected.split("],["))
            .filter(|(found, expected)| found != expected)
            .collect();
        assert!(found == expected, "{what}: {hogql}\nfound, expected: {other:#?}");
    }
}

#[tokio::test]
async fn the_table_says_what_the_events_say() {
    let context = common::context().await;
    for seed in 1..=4 {
        let team = testing::new_team(&context).await;
        let other = testing::new_team(&context).await;
        let mut random = Random(seed);
        let mut env = Environment::new(team.id);
        let all = events(&env, &mut random);
        // The same ids of sessions in another project.
        env.team = other.id;
        insert(&context.clickhouse, "events", &events(&env, &mut random)).await;
        env.team = team.id;
        // Late and in any order.
        let (late, early): (Vec<_>, Vec<_>) =
            all.iter().cloned().partition(|_| random.below(3) == 0);
        insert(&context.clickhouse, "events", &early).await;
        insert(&context.clickhouse, "events", &late).await;
        compare(&context, &env, "at first").await;
        // Sent again, with a later version as the ingestion does it.
        let again = all.iter().filter(|_| random.below(2) == 0);
        let again: Vec<_> = again
            .map(|row| with(row.clone(), json!({"version": 2})))
            .collect();
        insert(&context.clickhouse, "events", &again).await;
        compare(&context, &env, "sent again").await;
        // The same id on two days is two events, as `events` has them, and twice on one day is one.
        let mut on_days = vec![];
        for (number, row) in all.iter().take(40).enumerate() {
            let id = format!("00000000-0000-4000-9{seed:03}-{number:012}");
            let own = json!({"uuid": id, "session_id": format!("days{number}")});
            for time in ["2024-02-04 23:59:58", "2024-02-05 00:00:01"]
                .iter()
                .take(1 + number % 2)
            {
                on_days.push(with(
                    with(row.clone(), own.clone()),
                    json!({"timestamp": time}),
                ));
            }
        }
        insert(&context.clickhouse, "events", &on_days).await;
        let again = on_days
            .iter()
            .map(|row| with(row.clone(), json!({"version": 3})));
        insert(&context.clickhouse, "events", &again.collect::<Vec<_>>()).await;
        compare(&context, &env, "on two days").await;
        let merges: Vec<_> = (0..40)
            .map(|session| {
                json!({"team_id": team.id.0, "distinct_id": format!("d{session}-0"),
                "person_id": person(4000), "version": 1, "is_deleted": 0})
            })
            .collect();
        insert(&context.clickhouse, "person_overrides", &merges).await;
        let merged = "SELECT uniqExact($person_id) FROM sessions";
        env.has_sessions = true;
        let after = rows(&context, &env, merged).await;
        env.has_sessions = false;
        assert_ne!(after, "[[0]]");
    }
}
