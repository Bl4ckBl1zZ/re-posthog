//! Flags and cohorts in the forms that old projects still have stored. The answers are
//! those of PostHog's server today, also where that is not what the owner once meant.
#![allow(clippy::unwrap_used)]

use app_flags::evaluate::{Selection, Stored, Subject, evaluate, needs};
use app_flags::matching::Settings;
use app_flags::model::{CohortRow, Definitions, FlagRow};
use app_flags::response::{FlagsResponse, Shape};
use serde_json::{Map, Value, json};

fn flag(id: i64, key: &str, filters: Value) -> FlagRow {
    FlagRow {
        id,
        key: key.into(),
        name: String::new(),
        active: true,
        ensure_experience_continuity: false,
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

/// The answer for a person whose `plan` is `pro`, who is in the static cohort 5 and
/// enrolled in the feature `k`.
fn respond(flags: Vec<FlagRow>, cohorts: Vec<CohortRow>) -> Value {
    let list = CohortRow {
        id: 5,
        is_static: true,
        filters: Value::Null,
        undecodable: false,
    };
    let cohorts = cohorts.into_iter().chain([list]).collect();
    let definitions = Definitions::new(flags, cohorts, vec![]);
    let mut subject = Subject {
        distinct_id: "person".into(),
        ..Subject::default()
    };
    subject.complete();
    let selection = Selection::default();
    let needs = needs(&definitions, &selection, &subject);
    let person = json!({"plan": "pro", "$feature_enrollment/k": "true"});
    let stored = Stored {
        person_properties: person.as_object().unwrap().clone(),
        static_cohorts: [5].into(),
        ..Stored::default()
    };
    let settings = Settings {
        timezone: chrono_tz::UTC,
        now: chrono::Utc::now(),
        explicit_exact: false,
        null_counts_as_not_set: false,
    };
    let evaluation = evaluate(
        &definitions,
        &selection,
        &subject,
        &needs,
        &stored,
        settings,
    );
    let response = FlagsResponse {
        shape: Shape::V2,
        request_id: uuid::Uuid::nil(),
        evaluated_at: 0,
        config: None,
        definitions: &definitions,
        evaluation: &evaluation,
    };
    serde_json::to_value(response).unwrap()
}

#[derive(Debug, Clone, PartialEq)]
enum Answer {
    Off,
    On,
    Variant(&'static str),
    /// In the response with `failed`.
    Fails,
    /// Not in the response, which reports an error, so that nobody takes it for `false`.
    LeftOut,
    /// Not in the response, and no error: PostHog's cache does not have such flags.
    Omitted,
}
use Answer::{Fails, LeftOut, Off, Omitted, On, Variant};

fn answer(filters: &Value) -> Answer {
    let base = flag(17, "base", json!({"groups": [{}]}));
    let response = respond(vec![base, flag(1, "k", filters.clone())], vec![]);
    let Some(flag) = response["flags"].get("k") else {
        return match response["errorsWhileComputingFlags"] == true {
            true => LeftOut,
            false => Omitted,
        };
    };
    let failed = flag["failed"] == true;
    assert_eq!(response["errorsWhileComputingFlags"], failed, "{filters}");
    match (failed, flag["enabled"] == true, flag["variant"].as_str()) {
        (true, _, _) => Fails,
        (_, false, _) => Off,
        (_, true, None) => On,
        (_, true, Some("first")) => Variant("first"),
        (_, true, Some("holdout-1")) => Variant("holdout"),
        other => panic!("{other:?}"),
    }
}

/// The table of the converter (`crates/migrate/tests/convert/flags.rs`), and more.
#[test]
fn answers_of_every_form() {
    let everyone = json!([{"properties": [], "rollout_percentage": 100}]);
    let with = |key: &str, value: Value| {
        let mut filters = json!({"groups": everyone});
        filters[key] = value;
        filters
    };
    let group = |group: Value| json!({"groups": [group]});
    let property = |property: Value| json!({"groups": [{"properties": [property]}]});
    let person = |operator: &str| json!({"key": "plan", "type": "person", "value": "pro", "operator": operator});
    let cohort = |id: Value, operator: &str| json!({"key": "id", "type": "cohort", "value": id, "operator": operator});
    let negated = |mut filter: Value| {
        filter["negation"] = true.into();
        property(filter)
    };

    let table = [
        // The oldest forms. Nobody reads them any more.
        (json!({}), Off),
        (json!({}), Off),
        (json!({"rollout_percentage": 100}), Off),
        (json!({"properties": [person("exact")]}), Off),
        (json!({"properties": {"plan": "pro"}}), Off),
        (json!({"groups": []}), Off),
        // Next to `groups`, which decide.
        (with("rollout_percentage", json!(0)), On),
        (with("properties", json!([person("is_not")])), On),
        // Replaced keys (fixture `holdout-legacy-groups`).
        (
            with(
                "holdout_groups",
                json!([{"variant": "holdout-1", "rollout_percentage": 100}]),
            ),
            On,
        ),
        (
            json!({"groups": [], "super_groups": [{"properties": [{"key": "$feature_enrollment/k"}]}]}),
            Off,
        ),
        // Their current names.
        (
            with("holdout", json!({"id": 1, "exclusion_percentage": 100})),
            Variant("holdout"),
        ),
        (json!({"groups": [], "feature_enrollment": true}), On),
        // Documents and lists that the server cannot read.
        (json!(null), Omitted),
        (json!([]), Omitted),
        (json!(json!({"groups": everyone}).to_string()), Omitted),
        (json!({"groups": null}), LeftOut),
        (json!({"groups": everyone.to_string()}), Omitted),
        (group(json!({"properties": {"plan": "pro"}})), Omitted),
        (json!({"groups": [null]}), Omitted),
        (with("version", json!(2)), LeftOut),
        (with("version", json!(3)), Omitted),
        (with("version", json!(null)), Omitted),
        (with("version", json!(1)), On),
        // Numbers and booleans as text.
        (group(json!({"rollout_percentage": "100"})), LeftOut),
        (with("aggregation_group_type_index", json!("0")), LeftOut),
        (with("aggregation_group_type_index", json!(0.0)), LeftOut),
        (with("feature_enrollment", json!("true")), LeftOut),
        (with("early_exit", json!(1)), LeftOut),
        (group(json!({"variant": 1})), LeftOut),
        // Percentages.
        (group(json!({})), On),
        (group(json!({"rollout_percentage": null})), On),
        (
            group(json!({"properties": null, "rollout_percentage": 150})),
            On,
        ),
        (group(json!({"rollout_percentage": -1})), Off),
        // Filters (fixtures `negation`, `operator-unknown`, `cohort-*`, `max-*`, `min-*`).
        (property(person("exact")), On),
        (
            property(json!({"key": "plan", "type": "person", "value": "pro"})),
            On,
        ),
        (negated(person("exact")), On),
        (property(person("in")), Off),
        (property(person("not_in")), Off),
        (property(person("future_operator")), LeftOut),
        (property(json!({"key": "plan", "value": "pro"})), LeftOut),
        (
            property(json!({"key": "plan", "value": "pro", "type": "event"})),
            LeftOut,
        ),
        (property(json!({"type": "person", "value": "pro"})), LeftOut),
        (property(cohort(json!(5), "in")), On),
        (
            property(json!({"key": "id", "type": "cohort", "value": 5})),
            On,
        ),
        (property(cohort(json!("5"), "in")), On),
        (property(cohort(json!(5), "not_in")), Off),
        (property(cohort(json!(5), "exact")), Off),
        (negated(cohort(json!(5), "in")), On),
        (property(cohort(json!([5]), "in")), Fails),
        (
            property(
                json!({"key": 17, "type": "flag", "value": true, "operator": "flag_evaluates_to"}),
            ),
            On,
        ),
        (
            property(json!({"key": "17", "type": "flag", "value": true, "operator": "exact"})),
            Off,
        ),
        // Variants.
        (
            with(
                "multivariate",
                json!({"variants": [{"key": "first", "rollout_percentage": 100}]}),
            ),
            Variant("first"),
        ),
        (with("multivariate", json!({"variants": []})), On),
        (with("multivariate", json!({})), LeftOut),
        (with("multivariate", json!({"variants": null})), LeftOut),
        (
            with("multivariate", json!({"variants": [{"key": "a"}]})),
            LeftOut,
        ),
        (
            with(
                "multivariate",
                json!({"variants": [{"key": 1, "rollout_percentage": 1}]}),
            ),
            LeftOut,
        ),
        (with("holdout", json!({"id": 1})), LeftOut),
        (with("holdout", json!({})), LeftOut),
        // Read by nobody.
        (with("multivariant", json!({})), On),
    ];
    let more = [
        (with("version", json!(1.0)), On),
        (with("version", json!("1")), Omitted),
        (with("version", json!(true)), Omitted),
        (
            with(
                "multivariate",
                json!({"variants": [{"key": "first", "name": 1, "rollout_percentage": 100}]}),
            ),
            LeftOut,
        ),
        // Lists in the place of objects, in the order of the fields.
        (json!({"groups": [[[], 100, null, null]]}), Omitted),
        (with("multivariate", json!([[]])), LeftOut),
        (
            with("multivariate", json!({"variants": [["first", null, 100]]})),
            LeftOut,
        ),
        (with("holdout", json!([1, 100])), LeftOut),
        (
            json!({"groups": [{"properties": [["plan", "pro", "exact", "person", null, null]]}]}),
            Omitted,
        ),
    ];
    for (stored, expected) in table.into_iter().chain(more) {
        assert_eq!(answer(&stored), expected, "{stored}");
    }
}

/// A flag that asks for `false` of one that cannot be read must not get it.
#[test]
fn dependents_of_flags_without_an_answer() {
    let on_other = |id: i64| {
        json!({"groups": [{"properties": [
            {"key": id.to_string(), "type": "flag", "value": false, "operator": "flag_evaluates_to"},
        ]}, {}]})
    };
    let respond = |filters: Value, active: bool| {
        let first = FlagRow {
            active,
            ..flag(1, "first", filters)
        };
        let flags = vec![
            first,
            flag(2, "direct", on_other(1)),
            flag(3, "indirect", on_other(2)),
            flag(4, "other", json!({"groups": [{}]})),
        ];
        respond(flags, vec![])
    };
    let unreadable = respond(json!({"groups": null}), true);
    assert_eq!(unreadable["errorsWhileComputingFlags"], true);
    let flags = unreadable["flags"].as_object().unwrap();
    assert_eq!(
        Vec::from_iter(flags.keys()),
        ["direct", "indirect", "other"]
    );
    for key in ["direct", "indirect"] {
        assert_eq!(flags[key]["enabled"], false);
        assert_eq!(flags[key]["reason"]["code"], "missing_dependency");
        assert_ne!(flags[key]["failed"], true);
    }
    assert_eq!(flags["other"]["enabled"], true);

    let omitted = respond(json!({"groups": [null]}), true);
    assert_eq!(omitted["errorsWhileComputingFlags"], false);
    let flags = omitted["flags"].as_object().unwrap();
    assert_eq!(Vec::from_iter(flags.keys()), ["other"]);

    // PostHog evaluates version 2. `false` could be wrong for what depends on it.
    let second = json!({"version": 2, "groups": [{}]});
    let newer = respond(second.clone(), true);
    assert_eq!(newer["errorsWhileComputingFlags"], true);
    let flags = newer["flags"].as_object().unwrap();
    assert_eq!(Vec::from_iter(flags.keys()), ["other"]);
    let disabled = respond(second, false);
    assert_eq!(disabled["errorsWhileComputingFlags"], false);
    assert_eq!(disabled["flags"].as_object().unwrap().len(), 1);

    // Nobody reads the filters of a disabled flag.
    for filters in [json!({"groups": null}), json!({"groups": [null]})] {
        let disabled = respond(filters, false);
        assert_eq!(disabled["errorsWhileComputingFlags"], false);
        assert_eq!(disabled["flags"]["first"]["enabled"], false);
        assert_eq!(disabled["flags"]["direct"]["enabled"], true);
    }
}

/// PostHog has no limit. A flag above ours says so, and the others still answer.
#[test]
fn patterns_that_need_much_memory() {
    let filters = |pattern: &str, count: usize| {
        let property = |index| {
            let value = format!("^{pattern}{index}");
            json!({"key": "plan", "type": "person", "value": value, "operator": "not_regex"})
        };
        let properties: Vec<Value> = (0..count).map(property).collect();
        json!({"groups": [{"properties": properties}]})
    };
    let start = std::time::Instant::now();
    let flags = vec![
        flag(1, "large", filters("\\w{20}", 3)),
        flag(2, "too-large", filters(&"(\\w)\\1".repeat(100), 8)),
        flag(3, "small", filters("x", 5)),
        // Above the limit that PostHog has too: neither `regex` nor `not_regex` matches.
        flag(4, "as-invalid", filters("\\w{250}", 3)),
    ];
    let response = respond(flags, vec![]);
    println!("compiled and answered in {:?}", start.elapsed());
    assert_eq!(response["errorsWhileComputingFlags"], true);
    let flags = &response["flags"];
    assert_eq!(flags["large"]["enabled"], true, "{}", flags["large"]);
    assert_eq!(flags["small"]["enabled"], true);
    assert_eq!(flags["as-invalid"]["enabled"], false);
    assert_ne!(flags["as-invalid"]["failed"], true);
    assert_eq!(flags["too-large"]["failed"], true);
    assert_eq!(
        flags["too-large"]["reason"]["code"],
        "flag_data_parsing_error"
    );
}

/// What was stored as an object is sent as one, and a text as a text.
#[test]
fn payloads_keep_their_type() {
    for payload in [
        json!({"a": [1]}),
        json!("{\"a\": 1}"),
        json!(true),
        json!("no json"),
    ] {
        let filters = json!({"groups": [{}], "payloads": {"true": payload}});
        let response = respond(vec![flag(1, "k", filters)], vec![]);
        assert_eq!(response["flags"]["k"]["metadata"]["payload"], payload);
    }
}

/// PostHog's server never read the old column that these conditions come from.
#[test]
fn cohorts_from_legacy_groups_have_no_members() {
    let everyone = json!({"type": "OR", "values": [
        {"key": "plan", "type": "person", "value": "pro", "operator": "exact"},
    ]});
    let on = |id: i64, operator: &str| json!({"key": "id", "type": "cohort", "value": id, "operator": operator});
    let cohort = |id, is_static, filters| CohortRow {
        id,
        is_static,
        filters,
        undecodable: false,
    };
    let answers = |marker: Value| {
        let mut filters = Map::from_iter([("properties".into(), everyone.clone())]);
        if !marker.is_null() {
            filters.insert("from_legacy_groups".into(), marker);
        }
        let nested =
            |operator: &str| json!({"properties": {"type": "AND", "values": [on(20, operator)]}});
        let cohorts = vec![
            cohort(20, false, filters.into()),
            cohort(21, false, nested("in")),
            cohort(22, false, nested("not_in")),
        ];
        let conditions = [(20, "in"), (20, "not_in"), (21, "in"), (22, "in")];
        let flags = conditions
            .iter()
            .enumerate()
            .map(|(index, (id, operator))| {
                let filters = json!({"groups": [{"properties": [on(*id, operator)]}]});
                flag(index as i64 + 1, &format!("f{index}"), filters)
            });
        let response = respond(flags.collect(), cohorts);
        assert_eq!(response["errorsWhileComputingFlags"], false);
        [0, 1, 2, 3].map(|index| response["flags"][format!("f{index}")]["enabled"] == true)
    };
    assert_eq!(answers(json!(true)), [false, true, false, true]);
    for current in [Value::Null, json!(false)] {
        assert_eq!(answers(current), [true, false, true, false]);
    }

    // A list of people stays one, and conditions on events are not looked at.
    let marked = |properties: &Value| json!({"from_legacy_groups": true, "properties": properties});
    let events = json!({"type": "OR", "values": [{"type": "behavioral", "key": "x"}]});
    for (id, is_static, properties, expected) in [
        (5, true, &everyone, true),
        (20, false, &events, false),
        (20, false, &json!("broken"), false),
    ] {
        let filters = json!({"groups": [{"properties": [on(id, "in")]}]});
        let cohorts = vec![cohort(id, is_static, marked(properties))];
        let response = respond(vec![flag(1, "k", filters)], cohorts);
        assert_eq!(response["flags"]["k"]["enabled"], expected, "{response}");
        assert_eq!(response["errorsWhileComputingFlags"], false, "{response}");
    }
}

/// Every form of a condition and of the tree around it, as PostHog's flags server reads
/// them. The converter keeps these forms, since insights read some of them differently.
#[test]
fn cohort_forms() {
    let person = |operator: &str, value: Value| json!({"type": "person", "key": "plan", "operator": operator, "value": value});
    let cohort = |extra: Value| {
        let mut leaf = json!({"type": "cohort", "key": "id", "value": 5});
        let extra = extra.as_object().unwrap().clone();
        leaf.as_object_mut().unwrap().extend(extra);
        leaf
    };
    let negated = |mut leaf: Value| {
        leaf["negation"] = true.into();
        leaf
    };
    let is_pro = person("exact", json!("pro"));
    let leaves = [
        (is_pro.clone(), On),
        (person("exact", json!(["pro", "free"])), On),
        (json!({"type": "person", "key": "plan", "value": "pro"}), On),
        (negated(is_pro.clone()), Off),
        // A list is one text here.
        (person("icontains", json!("pr")), On),
        (person("icontains", json!(["pr"])), Off),
        (person("icontains", json!(["pro"])), Off),
        (person("gt", json!([1])), Off),
        (person("in", json!(["pro"])), Off),
        (person("not_in", json!(["free"])), Off),
        (negated(person("in", json!(["pro"]))), On),
        (person("smells_like", json!("pro")), Fails),
        (
            json!({"type": "person", "key": "plan", "value": "pro", "negation": "true"}),
            Fails,
        ),
        (
            json!({"type": "person", "key": "plan", "value": "pro", "negation": 1}),
            Fails,
        ),
        (cohort(json!({})), On),
        (cohort(json!({"value": "5"})), On),
        (cohort(json!({"value": 6})), Fails),
        (cohort(json!({"value": 5.0})), Fails),
        (cohort(json!({"value": " 5 "})), Fails),
        (cohort(json!({"value": [5]})), Fails),
        (cohort(json!({"negation": true})), Off),
        (cohort(json!({"negation": "true"})), Fails),
        (cohort(json!({"operator": "in"})), On),
        (cohort(json!({"operator": "in", "negation": true})), Off),
        (cohort(json!({"operator": "not_in"})), Off),
        (
            cohort(json!({"operator": "not_in", "negation": false})),
            Off,
        ),
        (cohort(json!({"operator": "not_in", "negation": true})), On),
        (cohort(json!({"operator": "exact"})), Off),
        (cohort(json!({"operator": "exact", "negation": true})), On),
        (cohort(json!({"operator": "smells_like"})), Fails),
        // Unknown types match nobody, also when negated.
        (cohort(json!({"type": "static-cohort"})), Off),
        (cohort(json!({"type": "dynamic-cohort"})), Off),
        (cohort(json!({"type": "precalculated-cohort"})), Off),
        (
            cohort(json!({"type": "static-cohort", "negation": true})),
            Off,
        ),
        (json!({"key": "plan", "value": "pro"}), Off),
        (json!({"type": "event", "key": "plan", "value": "pro"}), Off),
    ];
    let leaves = leaves.map(|(leaf, expected)| {
        let inner = json!({"type": "AND", "values": [leaf]});
        (json!({"type": "OR", "values": [inner]}), expected)
    });
    let trees = [
        (json!({"type": "AND", "values": [is_pro]}), On),
        (json!({"type": "and", "values": [is_pro]}), Fails),
        (json!([is_pro]), Fails),
        (json!({"type": "property", "values": [is_pro]}), On),
        (
            json!({"type": "OR", "values": [is_pro, {"type": "AND", "values": [is_pro]}]}),
            On,
        ),
        (json!({"type": "AND", "values": [is_pro, {}]}), Off),
        (json!({"plan": "pro"}), Fails),
        (is_pro.clone(), Fails),
        (
            json!(json!({"type": "AND", "values": [is_pro]}).to_string()),
            Fails,
        ),
    ];
    for (properties, expected) in leaves.into_iter().chain(trees) {
        let row = CohortRow {
            id: 20,
            is_static: false,
            filters: json!({"properties": properties}),
            undecodable: false,
        };
        let used = json!({"key": "id", "type": "cohort", "value": 20, "operator": "in"});
        let filters = json!({"groups": [{"properties": [used]}]});
        let response = respond(vec![flag(1, "k", filters)], vec![row]);
        let k = &response["flags"]["k"];
        let actual = match (k["failed"] == true, k["enabled"] == true) {
            (true, _) => Fails,
            (_, true) => On,
            (_, false) => Off,
        };
        assert_eq!(actual, expected, "{properties}");
    }
}

/// Of documents that serde cannot hold.
#[test]
fn formats_of_texts() {
    use app_flags::model::Format::{One, Other, Two};
    let number = "9".repeat(401);
    let deep = format!("{}{}", "[".repeat(140), "]".repeat(140));
    for large in [number, deep] {
        for (text, expected) in [
            (format!(r#"{{"groups": [], "x": {large}}}"#), One),
            (format!(r#"{{"x": {large}, "version": 1.0}}"#), One),
            (format!(r#"{{"version": 2, "x": {large}}}"#), Two),
            (format!(r#"{{"version": 3, "x": {large}}}"#), Other),
            (format!(r#"{{"version": "1", "x": {large}}}"#), Other),
            (format!(r#"{{"version": null, "x": {large}}}"#), Other),
            (format!(r#"[{large}]"#), Other),
        ] {
            assert!(serde_json::from_str::<Value>(&text).is_err());
            assert_eq!(app_flags::model::Format::of_text(&text), expected, "{text}");
        }
    }
}
