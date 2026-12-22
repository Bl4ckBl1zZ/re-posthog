//! Whole evaluations that PostHog's own flags server answered, in three shapes.
#![allow(clippy::unwrap_used)]

use app_core::persons::Properties;
use app_flags::evaluate::{Stored, evaluate, needs};
use app_flags::matching::Settings;
use app_flags::request::FlagsRequest;
use app_flags::response::{FlagsResponse, Shape};
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use serde_json::Value;

mod common;

/// The one address of the fixtures. It is British in MaxMind's test database.
fn places(ip: std::net::IpAddr) -> Properties {
    assert_eq!(ip.to_string(), "81.2.69.142");
    Properties::from_iter([("$geoip_country_code".into(), "GB".into())])
}

fn run(case: &Value) -> Result<(), String> {
    let input = &case["input"];
    let definitions = common::definitions(input);
    let mut headers = HeaderMap::new();
    for (name, value) in input["headers"].as_object().into_iter().flatten() {
        let value = HeaderValue::from_str(value.as_str().unwrap()).unwrap();
        headers.insert(HeaderName::from_bytes(name.as_bytes()).unwrap(), value);
    }
    let body = serde_json::to_vec(&input["request"]).unwrap().into();
    let request = FlagsRequest::decode(&HeaderMap::new(), None, &body).unwrap();
    let mut subject = request.subject().unwrap();
    if request.wants_geoip() {
        let ip = headers
            .get("x-forwarded-for")
            .map(|ip| ip.to_str().unwrap().parse().unwrap());
        for (key, value) in ip.map(places).into_iter().flatten() {
            subject.person_properties.entry(key).or_insert(value);
        }
    }
    let selection = request.select(&definitions, &headers, false);
    let needs = needs(&definitions, &selection, &subject);
    let mut stored = Stored::default();
    if needs.properties {
        if let Some(properties) = input["stored_person"]["properties"].as_object() {
            stored.person_properties = properties.clone();
        }
        for group in input["stored_groups"].as_array().into_iter().flatten() {
            let index = group["group_type_index"].as_i64().unwrap() as i32;
            let key = group["group_key"].as_str().unwrap();
            if needs.groups.contains(&(index, key.into())) {
                let properties = group["group_properties"].as_object().unwrap().clone();
                stored.group_properties.insert(index, properties);
            }
        }
        for (id, member) in input["cohort_memberships"]
            .as_object()
            .into_iter()
            .flatten()
        {
            if member == true {
                stored.static_cohorts.insert(id.parse().unwrap());
            }
        }
    }
    if needs.stored_ids {
        for (key, id) in input["stored_hash_key_overrides"]
            .as_object()
            .into_iter()
            .flatten()
        {
            stored.ids.insert(key.clone(), id.as_str().unwrap().into());
        }
    }
    let settings = Settings {
        timezone: input["timezone"].as_str().unwrap().parse().unwrap(),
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
    for (name, shape) in [
        ("v2", Shape::V2),
        ("v4", Shape::V4),
        ("legacy", Shape::Legacy),
    ] {
        let response = FlagsResponse {
            shape,
            request_id: uuid::Uuid::nil(),
            evaluated_at: 0,
            config: None,
            definitions: &definitions,
            evaluation: &evaluation,
        };
        let actual = serde_json::to_value(response).unwrap();
        if actual != case["expected"][name] {
            return Err(format!(
                "{name}\n  got  {actual}\n  want {}",
                case["expected"][name]
            ));
        }
    }
    Ok(())
}

#[test]
fn evaluations() {
    common::check("flags/evaluate", 150, run);
}
