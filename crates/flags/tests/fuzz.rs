//! No input makes the evaluation panic or run for long.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use app_flags::evaluate::{self, Selection, Stored, Subject};
use app_flags::filters;
use app_flags::matching::{PropertyFilter, Settings};
use app_flags::model::{self, CohortRow, Definitions, FlagRow};
use app_flags::request::FlagsRequest;
use axum::http::HeaderMap;
use bytes::Bytes;
use proptest::prelude::*;
use proptest::sample::select;
use serde::Deserialize;
use serde_json::{Map, Value, json};

const OPERATORS: &[&str] = &[
    "exact",
    "is_not",
    "icontains",
    "not_icontains",
    "icontains_multi",
    "not_icontains_multi",
    "starts_with",
    "not_starts_with",
    "ends_with",
    "not_ends_with",
    "regex",
    "not_regex",
    "gt",
    "gte",
    "lt",
    "lte",
    "min",
    "max",
    "between",
    "not_between",
    "semver_gt",
    "semver_gte",
    "semver_lt",
    "semver_lte",
    "semver_eq",
    "semver_neq",
    "semver_tilde",
    "semver_caret",
    "semver_wildcard",
    "is_set",
    "is_not_set",
    "is_date_exact",
    "is_date_after",
    "is_date_before",
    "in",
    "not_in",
    "flag_evaluates_to",
    "unknown",
];

fn settings() -> Settings {
    Settings {
        timezone: chrono_tz::Europe::Berlin,
        now: chrono::Utc::now(),
        explicit_exact: false,
        null_counts_as_not_set: false,
    }
}

fn text() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<String>(),
        "[-0-9]{0,5}[.:/ T-][0-9.:/ TZ+-]{0,20}",
        "-?[0-9]{1,6}[hdwmyq]",
        "v?[0-9]{0,3}(\\.[0-9*x]{0,3}){0,4}(-[a-z0-9.]{0,5})?",
        "[(\\[\\])+*?{},|^$.\\\\a-c0-9:=!<>]{0,20}",
        select(vec![
            "", "true", "FALSE", "null", "NaN", "inf", "-0", "1e999", "İ", "ß"
        ])
        .prop_map(str::to_owned),
    ]
}

fn json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<f64>().prop_map(Value::from),
        text().prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 12, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            prop::collection::btree_map("[a-c]", inner, 0..4)
                .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

fn property() -> impl Strategy<Value = Value> {
    let kinds = vec![
        "person",
        "group",
        "cohort",
        "flag",
        "person_metadata",
        "behavioral",
    ];
    let key = prop_oneof![
        Just(json!("a")),
        (0..5_i64).prop_map(|id| json!(id.to_string())),
        json()
    ];
    let value = prop_oneof![3 => json(), 1 => (0..4_i64).prop_map(Value::from)];
    (
        key,
        value,
        select(OPERATORS),
        select(kinds),
        any::<Option<bool>>(),
    )
        .prop_map(|(key, value, operator, kind, negation)| {
            json!({"key": key, "value": value, "operator": operator, "type": kind,
                   "negation": negation, "group_type_index": 0})
        })
}

fn filters() -> impl Strategy<Value = Value> {
    let rollout = prop_oneof![
        Just(Value::Null),
        (0.0..=100.0).prop_map(Value::from),
        json()
    ];
    let condition = (
        prop::collection::vec(property(), 0..3),
        rollout,
        any::<Option<bool>>(),
    );
    let condition = condition.prop_map(|(properties, rollout, grouped)| {
        let index = grouped.map(|grouped| i32::from(!grouped));
        json!({"properties": properties, "rollout_percentage": rollout, "variant": "v",
               "aggregation_group_type_index": index})
    });
    let more = (json(), any::<Option<bool>>(), 0.0..=100.0);
    (prop::collection::vec(condition, 0..4), more).prop_map(|(groups, (extra, exit, share))| {
        json!({"groups": groups, "payloads": extra, "early_exit": exit, "feature_enrollment": exit,
               "holdout": {"id": 1, "exclusion_percentage": share / 10.0},
               "multivariate": {"variants": [{"key": "v", "rollout_percentage": share},
                                             {"key": "w", "rollout_percentage": 100.0 - share}]}})
    })
}

fn flag(id: i64, filters: Value) -> FlagRow {
    FlagRow {
        id,
        key: format!("flag-{id}"),
        name: String::new(),
        active: true,
        ensure_experience_continuity: id % 2 == 0,
        version: 1,
        evaluation_runtime: "all".into(),
        bucketing_identifier: "distinct_id".into(),
        evaluation_contexts: vec![],
        has_encrypted_payloads: false,
        has_experiment: false,
        filters,
        undecodable: None,
    }
}

