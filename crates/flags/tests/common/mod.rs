//! Reads the fixtures.

use std::fmt::Debug;
use std::path::PathBuf;

use serde_json::Value;

pub fn read(path: &str) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sdk");
    let text = std::fs::read_to_string(root.join(path)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// All cases of a directory by name.
pub fn cases(directory: &str) -> Vec<(String, Value)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/sdk");
    let files = std::fs::read_dir(root.join(directory)).unwrap();
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.filter(|name| name.ends_with(".json")).collect();
    names.sort();
    let case = |name: String| {
        let case = read(&format!("{directory}/{name}"));
        (name.trim_end_matches(".json").to_owned(), case)
    };
    names.into_iter().map(case).collect()
}

#[allow(dead_code)]
pub fn same<T: PartialEq + Debug>(actual: T, expected: T) -> Result<(), String> {
    match actual == expected {
        true => Ok(()),
        false => Err(format!("got {actual:?}, expected {expected:?}")),
    }
}

/// Runs every case, and fails with the list of those that differ.
#[allow(dead_code)]
pub fn check(directory: &str, at_least: usize, run: impl Fn(&Value) -> Result<(), String>) {
    let cases = cases(directory);
    assert!(cases.len() >= at_least, "only {} cases", cases.len());
    let count = cases.len();
    let failures: Vec<String> = cases
        .into_iter()
        .filter_map(|(name, case)| Some(format!("{name}: {}", run(&case).err()?)))
        .collect();
    println!("{directory}: {} of {count} passed", count - failures.len());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The flags, cohorts and group types of a fixture.
#[allow(dead_code)]
pub fn definitions(input: &Value) -> app_flags::model::Definitions {
    use app_flags::model::{CohortRow, Definitions, FlagRow};
    // The older name of the field.
    let contexts = |flag: &Value| match &flag["evaluation_contexts"] {
        Value::Null => flag["evaluation_tags"].clone(),
        contexts => contexts.clone(),
    };
    let list = |name: &str| input[name].as_array().cloned().unwrap_or_default();
    let text = |value: &Value, default: &str| value.as_str().unwrap_or(default).to_owned();
    let flags = list("flags")
        .into_iter()
        .filter(|flag| flag["deleted"] != true);
    let flags = flags.map(|flag| FlagRow {
        id: flag["id"].as_i64().unwrap(),
        key: text(&flag["key"], ""),
        name: text(&flag["name"], ""),
        active: flag["active"] == true,
        ensure_experience_continuity: flag["ensure_experience_continuity"] == true,
        version: flag["version"].as_i64().unwrap() as i32,
        evaluation_runtime: text(&flag["evaluation_runtime"], "all"),
        bucketing_identifier: text(&flag["bucketing_identifier"], "distinct_id"),
        evaluation_contexts: serde_json::from_value(contexts(&flag)).unwrap_or_default(),
        has_encrypted_payloads: false,
        has_experiment: false,
        filters: flag["filters"].clone(),
        undecodable: None,
    });
    let cohorts = list("cohorts")
        .into_iter()
        .filter(|cohort| cohort["deleted"] != true);
    let cohorts = cohorts.map(|cohort| CohortRow {
        id: cohort["id"].as_i64().unwrap(),
        is_static: cohort["is_static"] == true,
        filters: cohort["filters"].clone(),
        undecodable: false,
    });
    let group_types = input["group_type_mapping"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let group_types = group_types.into_iter();
    let group_types = group_types
        .map(|(name, index)| (name, index.as_i64().unwrap() as i32))
        .collect();
    Definitions::new(flags.collect(), cohorts.collect(), group_types)
}
