//! What PostHog's MCP server asks with addresses of its own: SQL, and what data there is.

use axum::http::{Method, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt as _;
use serde_json::{Value, json};

use super::{Answer, Asked, encoded, invalid, only, page, rows};

/// Letters of one value, when a result is cut.
const CELL: usize = 500;
/// Rows of a result, and of a list of names.
const ROWS: usize = 1000;
const NAMES: usize = 500;

#[derive(Debug, PartialEq)]
pub(super) enum Plan {
    Sql,
    Taxonomy,
    RunInsights(String),
    Elements,
    Results(String),
}

pub(super) fn plan(method: &Method, rest: &[&str]) -> Option<Plan> {
    Some(match (method.as_str(), rest) {
        ("POST", ["mcp_tools", "execute_sql"]) => Plan::Sql,
        ("POST", ["mcp_tools", "read_taxonomy"]) => Plan::Taxonomy,
        ("GET", ["dashboards", id, "run_insights"]) => Plan::RunInsights((*id).into()),
        ("GET", ["elements", "stats"]) => Plan::Elements,
        ("GET", ["experiments", id, "results"]) => Plan::Results((*id).into()),
        _ => return None,
    })
}

pub(super) async fn run(asked: &Asked, team: &str, plan: Plan) -> Answer {
    let query = format!("/api/environments/{team}/query/");
    match plan {
        Plan::Sql => {
            let given = &asked.body["args"];
            let text = given["query"].as_str().unwrap_or_default();
            if text.trim().is_empty() {
                return Ok(said(false, "The query is empty.", None));
            }
            let mut node = json!({"kind": "HogQLQuery", "query": text});
            if given["filters"].is_object() {
                node["filters"] = given["filters"].clone();
            }
            let answer = asked.post(&query, json!({"query": node})).await;
            match answer {
                Ok(answer) => {
                    let text = table(&answer, given["truncate"] != false);
                    Ok(said(true, &text, Some(json!({"query": node}))))
                }
                Err(why) => wrong(why).await,
            }
        }
        Plan::Taxonomy => match taxonomy(asked, team, &asked.body["args"]["query"]).await {
            Ok(names) => Ok(said(true, &lines(&names), Some(json!({"results": names})))),
            Err(why) => wrong(why).await,
        },
        Plan::RunInsights(id) => run_insights(asked, team, &id).await,
        Plan::Elements => elements(asked, &query).await,
        Plan::Results(id) => {
            let place = format!("/api/projects/{team}/experiments/{id}");
            let experiment = asked.get(&place).await?;
            let id = &experiment["id"];
            let refresh = match asked.given("refresh") {
                Some("true") => "force_blocking",
                _ => "blocking",
            };
            let ask = async |node: Value| {
                let answer = asked.post(&query, json!({"query": node, "refresh": refresh}));
                match answer.await {
                    Ok(answer) => answer,
                    Err(why) => json!({"error": detail(*why).await}),
                }
            };
            let mut out = json!({"experiment": only(&experiment, &[
                "id", "name", "description", "status", "start_date", "end_date",
                "feature_flag_key", "conclusion", "conclusion_comment",
            ])});
            let exposures = json!({"kind": "ExperimentExposureQuery", "experiment_id": id});
            out["exposures"] = ask(exposures).await;
            for list in ["metrics", "metrics_secondary"] {
                let mut results = Vec::new();
                for metric in experiment[list].as_array().into_iter().flatten() {
                    let node = json!({"kind": "ExperimentQuery", "experiment_id": id,
                        "metric": metric});
                    results.push(json!({"metric": metric, "results": ask(node).await}));
                }
                out[list] = results.into();
            }
            Ok(out)
        }
    }
}

/// The form of all answers of `mcp_tools`.
fn said(success: bool, content: &str, more: Option<Value>) -> Value {
    let mut out = json!({"success": success, "content": content});
    match more {
        Some(more) => out["structured_content"] = more,
        None if !success => out["error_type"] = "validation_error".into(),
        None => {}
    }
    out
}

/// A mistake in the query is told to the model, which can write another one.
async fn wrong(why: Box<Response>) -> Answer {
    match why.status() {
        StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND => {
            Ok(said(false, &detail(*why).await, None))
        }
        _ => Err(why),
    }
}

/// Why something was refused, in words.
pub(super) async fn detail(response: Response) -> String {
    let status = response.status();
    let body = response.into_body().collect().await;
    let body = body
        .map(|body| super::read(&body.to_bytes()))
        .unwrap_or_default();
    match body["detail"].as_str() {
        Some(detail) => detail.to_owned(),
        None => format!("The request failed: {status}."),
    }
}

/// Columns with `|` between them, as models read them well.
fn table(answer: &Value, is_cut: bool) -> String {
    let rows = answer["results"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let cell = |value: &Value| {
        let text = match value {
            Value::String(text) => text.replace(['\n', '\r'], " "),
            value => value.to_string(),
        };
        match text.char_indices().nth(CELL) {
            Some((end, _)) if is_cut => format!("{}…", &text[..end]),
            _ => text,
        }
    };
    let row = |row: &Value| match row.as_array() {
        Some(cells) => cells.iter().map(cell).collect::<Vec<_>>().join("|"),
        None => cell(row),
    };
    let columns = answer["columns"].as_array().into_iter().flatten();
    let columns: Vec<_> = columns.map(|name| name.as_str().unwrap_or("?")).collect();
    let mut out = vec![columns.join("|")];
    out.extend(rows.iter().take(ROWS).map(row));
    if rows.is_empty() {
        out.push("(no rows)".into());
    }
    if rows.len() > ROWS || answer["hasMore"] == true {
        out.push("(there are more rows; use LIMIT and OFFSET, or ask for sums)".into());
    }
    out.join("\n")
}

fn lines(names: &[Value]) -> String {
    let line = |one: &Value| {
        let Some(name) = one["name"].as_str() else {
            return one.as_str().map_or_else(|| one.to_string(), str::to_owned);
        };
        let kind = one["property_type"]
            .as_str()
            .map(|kind| format!(" ({kind})"));
        let about = one["description"].as_str().filter(|text| !text.is_empty());
        let about = about.map(|text| format!(": {text}"));
        format!(
            "{name}{}{}",
            kind.unwrap_or_default(),
            about.unwrap_or_default()
        )
    };
    match names.is_empty() {
        true => "Nothing found.".into(),
        false => names.iter().map(line).collect::<Vec<_>>().join("\n"),
    }
}

/// Names and values, with what is known about them.
async fn taxonomy(asked: &Asked, team: &str, query: &Value) -> Result<Vec<Value>, Box<Response>> {
    let base = format!("/api/projects/{team}");
    let text = |name: &str| match &query[name] {
        Value::String(text) => Ok(encoded(text)),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(invalid(name, &format!("This kind needs {name}."))),
    };
    let brief = |list: Vec<Value>| {
        let list = list.into_iter();
        list.map(|one| {
            only(
                &one,
                &["name", "description", "property_type", "last_seen_at"],
            )
            .into()
        })
        .collect::<Vec<Value>>()
    };
    let of_events = async |events: Vec<Value>| {
        let events = encoded(&Value::from(events).to_string());
        let path = format!(
            "{base}/property_definitions?type=event&event_names={events}\
             &filter_by_event_names=true&limit={NAMES}"
        );
        asked.get(&path).await.map(rows)
    };
    let of_action = async || {
        let action = format!("{base}/actions/{}", text("action_id")?);
        let action = asked.get(&action).await?;
        let steps = action["steps"].as_array().into_iter().flatten();
        let events = steps.map(|step| step["event"].clone());
        Ok::<Vec<Value>, Box<Response>>(events.filter(Value::is_string).collect())
    };
    Ok(match query["kind"].as_str().unwrap_or_default() {
        "events" => {
            let limit = query["limit"]
                .as_u64()
                .unwrap_or(NAMES as u64)
                .min(NAMES as u64);
            let offset = query["offset"].as_u64().unwrap_or(0);
            let path = format!("{base}/event_definitions?limit={limit}&offset={offset}");
            brief(rows(asked.get(&path).await?))
        }
        "event_properties" => {
            text("event_name")?;
            brief(of_events(vec![query["event_name"].clone()]).await?)
        }
        "action_properties" => brief(of_events(of_action().await?).await?),
        "entity_properties" => {
            let kind = match entity(asked, &base, query).await? {
                Entity::Person => "person".to_owned(),
                Entity::Session => "session".to_owned(),
                Entity::Group(index) => format!("group&group_type_index={index}"),
            };
            let path = format!("{base}/property_definitions?type={kind}&limit={NAMES}");
            brief(rows(asked.get(&path).await?))
        }
        "event_property_values" => {
            let events = encoded(&json!([query["event_name"]]).to_string());
            let key = text("property_name")?;
            rows(
                asked
                    .get(&format!(
                        "{base}/events/values?key={key}&event_names={events}"
                    ))
                    .await?,
            )
        }
        "action_property_values" => {
            let events = encoded(&Value::from(of_action().await?).to_string());
            let key = text("property_name")?;
            rows(
                asked
                    .get(&format!(
                        "{base}/events/values?key={key}&event_names={events}"
                    ))
                    .await?,
            )
        }
        "entity_property_values" => {
            let key = text("property_name")?;
            let path = match entity(asked, &base, query).await? {
                Entity::Person => format!("{base}/persons/values?key={key}"),
                Entity::Group(index) => {
                    format!("{base}/groups/property_values?group_type_index={index}&key={key}")
                }
                Entity::Session => {
                    let detail = "Ask for values of sessions with SQL on the table sessions.";
                    return Err(invalid("entity", detail));
                }
            };
            rows(asked.get(&path).await?)
        }
        _ => {
            let kinds = "events, event_properties, entity_properties, action_properties, \
                event_property_values, entity_property_values or action_property_values";
            return Err(invalid("kind", &format!("kind is one of: {kinds}.")));
        }
    })
}

enum Entity {
    Person,
    Session,
    Group(String),
}

async fn entity(asked: &Asked, base: &str, query: &Value) -> Result<Entity, Box<Response>> {
    let wanted = query["entity"].as_str().unwrap_or_default().to_lowercase();
    match wanted.trim_end_matches('s') {
        "person" | "user" => return Ok(Entity::Person),
        "session" => return Ok(Entity::Session),
        _ => {}
    }
    let types = rows(asked.get(&format!("{base}/groups_types")).await?);
    let found = types.iter().find(|kind| {
        let name = kind["group_type"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        name == wanted
    });
    match found {
        Some(kind) => Ok(Entity::Group(kind["group_type_index"].to_string())),
        None => Err(invalid(
            "entity",
            "entity is person, session or the name of a group type.",
        )),
    }
}

/// A `RecordingsQuery`, which is the list of recordings here.
pub(super) async fn recordings(asked: &Asked, team: &str) -> Answer {
    let path = recordings_path(team, &asked.body["query"]);
    let answer = asked.get(&path);
    let answer = answer.await?;
    Ok(json!({
        "results": answer["results"],
        "has_next": !answer["next"].is_null(),
        "next_cursor": answer["next"],
    }))
}

fn recordings_path(team: &str, query: &Value) -> String {
    let mut path = format!("/api/projects/{team}/session_recordings?");
    for (theirs, ours) in [
        ("date_from", "date_from"),
        ("date_to", "date_to"),
        ("person_uuid", "person_id"),
        ("order", "order"),
        ("order_direction", "direction"),
        ("after", "after"),
        ("limit", "limit"),
        ("filter_test_accounts", "filter_test_accounts"),
        ("session_ids", "session_ids"),
        ("properties", "properties"),
    ] {
        let value = match &query[theirs] {
            Value::Null => continue,
            Value::Array(list) if list.is_empty() => continue,
            Value::String(text) if theirs == "order_direction" => text.to_lowercase(),
            Value::String(text) => text.clone(),
            // Ours has at most 100 on a page.
            Value::Number(limit) if theirs == "limit" => limit
                .as_i64()
                .map_or(100, |limit| limit.clamp(1, 100))
                .to_string(),
            other => other.to_string(),
        };
        path.push_str(&format!("{ours}={}&", encoded(&value)));
    }
    path.truncate(path.len() - 1);
    path
}

/// A dashboard with new results of its insights.
async fn run_insights(asked: &Asked, team: &str, id: &str) -> Answer {
    let mut path = format!("/api/projects/{team}/dashboards/{id}/?refresh=blocking");
    for name in ["filters_override", "variables_override"] {
        if let Some(value) = asked.given(name) {
            path.push_str(&format!("&{name}={}", encoded(value)));
        }
    }
    let dashboard = asked.get(&path).await?;
    let tiles = dashboard["tiles"].as_array().into_iter().flatten();
    let tiles = tiles.filter(|tile| tile["insight"].is_object());
    let results = tiles.map(|tile| {
        let insight = &tile["insight"];
        let mut out = only(
            insight,
            &["id", "short_id", "name", "derived_name", "description"],
        );
        out.insert("tile_id".into(), tile["id"].clone());
        out.insert("result".into(), insight["result"].clone());
        if !insight["result_error"].is_null() {
            out.insert("error".into(), insight["result_error"].clone());
        }
        out.into()
    });
    let results: Vec<Value> = results.collect();
    Ok(json!({"dashboard": only(&dashboard, &["id", "name", "description"]), "results": results}))
}

/// What was clicked, from the chains of elements that autocapture sends.
async fn elements(asked: &Asked, query: &str) -> Answer {
    let limit = asked.number("limit", 50).clamp(1, 500);
    let offset = asked.number("offset", 0);
    let url = match asked.given("url") {
        Some(_) => " AND properties.$current_url = {url}",
        None => "",
    };
    let text = format!(
        "SELECT elements_chain, count() AS occurrences, event FROM events \
         WHERE event IN ('$autocapture', '$rageclick') AND elements_chain != '' AND {{filters}}{url} \
         GROUP BY elements_chain, event ORDER BY occurrences DESC, elements_chain \
         LIMIT {limit} OFFSET {offset}"
    );
    let mut properties = Value::Null;
    if let Some(given) = asked.given("properties") {
        properties = serde_json::from_str(given).unwrap_or_default();
    }
    let node = json!({
        "kind": "HogQLQuery",
        "query": text,
        "values": {"url": asked.given("url").unwrap_or_default()},
        "filters": {
            "dateRange": {
                "date_from": asked.given("date_from").unwrap_or("-7d"),
                "date_to": asked.given("date_to"),
            },
            "properties": if properties.is_array() { properties } else { json!([]) },
        },
    });
    let answer = asked.post(query, json!({"query": node})).await?;
    let found = rows(answer).into_iter().map(|row| {
        let chain = row[0].as_str().unwrap_or_default();
        json!({"count": row[1], "type": row[2], "elements_chain": chain,
            "elements": elements_of(chain)})
    });
    Ok(page(found.collect()))
}

/// The tag and the text of each element, the clicked one first.
fn elements_of(chain: &str) -> Vec<Value> {
    let mut out = Vec::new();
    // Between two elements stands a `;`, and in quotes it is part of a text.
    let (mut start, mut in_text, mut escaped) = (0, false, false);
    let mut parts = Vec::new();
    for (place, letter) in chain.char_indices() {
        match letter {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => in_text = !in_text,
            ';' if !in_text => {
                parts.push(&chain[start..place]);
                start = place + 1;
            }
            _ => {}
        }
    }
    parts.push(&chain[start..]);
    for part in parts.into_iter().filter(|part| !part.is_empty()) {
        let end = part.find(['.', ':', '"']).unwrap_or(part.len());
        let value = |name: &str| {
            let begin = part.find(&format!("{name}=\""))? + name.len() + 2;
            let rest = &part[begin..];
            Some(rest[..rest.find('"')?].to_owned())
        };
        out.push(json!({
            "tag_name": &part[..end],
            "text": value("text"),
            "href": value("href"),
            "attr_id": value("attr_id"),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_as_text() {
        let answer =
            json!({"columns": ["event", "n"], "results": [["a\nb", 5], ["x".repeat(600), null]]});
        let text = table(&answer, true);
        assert!(text.starts_with("event|n\na b|5\nxxx"), "{text}");
        assert!(text.ends_with("x…|null") && text.len() < 600, "{text}");
        assert!(table(&answer, false).len() > 600);
        assert!(table(&json!({"columns": ["a"], "results": []}), true).contains("no rows"));
    }

    #[test]
    fn asks_for_recordings() {
        let query = json!({"kind": "RecordingsQuery", "order_direction": "DESC", "limit": 500,
            "session_ids": ["a"], "properties": [], "date_to": null, "person_uuid": "p"});
        assert_eq!(
            recordings_path("5", &query),
            "/api/projects/5/session_recordings?person_id=p&direction=desc&limit=100\
             &session_ids=%5B%22a%22%5D"
        );
        assert_eq!(
            recordings_path("5", &json!({})),
            "/api/projects/5/session_recordings"
        );
    }

    #[test]
    fn names_as_text() {
        let names = [
            json!({"name": "$browser", "property_type": "String", "description": "Which"}),
            json!("Chrome"),
            json!(5),
        ];
        assert_eq!(lines(&names), "$browser (String): Which\nChrome\n5");
    }

    #[test]
    fn reads_chains() {
        let chain = r#"button.big:nth-child="1"text="Buy; now"attr_id="buy";div:nth-child="2""#;
        let found = elements_of(chain);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[0]["tag_name"], "button");
        assert_eq!(found[0]["text"], "Buy; now");
        assert_eq!(found[1]["tag_name"], "div");
        assert!(found[1]["text"].is_null());
    }
}
