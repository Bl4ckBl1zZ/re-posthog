//! The operator and hash cases that PostHog's own flags server answered.
#![allow(clippy::unwrap_used)]

use app_flags::evaluate::hash;
use app_flags::matching::{PropertyFilter, Settings};
use serde::Deserialize;
use serde_json::{Map, Value};

mod common;

#[derive(Deserialize)]
struct Input {
    filter: Value,
    properties: Map<String, Value>,
    timezone: String,
    explicit_exact: bool,
    null_counts_as_not_set: bool,
    now: chrono::DateTime<chrono::Utc>,
}

#[test]
fn operators() {
    common::check("flags/match", 300, |case| {
        let input = Input::deserialize(&case["input"]).unwrap();
        let settings = Settings {
            timezone: input.timezone.parse().unwrap(),
            now: input.now,
            explicit_exact: input.explicit_exact,
            null_counts_as_not_set: input.null_counts_as_not_set,
        };
        let expected = &case["expected"];
        let filter = PropertyFilter::deserialize(&input.filter);
        let actual = match filter {
            Err(_) => "parse_error",
            Ok(filter) => match filter.matches(&input.properties, &settings) {
                Ok(true) => "true",
                Ok(false) => "false",
                Err(_) => "error",
            },
        };
        let expected = match expected["match"].as_bool() {
            Some(true) => "true",
            Some(false) => "false",
            None if expected.get("parse_error").is_some() => "parse_error",
            None => "error",
        };
        common::same(actual, expected)
    });
}

#[test]
fn hashes() {
    common::check("flags/hash", 10, |case| {
        let input = |name: &str| case["input"][name].as_str().unwrap();
        let actual = hash(input("prefix"), input("identifier"), input("salt"));
        // serde_json rounds the last digit differently from the standard library.
        let expected = case["expected"]["hash"].as_f64().unwrap();
        let close = (actual - expected).abs() <= f64::EPSILON;
        close
            .then_some(())
            .ok_or(format!("got {actual}, expected {expected}"))
    });
}

/// PostHog gives a pattern 10,000 steps, whatever the length of the text.
#[test]
fn patterns_on_long_texts() {
    let run = |operator: &str, pattern: &str, text: String| {
        let filter = serde_json::json!({
            "key": "url", "type": "person", "operator": operator, "value": pattern});
        let filter = PropertyFilter::deserialize(&filter).unwrap();
        let settings = Settings {
            timezone: chrono_tz::UTC,
            now: chrono::Utc::now(),
            explicit_exact: false,
            null_counts_as_not_set: false,
        };
        let start = std::time::Instant::now();
        let result = filter.matches(&Map::from_iter([("url".into(), text.into())]), &settings);
        println!("{operator} {pattern}: {result:?} in {:?}", start.elapsed());
        result.ok()
    };
    let url = |length: usize, end: &str| {
        let start = "https://app.example.org/path?query=";
        format!(
            "{start}{}{end}",
            "ab-".repeat(length)[..length - start.len() - end.len()].to_owned()
        )
    };
    for length in [600, 1_317, 5_000] {
        for (pattern, end, found) in [
            ("foo(?!bar)", "", false),
            ("foo(?!bar)", "foobaz", true),
            ("(?<!internal)\\.example", "", true),
            ("(\\w)\\1\\1\\1", "", false),
            ("(\\w)\\1\\1\\1", "zzzz", true),
            ("(?<=id=)admin", "&id=admin", true),
            ("(?<=id=)admin", "&id=user", false),
        ] {
            let text = url(length, end);
            assert_eq!(text.len(), length);
            assert_eq!(
                run("regex", pattern, text.clone()),
                Some(found),
                "{pattern} {length}"
            );
            assert_eq!(
                run("not_regex", pattern, text),
                Some(!found),
                "{pattern} {length}"
            );
        }
    }
    // Up to 16 KB the number of steps is the same, so what is found early is found.
    let late = url(16 * 1024, "");
    assert_eq!(run("regex", "(?<=app\\.)example", late), Some(true));
}
