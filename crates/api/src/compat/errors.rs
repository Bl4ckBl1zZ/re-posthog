//! Error tracking: rules under a path for each kind, and lists by `query/...`.

use axum::http::Method;
use serde_json::{Map, Value, json};

use super::{Answer, Asked, invalid, not_found, only, page, rows};

const KINDS: [&str; 5] = [
    "assignment_rules",
    "grouping_rules",
    "severity_rules",
    "suppression_rules",
    "tag_rules",
];

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    /// Path and method of our own.
    Rules(String, Method),
    Issues,
    Issue,
    Events,
    Release(String),
    Tags,
    Tag(String),
    Settings(Method),
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    let ["error_tracking", rest @ ..] = rest else {
        return None;
    };
    Some(match (method.as_str(), rest) {
        (_, [kind, more @ ..]) if KINDS.contains(kind) && more.len() < 2 => {
            let method = match method.as_str() {
                "PUT" => Method::PATCH,
                _ => method.clone(),
            };
            Plan::Rules(rest.join("/"), method)
        }
        ("POST", ["query", "issues"]) => Plan::Issues,
        ("POST", ["query", "issue"]) => Plan::Issue,
        ("POST", ["query", "issue_events"]) => Plan::Events,
        ("GET", ["releases", id]) => Plan::Release((*id).into()),
        ("GET", ["issues", "tag_definitions"]) => Plan::Tags,
        ("PATCH", ["issues", id, "tag"]) => Plan::Tag((*id).into()),
        ("GET", ["settings", "retrieve_settings"]) => Plan::Settings(Method::GET),
        ("PATCH", ["settings", "update_settings"]) => Plan::Settings(Method::PATCH),
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let base = format!("/api/projects/{team}/error_tracking");
    match plan {
        Plan::Rules(path, method) => {
            let is_list = method == Method::GET;
            let body = (!is_list && method != Method::DELETE).then(|| asked.body.clone());
            let answer = asked
                .ask(method, &format!("{base}/rules/{path}"), body)
                .await?;
            Ok(match is_list && !answer["results"].is_null() {
                true => page(rows(answer)),
                false => answer,
            })
        }
        Plan::Issues => {
            let query = issues(&asked.body);
            asked.post(&format!("{base}/issues/query"), query).await
        }
        Plan::Issue => {
            let id = issue_id(asked)?;
            let mut issue = asked.get(&format!("{base}/issues/{id}")).await?;
            let mut query = shared(&asked.body);
            query.remove("filters");
            // How often it happened is another question to our own API.
            let numbers = format!("{base}/issues/{id}/numbers");
            if let Ok(numbers) = asked.post(&numbers, query.into()).await {
                issue["aggregations"] = numbers;
            }
            Ok(issue)
        }
        Plan::Events => {
            let id = issue_id(asked)?;
            let mut query = shared(&asked.body);
            query.extend(only(&asked.body, &["limit", "offset"]));
            asked
                .post(&format!("{base}/issues/{id}/events"), query.into())
                .await
        }
        Plan::Release(id) => {
            let all = asked.all(&format!("{base}/releases")).await?;
            let mut all = all.into_iter();
            all.find(|one| one["id"] == *id).ok_or_else(not_found)
        }
        Plan::Tags => asked.get(&format!("{base}/tags")).await,
        Plan::Tag(id) => {
            let key = asked.body["key"].as_str().unwrap_or_default();
            let applied = asked.body["applied"].as_bool();
            let applied = applied.ok_or_else(|| invalid("applied", "Use true or false."))?;
            let action = if applied { "add_tag" } else { "remove_tag" };
            let change = json!({"action": action, "ids": [id], "tag": key});
            asked.post(&format!("{base}/issues/bulk"), change).await?;
            Ok(
                json!({"key": key, "label": key, "description": "", "color": null,
                "source": "manual", "applied": applied}),
            )
        }
        Plan::Settings(method) => {
            let body = (method != Method::GET).then(|| asked.body.clone());
            asked
                .ask(method, &format!("{base}/spike_detection_config"), body)
                .await
        }
    }
}

fn issue_id(asked: &Asked) -> Result<String, Box<axum::response::Response>> {
    let id = asked.body["issueId"].as_str();
    let id = id.ok_or_else(|| invalid("issueId", "The id of an issue is needed."))?;
    Ok(super::encoded(id))
}

/// What both kinds of lists have.
fn shared(body: &Value) -> Map<String, Value> {
    let mut query = Map::new();
    if !body["dateRange"].is_null() {
        let range = only(&body["dateRange"], &["date_from", "date_to"]);
        query.insert("date_range".into(), range.into());
    }
    if body["filterTestAccounts"].is_boolean() {
        query.insert(
            "filter_test_accounts".into(),
            body["filterTestAccounts"].clone(),
        );
    }
    query.insert("filters".into(), filters(&body["filterGroup"]).into());
    query
}

/// A list, or a group with groups in it. Ours is a list that all must fit.
fn filters(group: &Value) -> Vec<Value> {
    match group {
        Value::Array(list) => list.iter().flat_map(filters).collect(),
        Value::Object(fields) => match fields.get("values") {
            Some(Value::Array(list)) if !fields.contains_key("key") => {
                list.iter().flat_map(filters).collect()
            }
            _ => vec![group.clone()],
        },
        _ => vec![],
    }
}

fn issues(body: &Value) -> Value {
    let mut query = shared(body);
    query.extend(only(body, &["limit", "offset", "severity"]));
    if let Some(status) = body["status"].as_str().filter(|status| *status != "all") {
        query.insert("status".into(), status.into());
    }
    if let Some(order) = body["orderBy"].as_str() {
        query.insert("order_by".into(), order.into());
    }
    let is_up = body["orderDirection"]
        .as_str()
        .is_some_and(|way| way.eq_ignore_ascii_case("asc"));
    query.insert("ascending".into(), is_up.into());
    if let Some(search) = body["searchQuery"].as_str() {
        query.insert("search".into(), search.into());
    }
    let assignee = &body["assignee"];
    if assignee["type"] == "user" {
        let id = &assignee["id"];
        let id = id.as_i64().or_else(|| id.as_str()?.parse().ok());
        query.insert("assignee".into(), json!(id));
    }
    query.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_filters_of_posthog() {
        let body = json!({
            "dateRange": {"date_from": "-7d"},
            "status": "all",
            "orderBy": "users",
            "orderDirection": "ASC",
            "searchQuery": "Type",
            "assignee": {"type": "user", "id": "5"},
            "filterGroup": {"type": "AND", "values": [{"type": "AND", "values": [{"key": "a", "value": 1}]}]},
            "limit": 3,
        });
        let expected = json!({
            "date_range": {"date_from": "-7d"},
            "filters": [{"key": "a", "value": 1}],
            "limit": 3,
            "order_by": "users",
            "ascending": true,
            "search": "Type",
            "assignee": 5,
        });
        assert_eq!(issues(&body), expected);
        assert_eq!(
            issues(&json!({})),
            json!({"filters": [], "ascending": false})
        );
    }
}
