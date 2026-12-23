//! The exact ClickHouse SQL of some queries, in `golden.txt`. After a change that
//! is meant, run with `UPDATE_GOLDEN=1` and read the difference.
#![allow(clippy::unwrap_used)]

use app_core::ids::TeamId;
use app_query::hogql::{
    Cohort, Environment, Options, PropertyOwner, PropertyType, compile, parse_query,
};

#[test]
fn compiled_sql() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden.txt");
    let file = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let mut utc = Environment::new(TeamId(7));
    utc.property_types = [(
        (PropertyOwner::Event, "price".into()),
        PropertyType::Numeric,
    )]
    .into();
    utc.group_types = vec![("company".into(), 0)];
    utc.cohorts = vec![Cohort {
        id: 3,
        name: "fans".into(),
        version: 12,
    }];
    let mut berlin = utc.clone();
    berlin.timezone = chrono_tz::Tz::Europe__Berlin;
    berlin.week_starts_monday = true;
    berlin.person_properties_current = false;
    let mut out = String::new();
    for block in file.split("\n\n").filter(|block| !block.trim().is_empty()) {
        let hogql: Vec<&str> = block
            .lines()
            .take_while(|line| !line.starts_with("=> "))
            .collect();
        let text = hogql.join("\n");
        let env = if text.contains("Berlin") {
            &berlin
        } else {
            &utc
        };
        let result = parse_query(&text).and_then(|query| compile(&query, env, &Options::default()));
        let result = match result {
            Ok(compiled) => {
                let params = compiled
                    .params
                    .0
                    .iter()
                    .map(|param| format!("{:?}", param.value));
                format!(
                    "=> {}\n=> {}",
                    compiled.sql,
                    params.collect::<Vec<_>>().join(", ")
                )
            }
            Err(error) => format!("=> {}", error.describe(&text)),
        };
        out.push_str(&format!("{text}\n{}\n\n", result.trim_end()));
    }
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(path, &out).unwrap();
    }
    assert!(out.trim_end() == file.trim_end(), "the SQL changed:\n{out}");
}