proptest! {

    #[test]
    fn matching(filter in property(), value in json()) {
        if let Ok(filter) = PropertyFilter::deserialize(&filter) {
            let properties = Map::from_iter([(filter.key.clone(), value)]);
            let _ = filter.matches(&properties, &settings());
            let _ = filter.matches(&Map::new(), &settings());
        }
    }

    #[test]
    fn evaluation(
        flags in prop::collection::vec(filters(), 1..5),
        cohort in prop::collection::vec(property(), 0..3),
        properties in prop::collection::btree_map("[a-c]", json(), 0..3),
        stored in prop::collection::btree_map("[a-c]|[$]feature_enrollment/flag-[01]", json(), 0..5),
        group in json(),
    ) {
        let flags = flags.into_iter().enumerate().map(|(id, filters)| flag(id as i64, filters));
        let cohort = |id| CohortRow {
            id,
            is_static: id == 0,
            filters: json!({"properties": {"type": "OR", "values": cohort}}),
            undecodable: false,
        };
        let cohorts = (0..3).map(cohort).collect();
        let definitions = Definitions::new(flags.collect(), cohorts, vec![("org".into(), 0)]);
        let mut subject = Subject {
            distinct_id: "x".into(),
            person_properties: properties.into_iter().collect(),
            groups: Map::from_iter([("org".into(), group)]),
            ..Subject::default()
        };
        subject.complete();
        let selection = Selection::default();
        let needs = evaluate::needs(&definitions, &selection, &subject);
        let run = |stored: &Stored| {
            evaluate::evaluate(&definitions, &selection, &subject, &needs, stored, settings())
        };
        let result = run(&Stored::default());
        // As in PostHog, those in a circle are left out, and that is an error.
        let in_cycle = definitions.flags.iter().filter(|flag| flag.in_cycle).count();
        prop_assert_eq!(result.flags.len() + in_cycle, definitions.flags.len());
        prop_assert!(in_cycle == 0 || result.errors);
        for (_, outcome) in &result.flags {
            prop_assert!(!(outcome.failed && outcome.enabled), "a failed flag is not on");
        }
        // The properties that no flag looks at are not read, and nobody notices.
        let all = Stored {
            person_properties: stored.clone().into_iter().collect(),
            group_properties: [(0, stored.into_iter().collect())].into(),
            ..Stored::default()
        };
        let used = |all: &Map<String, Value>| {
            let used = all.clone().into_iter();
            used.filter(|(key, _)| definitions.used_keys.contains(key)).collect::<Map<_, _>>()
        };
        let some = Stored {
            person_properties: used(&all.person_properties),
            group_properties: [(0, used(&all.group_properties[&0]))].into(),
            ..Stored::default()
        };
        prop_assert_eq!(run(&all).flags, run(&some).flags);
        run(&Stored { properties_failed: true, ids_failed: true, ..Stored::default() });
    }

    /// What the API stores is what the evaluator can read, and it stays as it is.
    #[test]
    fn stored_filters_are_readable(input in filters()) {
        if let Ok(stored) = filters::check(input.as_object().unwrap(), None) {
            prop_assert!(model::read_filters(&stored).is_some(), "{}", stored);
            let again = filters::check(stored.as_object().unwrap(), None).unwrap();
            prop_assert_eq!(again, stored);
        }
    }

    #[test]
    fn any_filters(input in json()) {
        if let Value::Object(input) = &input {
            let _ = filters::check(input, None);
        }
        let _ = model::read_filters(&input);
    }

    #[test]
    fn requests(body in prop_oneof![
        prop::collection::vec(any::<u8>(), 0..200),
        json().prop_map(|value| value.to_string().into_bytes()),
        "[{}\\[\\]\":,a-zNaInfity%=+0-9-]{0,80}".prop_map(String::into_bytes),
    ], kind in select(vec!["application/json", "text/plain", "application/x-www-form-urlencoded"]),
       compression in select(vec![None, Some("gzip"), Some("base64"), Some("x")])) {
        let headers = HeaderMap::from_iter([("content-type".parse().unwrap(), kind.parse().unwrap())]);
        if let Ok(request) = FlagsRequest::decode(&headers, compression, &Bytes::from(body)) {
            let _ = request.subject();
            let _ = request.select(&Definitions::default(), &headers, false);
        }
    }
}

/// Patterns that need exponential time in other engines.
#[test]
fn patterns_are_bounded() {
    let text = "a".repeat(100_000) + "!";
    let start = Instant::now();
    for pattern in [
        "(a+)+$",
        "(a|aa)+$",
        "(?=(a+)+$)a",
        "^(?:a?){50}a{50}$",
        "(a*)*\\1$",
        "(?<!b)(a+)+$",
        "(.*)(.*)(.*)(.*)(.*)=",
        "(?:a{1,1000}){1,1000}",
    ] {
        let filter = json!({"key": "a", "type": "person", "operator": "regex", "value": pattern});
        let filter = PropertyFilter::deserialize(&filter).unwrap();
        let properties = Map::from_iter([("a".into(), text.clone().into())]);
        let one = Instant::now();
        let result = filter.matches(&properties, &settings());
        println!("{pattern}: {result:?} in {:?}", one.elapsed());
    }
    assert!(
        start.elapsed() < Duration::from_secs(10),
        "{:?}",
        start.elapsed()
    );
}
