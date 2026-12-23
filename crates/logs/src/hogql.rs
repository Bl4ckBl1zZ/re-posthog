//! A filter of the logs page as SQL of the query editor, for alerts: they check an insight,
//! and that can be a query. It finds what [`crate::filters`] finds.

use app_core::error::ApiError;
use serde_json::Value;

use crate::filters::{hex, like, strings, text};

const MAX_FILTERS: usize = 100;

/// Counts the matching logs of the last `minutes`.
pub fn count(query: &Value, minutes: u32) -> Result<String, ApiError> {
    for name in ["personId", "sessionId"] {
        if !query[name].is_null() {
            let detail = "An alert cannot look at one person or session.";
            return Err(ApiError::invalid(name, detail));
        }
    }
    let mut parts = vec![format!("timestamp > now() - INTERVAL {minutes} MINUTE")];
    for (name, column) in [
        ("serviceNames", "service_name"),
        ("severityLevels", "severity_text"),
    ] {
        let values = strings(&query[name], name)?;
        if !values.is_empty() {
            parts.push(format!("{column} IN ({})", list(&values)));
        }
    }
    if let Some(search) = query["searchTerm"].as_str().filter(|text| !text.is_empty()) {
        parts.push(contains("body", search));
    }
    let mut left = MAX_FILTERS;
    parts.extend(group(&query["filterGroup"], &mut left)?);
    Ok(format!(
        "SELECT count() AS logs\nFROM logs\nWHERE {}",
        parts.join("\n  AND ")
    ))
}

fn wrong(detail: impl Into<String>) -> ApiError {
    ApiError::invalid("filterGroup", detail.into())
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn list(values: &[String]) -> String {
    let values: Vec<_> = values.iter().map(|value| quoted(value)).collect();
    values.join(", ")
}

fn contains(column: &str, search: &str) -> String {
    let pattern = quoted(&format!("%{}%", like(search)));
    format!("lower({column}) LIKE {pattern}")
}

fn group(group: &Value, left: &mut usize) -> Result<Option<String>, ApiError> {
    let (values, word) = match group {
        Value::Null => return Ok(None),
        Value::Array(values) => (values, " AND "),
        Value::Object(fields) => match fields.get("values") {
            Some(Value::Array(values)) if fields.get("type") == Some(&"OR".into()) => {
                (values, " OR ")
            }
            Some(Value::Array(values)) => (values, " AND "),
            _ if fields.contains_key("key") => return leaf(group),
            _ => return Ok(None),
        },
        _ => return Err(wrong("This is not a group of filters.")),
    };
    let mut parts = vec![];
    for value in values {
        *left = left
            .checked_sub(1)
            .ok_or_else(|| wrong(format!("Use at most {MAX_FILTERS} filters.")))?;
        parts.extend(self::group(value, left)?);
    }
    Ok(match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(format!("({})", parts.join(word))),
    })
}

fn leaf(filter: &Value) -> Result<Option<String>, ApiError> {
    let key = filter["key"].as_str().unwrap_or_default();
    let mut values: Vec<String> = match &filter["value"] {
        Value::Null => vec![],
        Value::Array(values) => values.iter().filter_map(text).collect(),
        value => text(value).into_iter().collect(),
    };
    values.retain(|value| !value.is_empty());
    let map = |map: &str| {
        let key = quoted(key);
        (
            format!("{map}[{key}]"),
            format!("mapContains({map}, {key})"),
        )
    };
    let (column, present) = match filter["type"].as_str().unwrap_or_default() {
        "log_attribute" => map("attributes"),
        "log_resource_attribute" => map("resource_attributes"),
        "log" => {
            let column = match key {
                "message" | "body" => "body",
                "severity_level" | "severity_text" | "level" => "severity_text",
                "service_name" | "event_name" => key,
                "trace_id" | "span_id" => {
                    values = values.iter().map(|id| hex(id)).collect();
                    key
                }
                _ => return Err(wrong(format!("There is no filter for \"{key}\"."))),
            };
            (column.to_owned(), format!("{column} != ''"))
        }
        kind => return Err(wrong(format!("\"{kind}\" is not a kind of filter here."))),
    };
    let operator = filter["operator"].as_str().unwrap_or("exact");
    match operator {
        "is_set" => return Ok(Some(present)),
        "is_not_set" => return Ok(Some(format!("NOT ({present})"))),
        _ if values.is_empty() => return Ok(None),
        _ => {}
    }
    let (positive, is_not) = match operator {
        "is_not" | "not_in" => ("exact", true),
        "in" => ("exact", false),
        "icontains_multi" => ("icontains", false),
        other => match other.strip_prefix("not_") {
            Some(positive) => (positive.trim_end_matches("_multi"), true),
            None => (other, false),
        },
    };
    let any = |one: &dyn Fn(&String) -> String| {
        let parts: Vec<_> = values.iter().map(one).collect();
        format!("({})", parts.join(" OR "))
    };
    let call = |name: &str| any(&|value| format!("{name}({column}, {})", quoted(value)));
    let condition = match positive {
        "exact" => format!("{column} IN ({})", list(&values)),
        "icontains" => any(&|value| contains(&column, value)),
        "starts_with" => call("startsWith"),
        "ends_with" => call("endsWith"),
        "regex" => call("match"),
        "gt" | "gte" | "lt" | "lte" => {
            let number = values[0].trim().parse::<f64>().ok();
            let number = number.filter(|number| number.is_finite());
            let number =
                number.ok_or_else(|| wrong(format!("\"{}\" is not a number.", values[0])))?;
            let sign = match positive {
                "gt" => ">",
                "gte" => ">=",
                "lt" => "<",
                _ => "<=",
            };
            format!("toFloatOrNull({column}) {sign} {number}")
        }
        _ => return Err(wrong(format!("\"{operator}\" does not work here."))),
    };
    Ok(Some(match is_not {
        true => format!("NOT ({condition})"),
        false => condition,
    }))
}
