//! Destinations, which PostHog calls functions and which have code there. Ours only have a
//! template and its inputs.

use axum::http::Method;
use serde_json::{Map, Value, json};

use super::{Answer, Asked, not_found, only, page, part, refuse, rows};

/// The one kind of functions that we have.
const KIND: &str = "destination";

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    Templates,
    Template(String),
    List,
    Create,
    Get(String),
    Change(String),
    Delete(String),
    Logs(String),
    Metrics(String),
    /// Sends an event for a try, or only says what would be sent.
    Try(String),
    /// Versions, drafts and the like, which go with the code.
    Code,
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    Some(match (method.as_str(), rest) {
        ("GET", ["hog_function_templates"]) => Plan::Templates,
        ("GET", ["hog_function_templates", id]) => Plan::Template((*id).into()),
        ("GET", ["hog_functions"]) => Plan::List,
        ("POST", ["hog_functions"]) => Plan::Create,
        ("PATCH", ["hog_functions", "rearrange"]) => Plan::Code,
        ("GET", ["hog_functions", id]) => Plan::Get((*id).into()),
        ("PATCH" | "PUT", ["hog_functions", id]) => Plan::Change((*id).into()),
        ("DELETE", ["hog_functions", id]) => Plan::Delete((*id).into()),
        ("GET", ["hog_functions", id, "logs"]) => Plan::Logs((*id).into()),
        ("GET", ["hog_functions", id, "metrics"]) => Plan::Metrics((*id).into()),
        ("POST", ["hog_functions", id, "invocations"]) => Plan::Try((*id).into()),
        (_, ["hog_functions", _, ..]) => Plan::Code,
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let all = format!("/api/projects/{team}/destinations");
    let templates = format!("/api/projects/{team}/destination_templates");
    match plan {
        Plan::Templates => {
            let templates = rows(asked.get(&templates).await?);
            Ok(page(templates.iter().map(template).collect()))
        }
        Plan::Template(id) => {
            let templates = rows(asked.get(&templates).await?);
            let found = templates.iter().find(|one| one["id"] == *id);
            found.map(template).ok_or_else(not_found)
        }
        Plan::List => {
            let mut list = rows(asked.get(&all).await?);
            let kinds = asked.given("type").or(asked.given("types"));
            if kinds.is_some_and(|kinds| !kinds.split(',').any(|kind| kind == KIND)) {
                list.clear();
            }
            if let Some(search) = asked.given("search") {
                let search = search.to_lowercase();
                let name = |one: &Value| one["name"].as_str().unwrap_or_default().to_lowercase();
                list.retain(|one| name(one).contains(&search));
            }
            if let Some(is_on) = asked.given("enabled") {
                list.retain(|one| one["enabled"] == is_on.eq_ignore_ascii_case("true"));
            }
            let list = list.into_iter().map(function).collect();
            Ok(part(
                list,
                asked.number("offset", 0),
                asked.number("limit", 100),
            ))
        }
        Plan::Create => asked.post(&all, given(&asked.body)).await.map(function),
        Plan::Get(id) => asked.get(&format!("{all}/{id}")).await.map(function),
        Plan::Change(id) if asked.body["deleted"] == true => delete(asked, &all, &id).await,
        Plan::Change(id) => {
            let path = format!("{all}/{id}");
            let change = asked.patch(&path, given(&asked.body)).await;
            change.map(function)
        }
        Plan::Delete(id) => delete(asked, &all, &id).await,
        Plan::Logs(id) => {
            let level = asked.given("level").unwrap_or_default().to_uppercase();
            let only_failed = level
                .split(',')
                .all(|level| ["ERROR", "WARN"].contains(&level));
            let filter = if only_failed && !level.is_empty() {
                "?status=failed"
            } else {
                ""
            };
            let sent = asked.get(&format!("{all}/{id}/deliveries{filter}")).await?;
            let mut sent: Vec<_> = rows(sent).iter().map(log).collect();
            sent.truncate(asked.number("limit", 50));
            Ok(page(sent))
        }
        Plan::Metrics(id) => {
            let one = asked.get(&format!("{all}/{id}")).await?;
            let day = &one["last_day"];
            let series = |name: &str, field: &str| json!({"name": name, "values": [day[field]]});
            Ok(json!({
                "labels": ["last 24 hours"],
                "series": [series("succeeded", "sent"), series("failed", "failed"),
                    series("pending", "pending")],
                "totals": {"succeeded": day["sent"], "failed": day["failed"],
                    "pending": day["pending"]},
            }))
        }
        Plan::Try(id) => {
            let saved = asked.get(&format!("{all}/{id}")).await?;
            let path = format!("{all}/test");
            let result = asked.post(&path, a_try(&saved, &asked.body)).await?;
            Ok(tried(&result))
        }
        Plan::Code => {
            // Whoever may not see destinations learns nothing.
            asked.get(&all).await?;
            let detail = "Destinations of this server have no code of their own, so there are \
                no versions, drafts, test runs of code or orders of functions.";
            let status = axum::http::StatusCode::NOT_FOUND;
            Err(refuse(status, "product_not_available", detail))
        }
    }
}

async fn delete(asked: &Asked, all: &str, id: &str) -> Answer {
    let place = format!("{all}/{id}");
    let mut old = function(asked.get(&place).await?);
    asked.ask(Method::DELETE, &place, None).await?;
    old["deleted"] = true.into();
    Ok(old)
}

fn template(one: &Value) -> Value {
    let mut out = only(one, &["id", "name", "description"]);
    let schema = one["inputs"].as_array().cloned().unwrap_or_default();
    out.insert("inputs_schema".into(), schema.into());
    out.insert("type".into(), KIND.into());
    out.insert("status".into(), "stable".into());
    out.insert("free".into(), true.into());
    out.into()
}

/// As PostHog shows it: each input is an object with the value in it.
fn function(mut one: Value) -> Value {
    if let Some(inputs) = one["inputs"].as_object_mut() {
        for value in inputs.values_mut() {
            let inner = value.take();
            *value = json!({"value": inner});
        }
    }
    let template = json!({"id": one["template_id"]});
    one["template"] = template;
    one["type"] = KIND.into();
    one["deleted"] = false.into();
    one
}

/// What our own test takes. Without an event it takes the newest that fits.
fn a_try(saved: &Value, body: &Value) -> Value {
    let mut test = Value::from(only(
        saved,
        &["id", "template_id", "inputs", "filters", "mappings"],
    ));
    let changed = given(&body["configuration"]);
    for name in ["inputs", "filters"] {
        if changed[name].is_object() {
            test[name] = changed[name].clone();
        }
    }
    let globals = &body["globals"];
    let event = match globals["event"].is_object() {
        true => &globals["event"],
        false => &body["clickhouse_event"],
    };
    if event["event"].is_string() {
        let mut event = only(
            event,
            &["uuid", "event", "distinct_id", "timestamp", "properties"],
        );
        // Rows of ClickHouse have them as text.
        if let Some(Value::String(text)) = event.get("properties") {
            let properties = serde_json::from_str(text).unwrap_or_else(|_| json!({}));
            event.insert("properties".into(), properties);
        }
        event.retain(|_, value| !value.is_null());
        let person = only(&globals["person"], &["id", "properties"]);
        event.insert("person".into(), person.into());
        test["event"] = event.into();
    }
    // As in PostHog: nothing leaves the server unless somebody says so.
    test["pretend"] = (body["mock_async_functions"] != false).into();
    test
}

fn tried(result: &Value) -> Value {
    let status = if result["is_skipped"] == true {
        "skipped"
    } else if result["ok"] == true {
        "success"
    } else {
        "error"
    };
    let mut told = vec![];
    if result["is_example"] == true {
        told.push("No event of the last 7 days fits the filters, so one was made up.".to_owned());
    }
    if let Some(to) = result["request"]["to"].as_str() {
        let verb = if result["is_pretended"] == true {
            "Would send"
        } else {
            "Sent"
        };
        told.push(format!("{verb} to {to}: {}", result["request"]["body"]));
    }
    if let Some(code) = result["status_code"].as_u64() {
        told.push(format!("The answer was {code}: {}", result["answer"]));
    }
    let errors: Vec<_> = result["error"].as_str().into_iter().collect();
    let logs = told
        .into_iter()
        .map(|message| json!({"level": "info", "message": message}));
    json!({
        "status": status,
        "logs": logs.collect::<Vec<_>>(),
        "errors": errors,
        "result": result,
    })
}

/// The other way round. A plain value is taken as well.
fn given(body: &Value) -> Value {
    let fields = ["name", "description", "template_id", "filters", "enabled"];
    let mut out = only(body, &fields);
    if let Some(inputs) = body["inputs"].as_object() {
        let inputs = inputs.iter().map(|(name, value)| {
            let inner = value.get("value").filter(|_| value.is_object());
            (name.clone(), inner.unwrap_or(value).clone())
        });
        out.insert("inputs".into(), Map::from_iter(inputs).into());
    }
    out.into()
}

fn log(one: &Value) -> Value {
    let level = if one["status"] == "failed" {
        "ERROR"
    } else {
        "INFO"
    };
    let status = one["status"].as_str().unwrap_or_default();
    let event = one["event"].as_str().unwrap_or_default();
    let mut message = format!("{event}: {status} after {} attempts", one["attempts"]);
    if !one["status_code"].is_null() {
        message.push_str(&format!(", answer {}", one["status_code"]));
    }
    if let Some(error) = one["error"].as_str() {
        message.push_str(&format!(", {error}"));
    }
    json!({
        "instance_id": one["event_uuid"],
        "timestamp": one["created_at"],
        "level": level,
        "message": message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_in_both_forms() {
        let body = json!({"name": "a", "hog": "return 1", "inputs": {
            "url": {"value": "https://a.example"}, "method": "POST", "headers": {"value": {"value": 1}}}});
        let ours = given(&body);
        let inputs = json!({"url": "https://a.example", "method": "POST", "headers": {"value": 1}});
        assert_eq!(ours, json!({"name": "a", "inputs": inputs}));
        let shown = function(json!({"id": "x", "template_id": "t", "inputs": {"url": "u"}}));
        assert_eq!(shown["inputs"]["url"]["value"], "u");
        assert_eq!(shown["template"]["id"], "t");
    }
}
