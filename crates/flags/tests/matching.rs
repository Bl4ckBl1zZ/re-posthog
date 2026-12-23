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

    // On longer ones only what is found within fewer steps. More would take seconds.
    let text = |before: usize, after: usize| "a".repeat(before) + "xb" + &"a".repeat(after);
    for (before, after, found) in [
        (4_000, 12_000, Some(true)),
        (200, 20_000, Some(true)),
        (4_000, 20_000, None),
        (10, 300_000, Some(true)),
        (200, 300_000, None),
    ] {
        let found_now = run("regex", "(?<=x)b", text(before, after));
        assert_eq!(found_now, found, "{before} {after}");
    }
    // Other patterns run in linear time, however long the text is.
    assert_eq!(run("regex", "xb", text(300_000, 10)), Some(true));
}

/// These depend on the version of the libraries, which must be the one that PostHog has.
#[test]
fn the_patterns_of_posthogs_version() {
    let run = |pattern: &str, text: &str| {
        let filter = serde_json::json!({
            "key": "a", "type": "person", "operator": "regex", "value": pattern});
        let filter = PropertyFilter::deserialize(&filter).unwrap();
        let settings = Settings {
            timezone: chrono_tz::UTC,
            now: chrono::Utc::now(),
            explicit_exact: false,
            null_counts_as_not_set: false,
        };
        filter.matches(&Map::from_iter([("a".into(), text.into())]), &settings)
    };
    let domains = |count: usize| {
        let domains = (0..count).map(|index| format!("\\w+@d{index}\\.com"));
        domains.collect::<Vec<_>>().join("|")
    };
    for (pattern, text, expected) in [
        (domains(500).as_str(), "user@d499.com", true),
        (domains(500).as_str(), "user@e.com", false),
        ("a\\Rb", "a\r\nb", false),
        ("a{2,1}", "aa", false),
        ("(?<n>a)(?<n>b)", "ab", true),
        ("(?=\\w{250})a", &"a".repeat(300), false),
        ("a\\z\\Z", "a", true),
    ] {
        let start: String = pattern.chars().take(20).collect();
        let found = run(pattern, text);
        println!("{start}: {found:?}, expected {expected}");
        assert_eq!(found, Ok(expected), "{start}");
    }
}

/// All that a pattern needs is compiled and counted when flags are loaded. A long text
/// must not make a request do it.
#[test]
fn long_texts_compile_nothing() {
    use app_flags::matching::{Patterns, pattern_size};
    let settings = Settings {
        timezone: chrono_tz::UTC,
        now: chrono::Utc::now(),
        explicit_exact: false,
        null_counts_as_not_set: false,
    };
    let filters: Vec<_> = (0..6)
        .map(|index| {
            let pattern = format!("^(?!y)\\w{{20}}-{index}");
            let filter = serde_json::json!({
                "key": "a", "type": "person", "operator": "regex", "value": pattern});
            let filter = PropertyFilter::deserialize(&filter).unwrap();
            let mut patterns = Patterns::new(64 << 20);
            filter.prepare(&mut patterns, 64 << 20).unwrap();
            println!("{pattern}: {:?}", pattern_size(&pattern, usize::MAX));
            let fits = Map::from_iter([("a".into(), format!("{}-{index}", "x".repeat(20)).into())]);
            assert_eq!(filter.matches(&fits, &settings), Ok(true), "{pattern}");
            filter
        })
        .collect();
    for length in [20_000, 300_000] {
        let properties = Map::from_iter([("a".into(), "a".repeat(length).into())]);
        let start = std::time::Instant::now();
        for filter in &filters {
            assert_eq!(filter.matches(&properties, &settings), Ok(false));
        }
        println!("{length}: {:?}", start.elapsed());
        assert!(start.elapsed().as_millis() < 100, "{:?}", start.elapsed());
    }
    // One for each number of steps.
    let size = |pattern: &str| pattern_size(pattern, usize::MAX).unwrap();
    assert_eq!(size("a(?=b)"), 3 * size("ab"));
}
