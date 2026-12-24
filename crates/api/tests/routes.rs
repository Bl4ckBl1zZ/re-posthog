//! Asks for every route of the OpenAPI document as someone who must not get in. New
//! routes are covered by themselves. If yours fails:
//!
//! - Call `context.auth` first, before anything that can fail with another status. Then
//!   look for objects only `WHERE team_id = $1`.
//! - A route for everyone belongs in [`PUBLIC`], and a `POST` that only reads in
//!   [`READS`]. If the body that is made from the schema is refused, give a good one in
//!   [`body_for`].
//! - A route that is not in the document belongs in [`HIDDEN`], [`BY_TOKEN`],
//!   [`BY_KEY`] or [`OPEN`]. Better: put it into the document.
#![allow(clippy::unwrap_used)]

#[path = "routes/bad_input.rs"]
mod bad_input;
#[path = "routes/one_connection.rs"]
mod one_connection;
#[path = "accounts/support.rs"]
#[allow(dead_code)]
mod support;

use std::collections::{BTreeMap, BTreeSet};

use axum::body::Body;
use axum::http::{HeaderValue, Request, StatusCode, header};
use futures::StreamExt as _;
use serde_json::{Map, Value, json};
use support::{As, Server};
use uuid::Uuid;

/// Work without credentials.
const PUBLIC: [&str; 14] = [
    "GET /_health",
    "GET /_preflight/",
    "POST /api/signup/",
    "GET /api/signup/{token}/",
    "POST /api/signup/{token}/",
    "POST /api/login/",
    "POST /api/login/token/",
    "POST /api/logout/",
    "POST /api/reset/",
    "POST /api/reset/check/",
    "POST /api/reset/complete/",
    // The address is the permission.
    "GET /api/shared_recordings/{token}",
    "GET /api/shared_recordings/{token}/blocks",
    "GET /api/shared_recordings/{token}/snapshots",
];

/// Not in the document, but with the same rules as all that are in it.
const HIDDEN: [&str; 10] = [
    "GET /api/projects/{team_id}/dashboards/{id}/sharing",
    "PATCH /api/projects/{team_id}/dashboards/{id}/sharing",
    "POST /api/projects/{team_id}/dashboards/{id}/sharing/refresh",
    "POST /api/projects/{team_id}/dashboards/{id}/sharing/passwords",
    "DELETE /api/projects/{team_id}/dashboards/{id}/sharing/passwords/{password}",
    "GET /api/projects/{team_id}/insights/{id}/sharing",
    "PATCH /api/projects/{team_id}/insights/{id}/sharing",
    "POST /api/projects/{team_id}/insights/{id}/sharing/refresh",
    "POST /api/projects/{team_id}/insights/{id}/sharing/passwords",
    "DELETE /api/projects/{team_id}/insights/{id}/sharing/passwords/{password}",
];

/// For SDKs and shared pages. The token of a project, or a secret part of the address, is
/// the permission. Without a right one there is an error, or nothing in the answer.
const BY_TOKEN: [&str; 34] = [
    "POST /v1/logs",
    "POST /v1/traces",
    "POST /i/v1/logs",
    "POST /i/v1/traces",
    "GET /unsubscribe",
    "POST /unsubscribe",
    "POST /flags",
    "POST /decide",
    "GET /array/{token}/config",
    "GET /array/{token}/config.js",
    "GET /surveys",
    "GET /api/surveys",
    "GET /api/early_access_features",
    "GET /api/web_experiments",
    "POST /e",
    "POST /s",
    "POST /batch",
    "POST /capture",
    "POST /track",
    "POST /engage",
    "POST /i/v0/e",
    "POST /i/v0/ai",
    "POST /i/v0/ai/batch",
    "POST /i/v0/ai/otel",
    "POST /i/v0/ai/otel/v1/traces",
    "POST /i/v1/analytics/events",
    "POST /i/v1/ai/events",
    "GET /api/shared/{token}",
    "POST /api/shared/{token}/unlock",
    "GET /api/shared/{token}/tiles/{tile}",
    // Pictures of text tiles, also on public dashboards.
    "GET /uploaded_media/{id}",
    // Whoever has the link of a survey can answer it.
    "GET /external_surveys/{id}",
    "GET /api/error_tracking/symbol_set_file",
    "PUT /api/error_tracking/symbol_set_file",
];

/// For servers. Need a secret key, and the token of a project is not enough.
const BY_KEY: [&str; 4] = [
    "GET /flags/definitions",
    "GET /api/feature_flag/local_evaluation",
    "GET /api/projects/{team_id}/feature_flags/{id}/remote_config",
    "GET /_metrics",
];

/// Wants a key too, but any will do: each tool asks the routes above with it.
const MCP: &str = "POST /mcp";

/// Says nothing about anybody.
const OPEN: [&str; 6] = [
    "GET /.well-known/oauth-authorization-server",
    "GET /.well-known/oauth-protected-resource",
    "GET /.well-known/oauth-protected-resource/mcp",
    "GET /api/openapi.json",
    "GET /external_surveys/page.js",
    "GET /external_surveys/page.css",
];

/// For apps that people connect. What they send is the permission: a code, a token, or the
/// decision that a person makes later. See `accounts/oauth.rs`.
const OAUTH: [&str; 5] = [
    "POST /oauth/register",
    "POST /oauth/token",
    "POST /oauth/revoke",
    "POST /oauth/introspect",
    "GET /oauth/userinfo",
];

/// Change nothing, or only what the caller has seen, so a key that may only read can use them.
const READS: [&str; 47] = [
    "POST /api/projects/{team_id}/event_filter/try",
    "POST /api/projects/{team_id}/persons/batch_by_distinct_ids",
    "POST /api/projects/{team_id}/persons/batch_by_uuids",
    "POST /api/projects/{team_id}/logs/query",
    "POST /api/projects/{team_id}/logs/sparkline",
    "POST /api/projects/{team_id}/logs/count",
    "POST /api/projects/{team_id}/logs/facet_values",
    "POST /api/projects/{team_id}/logs/alert_query",
    "POST /api/projects/{team_id}/logs/patterns",
    "POST /api/projects/{team_id}/logs/group_by",
    "POST /api/projects/{team_id}/logs/simulate_alert",
    "POST /api/projects/{team_id}/logs/anomalies/scan",
    "POST /api/projects/{team_id}/logs/anomalies/series_bands",
    "POST /api/projects/{team_id}/logs/context",
    "POST /api/projects/{team_id}/logs/count-ranges",
    "POST /api/projects/{team_id}/logs/group-by",
    "POST /api/projects/{team_id}/logs/impact",
    "POST /api/projects/{team_id}/logs/patterns_diff",
    "POST /api/projects/{team_id}/logs/services",
    "POST /api/projects/{team_id}/tracing/spans/query",
    "POST /api/projects/{team_id}/tracing/spans/trace/{trace_id}",
    "POST /api/projects/{team_id}/tracing/spans/sparkline",
    "POST /api/projects/{team_id}/tracing/spans/count",
    "POST /api/projects/{team_id}/tracing/spans/duration-histogram",
    "POST /api/projects/{team_id}/tracing/spans/latency-heatmap",
    "POST /api/projects/{team_id}/tracing/spans/operations",
    "POST /api/projects/{team_id}/tracing/spans/aggregate",
    "POST /api/projects/{team_id}/tracing/spans/attribute-breakdown",
    "POST /api/projects/{team_id}/tracing/spans/tree",
    "POST /api/projects/{team_id}/tracing/spans/service_health",
    "POST /api/projects/{project_id}/alerts/simulate/",
    "POST /api/projects/{team_id}/error_tracking/issues/query",
    "POST /api/projects/{team_id}/error_tracking/issues/{id}/events",
    "POST /api/projects/{team_id}/error_tracking/issues/{id}/numbers",
    "POST /api/projects/{team_id}/error_tracking/issues/{id}/breakdown",
    "POST /api/projects/{team_id}/error_tracking/rules/{kind}/test",
    "POST /api/projects/{team_id}/session_recordings/batch_check_exists",
    "POST /api/projects/{team_id}/session_recordings/viewed",
    "POST /api/projects/{team_id}/error_tracking/stack_frames/batch_get",
    "POST /api/environments/{team_id}/query/",
    "POST /api/environments/{team_id}/query/autocomplete/",
    "POST /api/environments/{team_id}/query/validate/",
    "POST /api/projects/{team_id}/feature_flags/user_blast_radius",
    "POST /api/projects/{team_id}/feature_flags/{id}/test_evaluation",
    "POST /api/projects/{team_id}/actions/preview",
    "POST /api/projects/{team_id}/experiments/calculate_running_time",
    "POST /api/projects/{team_id}/experiments/{id}/session_event_deltas",
];

/// About the caller, so that there is nobody else's to ask for.
const OWN: [&str; 9] = [
    "GET /api/organizations/",
    "POST /api/organizations/",
    "GET /api/projects/",
    "POST /api/projects/",
    "GET /api/personal_api_keys/",
    "POST /api/personal_api_keys/",
    "GET /api/oauth/apps/",
    "GET /api/oauth/authorize/",
    "POST /api/oauth/authorize/",
];

/// Things that need another one first. Test in the crate that they are not found in
/// another project.
const NEEDS_MORE: [&str; 7] = [
    "POST /api/projects/{project_id}/alerts/",
    "POST /api/projects/{project_id}/subscriptions/",
    "POST /api/projects/{team_id}/error_tracking/rules/{kind}",
    "POST /api/projects/{team_id}/scheduled_changes",
    "POST /api/projects/{team_id}/batch_exports/{id}/runs",
    "POST /api/projects/{team_id}/error_tracking/issues/{id}/links",
    "POST /api/projects/{team_id}/folders/shortcuts/",
];

/// Work for deleted things too, so for those of others they are empty instead of not there.
const HISTORIES: [&str; 1] = ["GET /api/projects/{team_id}/surveys/{id}/activity"];

/// Good bodies where the schema says too little.
fn body_for(route: &str) -> Option<Value> {
    Some(match route {
        "POST /api/personal_api_keys/" => json!({ "label": "x", "scopes": ["insight:read"] }),
        "POST /api/projects/{team_id}/feature_flags" => json!({
            "key": "a-flag",
            "filters": { "groups": [{ "properties": [], "rollout_percentage": 100 }] },
        }),
        "POST /api/projects/{team_id}/feature_flags/{id}/copy" => {
            json!({ "target_project_ids": [1] })
        }
        "POST /api/projects/{team_id}/actions" => {
            json!({ "name": "An action", "steps": [{ "event": "$pageview" }] })
        }
        "POST /api/projects/{team_id}/event_filter/try" => json!({ "filter": {
            "type": "condition", "field": "event_name", "operator": "exact", "value": "x",
        } }),
        "POST /api/projects/{team_id}/reminders/" => {
            let tomorrow = chrono::Utc::now() + chrono::Duration::days(1);
            json!({ "title": "Look", "next_at": tomorrow.to_rfc3339() })
        }
        "POST /api/projects/{team_id}/starred/" => {
            json!({ "type": "dashboard", "ref": "1", "name": "Mine", "href": "dashboard/1" })
        }
        "POST /api/projects/{team_id}/saved_views" => {
            json!({ "context": "persons", "name": "Mine", "columns": ["email"] })
        }
        "POST /api/projects/{team_id}/web_analytics_filter_presets/" => json!({ "name": "Mine" }),
        "POST /api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings/bulk_add"
        | "POST /api/projects/{team_id}/session_recordings/playlists/{short_id}/recordings/bulk_remove" =>
        {
            json!({ "session_recording_ids": ["a-session"] })
        }
        "POST /api/projects/{team_id}/annotations" => json!({ "content": "A note" }),
        "POST /api/projects/{team_id}/cohorts" => json!({ "name": "A list", "is_static": true }),
        "POST /api/projects/{team_id}/logs/sampling_rules" => json!({
            "name": "Health", "rule_type": "path_drop",
            "config": { "patterns": ["^/health"] },
        }),
        "POST /api/projects/{team_id}/dashboard_templates/" => {
            json!({ "template_name": "A template", "tiles": [{ "type": "TEXT", "body": "Hi" }] })
        }
        "POST /api/projects/{team_id}/dashboard_templates/{id}/copy/"
        | "POST /api/projects/{team_id}/dashboards/{id}/copy_to_project/" => {
            json!({ "to_project": 1 })
        }
        "POST /api/projects/{team_id}/dashboards/{id}/duplicate_tile/" => json!({ "tile_id": 1 }),
        // The smallest GIF.
        "POST /api/projects/{team_id}/uploaded_media/" => json!({
            "name": "dot.gif",
            "data": "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7",
        }),
        "POST /api/projects/{team_id}/data_color_themes/" => {
            json!({ "name": "A theme", "colors": ["#112233"] })
        }
        "POST /api/projects/{team_id}/quick_filters/" => json!({
            "name": "Plan", "property_name": "plan", "contexts": ["dashboards"],
            "options": [{ "id": "a", "label": "Paying", "operator": "exact", "value": "pro" }],
        }),
        "POST /api/projects/{team_id}/dashboards/" => json!({ "name": "A dashboard" }),
        "POST /api/projects/{team_id}/dashboards/{id}/add_insight/" => json!({ "insight_id": 1 }),
        "POST /api/projects/{team_id}/dashboards/{id}/copy_tile/" => {
            json!({ "fromDashboardId": 1, "tileId": 1 })
        }
        "POST /api/projects/{team_id}/dashboards/{id}/create_text_tile/" => json!({ "body": "Hi" }),
        "POST /api/projects/{team_id}/dashboards/{id}/delete_tile/" => json!({ "tile_id": 1 }),
        "PATCH /api/projects/{team_id}/dashboards/{id}/move_tile/" => {
            json!({ "to_dashboard": 1, "tile": { "id": 1 } })
        }
        "POST /api/projects/{team_id}/dashboards/{id}/reorder_tiles/" => {
            json!({ "tile_order": [1] })
        }
        "POST /api/projects/{team_id}/dashboards/{id}/update_text_tile/" => {
            json!({ "tile_id": 1, "body": "Hi" })
        }
        "POST /api/projects/{team_id}/batch_exports" => json!({
            "name": "An export", "interval": "hour", "format": "jsonl", "bucket": "b",
            "access_key_id": "k", "secret_access_key": "a secret",
        }),
        "POST /api/projects/{team_id}/destinations" => json!({
            "name": "A hook",
            "template_id": "webhook",
            "inputs": { "url": "https://example.com/hook" },
        }),
        "POST /api/projects/{team_id}/experiment_holdouts" => {
            json!({ "name": "A holdout", "filters": [{ "rollout_percentage": 5 }] })
        }
        "POST /api/projects/{team_id}/experiment_saved_metrics" => json!({
            "name": "A metric",
            "query": {
                "kind": "ExperimentMetric",
                "metric_type": "mean",
                "source": { "kind": "EventsNode", "event": "buy" },
            },
        }),
        "POST /api/projects/{team_id}/experiments" => json!({
            "name": "An experiment", "feature_flag_key": "try", "allow_unknown_events": true,
        }),
        "POST /api/projects/{team_id}/logs/views" => json!({ "name": "A view", "filters": {} }),
        "POST /api/projects/{team_id}/tracing/views" => {
            json!({ "name": "A view", "filters": {} })
        }
        "POST /api/projects/{team_id}/surveys" => json!({
            "name": "A survey",
            "type": "popover",
            "questions": [{ "type": "open", "question": "Why?" }],
        }),
        "POST /api/projects/{team_id}/insight_variables/" => {
            json!({ "name": "A variable", "type": "String" })
        }
        "POST /api/projects/{team_id}/insights/" => {
            json!({ "name": "An insight", "query": { "kind": "HogQLQuery", "query": "select 1" } })
        }
        "POST /api/projects/{team_id}/llm_prompts/" => {
            json!({ "name": "a-prompt", "prompt": "Be brief." })
        }
        "POST /api/projects/{team_id}/early_access_feature" => {
            json!({ "name": "A feature", "stage": "beta" })
        }
        _ => return None,
    })
}

/// Below one project or environment, whatever the parameter is called.
fn is_in_project(path: &str) -> bool {
    path.starts_with("/api/projects/{") || path.starts_with("/api/environments/{")
}

#[derive(Clone)]
struct Route {
    /// `GET /api/projects/{team_id}/persons`
    name: String,
    method: String,
    path: String,
    /// Schemas of what is in the path.
    ids: BTreeMap<String, Value>,
    query: String,
    body: Value,
}

/// The smallest value that fits.
fn example(doc: &Value, schema: &Value, depth: usize) -> Value {
    if let Some(name) = schema["$ref"].as_str() {
        return example(
            doc,
            doc.pointer(name.trim_start_matches('#')).unwrap(),
            depth + 1,
        );
    }
    if depth > 20 {
        return Value::Null;
    }
    if let Some(first) = schema["enum"].get(0) {
        return first.clone();
    }
    if let Some(all) = schema["allOf"].as_array() {
        let mut whole = Map::new();
        for part in all {
            match example(doc, part, depth + 1) {
                Value::Object(part) => whole.extend(part),
                other => return other,
            }
        }
        return whole.into();
    }
    for choice in ["oneOf", "anyOf"] {
        let choices = schema[choice].as_array().into_iter().flatten();
        if let Some(first) = { choices }.find(|choice| choice["type"] != "null") {
            return example(doc, first, depth + 1);
        }
    }
    let kinds = schema["type"].as_array();
    let kind = kinds.and_then(|kinds| kinds.iter().find(|kind| *kind != "null"));
    match kind.unwrap_or(&schema["type"]).as_str() {
        Some("string") => match schema["format"].as_str() {
            Some("uuid") => json!(Uuid::nil()),
            Some("date-time") => json!("2099-01-01T00:00:00Z"),
            Some("date") => json!("2099-01-01"),
            _ => json!("x"),
        },
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(true),
        Some("array") => json!([]),
        Some("null") => Value::Null,
        _ => {
            let required = schema["required"].as_array().into_iter().flatten();
            let fields = required.filter_map(|name| {
                let name = name.as_str()?;
                let value = example(doc, &schema["properties"][name], depth + 1);
                Some((name.to_owned(), value))
            });
            Value::Object(fields.collect())
        }
    }
}

/// Every path of the server but `/`, which is the web app. Axum has no list of them, but
/// shows it for debugging.
fn paths(server: &Server) -> BTreeSet<String> {
    let router = app_api::plain_router(Some(server.context.clone()));
    let text = format!("{router:?}");
    let paths = text.split("RouteId(").filter_map(|part| {
        let (id, rest) = part.split_once("): \"")?;
        id.parse::<u32>().ok()?;
        rest.split('"').next()
    });
    let paths = paths
        .filter(|path| path.len() > 1 && path.starts_with('/') && !path.contains("__private__"));
    paths.map(str::to_owned).collect()
}

/// The same path below `/api/projects/` and without a slash at the end, since many work in
/// all these forms.
fn plain(path: &str) -> String {
    let path = path.trim_end_matches('/');
    path.replacen("/api/environments/", "/api/projects/", 1)
}

fn hidden() -> impl Iterator<Item = Route> {
    HIDDEN.iter().map(|name| {
        let (method, path) = name.split_once(' ').unwrap();
        let names = path.split('{').skip(1);
        let names = names.map(|part| part.split('}').next().unwrap());
        Route {
            name: (*name).to_owned(),
            method: method.to_owned(),
            path: path.to_owned(),
            ids: names
                .map(|name| (name.to_owned(), json!({ "type": "integer" })))
                .collect(),
            query: String::new(),
            body: json!({}),
        }
    })
}

fn routes() -> Vec<Route> {
    let doc = serde_json::to_value(app_api::openapi()).unwrap();
    let mut routes = Vec::new();
    for (path, methods) in doc["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            let method = method.to_uppercase();
            let name = format!("{method} {path}");
            let parameters = operation["parameters"].as_array().into_iter().flatten();
            let (mut ids, mut query) = (BTreeMap::new(), String::new());
            for parameter in parameters {
                let title = parameter["name"].as_str().unwrap();
                if parameter["in"] == "path" {
                    ids.insert(title.to_owned(), parameter["schema"].clone());
                } else if parameter["in"] == "query" && parameter["required"] == true {
                    let value = example(&doc, &parameter["schema"], 0);
                    let value = value.as_str().map_or(value.to_string(), str::to_owned);
                    query.push(if query.is_empty() { '?' } else { '&' });
                    query.push_str(&format!("{title}={value}"));
                }
            }
            let schema = &operation["requestBody"]["content"]["application/json"]["schema"];
            let body = body_for(&name).unwrap_or_else(|| match schema {
                Value::Null => Value::Null,
                schema => example(&doc, schema, 0),
            });
            routes.push(Route {
                name,
                method,
                path: path.clone(),
                ids,
                query,
                body,
            });
        }
    }
    routes
}

struct World {
    server: Server,
    /// Of an organisation with a private project.
    owner: As,
    /// In the same organisation, but not in the project.
    colleague: As,
    /// Owns another organisation.
    stranger: As,
    /// Keys of the owner. No route needs the scopes of both.
    useless: [As; 2],
    reads: As,
    ids: BTreeMap<&'static str, String>,
    /// The project of the stranger.
    other: BTreeMap<&'static str, String>,
}

async fn world() -> World {
    let server = Server::new(false).await;
    let mut places = Vec::new();
    let mut people = Vec::new();
    for _ in 0..2 {
        let organization = server.organization().await;
        let owner = server.member(organization, 15).await;
        let (project, teams) = server.project(organization, true, 1).await;
        places.push(BTreeMap::from([
            ("organization", organization.to_string()),
            ("project", project.to_string()),
            ("environment", teams[0].to_string()),
            ("team_id", teams[0].to_string()),
            ("project_id", teams[0].to_string()),
        ]));
        people.push((organization, owner));
    }
    let (_, stranger) = people.pop().unwrap();
    let (organization, owner) = people.pop().unwrap();
    let colleague = server.member(organization, 1).await;
    let key = async |scopes: &[&str]| server.personal_key(owner.id, scopes, None, None).await;
    let useless = [key(&["comment:write"]).await, key(&["tracing:write"]).await];
    let reads = app_api::accounts::SCOPE_OBJECTS.map(|object| format!("{object}:read"));
    let reads = key(&reads.each_ref().map(String::as_str)).await;
    let id = sqlx::query_scalar("SELECT id FROM personal_api_keys WHERE user_id = $1 LIMIT 1");
    let id: String = id.bind(owner.id).fetch_one(&server.pool).await.unwrap();
    let other = places.pop().unwrap();
    let mut ids = places.pop().unwrap();
    ids.insert("user", colleague.uuid.to_string());
    ids.insert("self", owner.uuid.to_string());
    ids.insert("own key", id);
    World {
        owner: owner.cookie,
        colleague: colleague.cookie,
        stranger: stranger.cookie,
        useless,
        reads,
        ids,
        other,
        server,
    }
}

impl World {
    /// `objects` go before the ids that every place has.
    fn path(
        &self,
        route: &Route,
        place: &BTreeMap<&str, String>,
        object: Option<(&str, &str)>,
    ) -> String {
        let mut path = route.path.clone();
        for (name, schema) in &route.ids {
            let known = match name.as_str() {
                "user" if route.path.starts_with("/api/users/") => Some("self"),
                "id" if route.path.starts_with("/api/personal_api_keys/") => Some("own key"),
                name => Some(name),
            };
            let value = match object {
                Some((title, value)) if title == name => value.to_owned(),
                _ => match known.and_then(|known| place.get(known)) {
                    Some(value) => value.clone(),
                    None if schema["type"] == "integer" => "1".into(),
                    None if schema["enum"].is_array() => {
                        schema["enum"][0].as_str().unwrap().to_owned()
                    }
                    None => Uuid::nil().to_string(),
                },
            };
            path = path.replace(&format!("{{{name}}}"), &value);
        }
        path.push_str(&route.query);
        path
    }

    async fn ask(&self, who: &As, route: &Route, path: &str) -> support::Reply {
        self.server
            .call(who, &route.method, path, route.body.clone())
            .await
    }

    /// What a browser sends from a page of another site.
    async fn ask_from_page(
        &self,
        route: &Route,
        path: &str,
        origin: Option<&str>,
    ) -> support::Reply {
        let mut request = Request::builder()
            .method(route.method.as_str())
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(route.body.to_string()))
            .unwrap();
        *request.headers_mut() = self.owner.headers();
        let headers = request.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.remove(header::ORIGIN);
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        self.server.send(request).await
    }

    /// All that is wrong with the route.
    async fn faults(&self, route: &Route) -> Vec<String> {
        let mut faults = Vec::new();
        let mut check = |who: &str, reply: &support::Reply, expected: &[u16]| {
            if !expected.contains(&reply.status.as_u16()) {
                let name = format!("{} {}", route.method, route.path);
                let (status, body) = (reply.status, &reply.body);
                let body: String = body.to_string().chars().take(200).collect();
                faults.push(format!(
                    "{name}\n    {who}: {status}, not {expected:?}: {body}"
                ));
            }
        };
        let name = route.name.as_str();
        let is_public = PUBLIC.contains(&name);
        let path = self.path(route, &self.ids, None);
        // PostHog has such: nobody may, whatever they are.
        if self.ask(&As::Nobody, route, &path).await.status == 405 {
            let owner = self.ask(&self.owner, route, &path).await;
            check("the owner, though nobody else may", &owner, &[405]);
            return faults;
        }
        let writes = route.method != "GET" && !READS.contains(&name);
        if writes {
            let origin = Some("https://evil.example");
            let reply = self.ask_from_page(route, &path, origin).await;
            check("cookie, from another site", &reply, &[403]);
            if !is_public {
                let reply = self.ask_from_page(route, &path, None).await;
                check("cookie, without an origin", &reply, &[403]);
            }
        } else {
            let origin = Some("https://evil.example");
            let reply = self.ask_from_page(route, &path, origin).await;
            if reply
                .headers
                .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            {
                check("another site may read it with the cookie", &reply, &[]);
            }
        }
        if is_public {
            return faults;
        }
        let nobody = self.ask(&As::Nobody, route, &path).await;
        check("without credentials", &nobody, &[401]);
        let wrong = As::Key("phx_00000000000000000000000000000000000".into());
        check(
            "with a wrong key",
            &self.ask(&wrong, route, &path).await,
            &[401],
        );
        if !OWN.contains(&name) {
            let reply = self.ask(&self.stranger, route, &path).await;
            check("someone of another organisation", &reply, &[403, 404]);
        }
        if is_in_project(&route.path) {
            let reply = self.ask(&self.colleague, route, &path).await;
            check("someone without access to the project", &reply, &[403, 404]);
        }
        let first = self.ask(&self.useless[0], route, &path).await;
        if first.status != 403 {
            let second = self.ask(&self.useless[1], route, &path).await;
            check("a key without the scope", &second, &[403]);
        }
        if writes {
            let reply = self.ask(&self.reads, route, &path).await;
            check("a key that may only read", &reply, &[403]);
        }
        faults
    }
}

#[test]
fn the_lists_name_real_routes() {
    let routes = routes();
    for name in PUBLIC
        .iter()
        .chain(&READS)
        .chain(&OWN)
        .chain(&NEEDS_MORE)
        .chain(&HISTORIES)
    {
        assert!(routes.iter().any(|route| route.name == *name), "{name}");
    }
}

#[tokio::test]
async fn nobody_gets_in_without_the_right() {
    let world = world().await;
    let mut routes = routes();
    assert!(routes.len() > 100);
    routes.extend(hidden());
    // Under their other addresses too.
    let mut paths = paths(&world.server);
    // These two also stand for each other if there is something after the id.
    let swapped: Vec<String> = paths
        .iter()
        .filter_map(|path| {
            let rest = path.strip_prefix("/api/projects/")?;
            let (_, own) = rest.split_once('/')?;
            (!own.is_empty()).then(|| format!("/api/environments/{rest}"))
        })
        .collect();
    paths.extend(swapped);
    let others = routes.iter().flat_map(|route| {
        let same = |path: &&String| **path != route.path && plain(path) == plain(&route.path);
        let others = paths.iter().filter(same);
        others.map(|path| Route {
            path: path.clone(),
            ..route.clone()
        })
    });
    let others: Vec<Route> = others.collect();
    assert!(others.len() > 50);
    routes.extend(others);
    let faults = futures::stream::iter(&routes).map(|route| world.faults(route));
    let faults: Vec<Vec<String>> = faults.buffer_unordered(8).collect().await;
    let mut faults = faults.concat();
    faults.sort_unstable();
    assert!(
        faults.is_empty(),
        "{} faults. The top of this file says what to do.\n{}",
        faults.len(),
        faults.join("\n")
    );
}

#[tokio::test]
async fn no_route_is_unknown() {
    let world = world().await;
    let paths = paths(&world.server);
    assert!(paths.len() > 200, "{} paths", paths.len());
    let lists = [&HIDDEN[..], &BY_TOKEN, &BY_KEY, &[MCP], &OPEN, &OAUTH].concat();
    let listed = lists.iter().map(|name| name.split_once(' ').unwrap().1);
    let listed: BTreeSet<String> = listed.map(plain).collect();
    let documented = routes().into_iter().map(|route| plain(&route.path));
    let documented: BTreeSet<String> = documented.collect();
    let there: BTreeSet<String> = paths.iter().map(|path| plain(path)).collect();
    let known: BTreeSet<String> = listed.union(&documented).cloned().collect();
    let unknown: Vec<_> = there.difference(&known).collect();
    assert!(
        unknown.is_empty(),
        "not in the document or a list: {unknown:#?}"
    );
    let gone: Vec<_> = listed.difference(&there).collect();
    assert!(gone.is_empty(), "in a list, but not there: {gone:#?}");
}

/// What the document does not have, with nothing, with something made up, and with what
/// is not enough.
#[tokio::test]
async fn sdk_routes_need_a_token_or_key() {
    let world = world().await;
    let team: i64 = world.ids["team_id"].parse().unwrap();
    let token = sqlx::query_scalar("SELECT api_token FROM teams WHERE id = $1").bind(team);
    let token: String = token.fetch_one(&world.server.pool).await.unwrap();
    let mut faults = Vec::new();
    for name in BY_TOKEN {
        let (method, path) = name.split_once(' ').unwrap();
        let path = path.replace("{tile}", "1").replace("{id}", "{token}");
        let made_up = "phc_00000000000000000000000000000000000000000000";
        let event = json!({ "event": "x", "distinct_id": "ann", "properties": {} });
        let with = |token: &str| {
            json!({ "api_key": token, "token": token, "event": "x", "distinct_id": "ann",
                "properties": { "distinct_id": "ann", "token": token }, "batch": [event] })
        };
        let query = format!("?token={made_up}&pass={made_up}");
        let asks = [
            ("with nothing", path.replace("{token}", "x"), json!({})),
            (
                "with a made-up token",
                format!("{}{query}", path.replace("{token}", made_up)),
                with(made_up),
            ),
        ];
        for (what, path, body) in asks {
            for who in [&As::Nobody, &world.owner] {
                let slash = if path.starts_with("/api/shared/") {
                    "/"
                } else {
                    ""
                };
                let path = match path.split_once('?') {
                    Some((path, query)) => format!("{path}{slash}?{query}"),
                    None => format!("{path}{slash}"),
                };
                let reply = world.server.call(who, method, &path, body.clone()).await;
                let lists = reply.body.as_object();
                let is_empty = lists.is_some_and(|lists| {
                    !lists.is_empty() && lists.values().all(|list| *list == json!([]))
                });
                let is_refused = [400, 401, 403, 404, 415, 422].contains(&reply.status.as_u16());
                if !is_refused && !is_empty {
                    faults.push(format!(
                        "{name}\n    {what}: {} {}",
                        reply.status, reply.body
                    ));
                }
            }
        }
    }
    let wrong = As::Key("phx_00000000000000000000000000000000000".into());
    let [first, second] = &world.useless;
    for name in BY_KEY {
        let (method, path) = name.split_once(' ').unwrap();
        let path = path.replace("{team_id}", &team.to_string());
        let path = format!("{}?token={token}", path.replace("{id}", "1"));
        for (what, who) in [
            ("only the token", &As::Nobody),
            ("a wrong key", &wrong),
            ("a cookie of the owner", &world.owner),
            ("a cookie of somebody else", &world.stranger),
            ("a key without the scope", first),
            ("another key without the scope", second),
        ] {
            let reply = world.server.call(who, method, &path, Value::Null).await;
            if ![401, 403].contains(&reply.status.as_u16()) {
                faults.push(format!(
                    "{name}\n    {what}: {} {}",
                    reply.status, reply.body
                ));
            }
        }
    }
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    for (what, who) in [
        ("nothing", &As::Nobody),
        ("a wrong key", &wrong),
        ("a cookie", &world.owner),
    ] {
        let reply = world.server.call(who, "POST", "/mcp", hello.clone()).await;
        if reply.status != 401 {
            faults.push(format!(
                "{MCP}\n    {what}: {} {}",
                reply.status, reply.body
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// Makes one of each thing that has a `POST` for the list and a path for one of them.
/// Then someone asks for it through a project of their own.
#[tokio::test]
async fn things_of_another_project_are_not_found() {
    let world = world().await;
    let routes = routes();
    let (mut faults, mut made) = (Vec::new(), Vec::new());
    for create in routes.iter().filter(|route| route.method == "POST") {
        let list = create.path.trim_end_matches('/');
        let below: Vec<(&Route, &str)> = routes
            .iter()
            .filter_map(|route| {
                let rest = route.path.strip_prefix(list)?.strip_prefix("/{")?;
                Some((route, rest.split_once('}')?.0))
            })
            .collect();
        if !is_in_project(list) || below.is_empty() || NEEDS_MORE.contains(&create.name.as_str()) {
            continue;
        }
        let path = world.path(create, &world.ids, None);
        let new = world.ask(&world.owner, create, &path).await;
        if !matches!(new.status, StatusCode::OK | StatusCode::CREATED) {
            faults.push(format!(
                "{}\n    could not make one, see `body_for`: {} {}",
                create.name, new.status, new.body
            ));
            continue;
        }
        made.push(&create.name);
        // The one who made it still finds it at the end.
        let mut last = None;
        for (route, title) in below {
            let id = match &new.body[title] {
                Value::Null => &new.body["id"],
                id => id,
            };
            let id = id.as_str().map_or(id.to_string(), str::to_owned);
            let theirs = world.path(route, &world.other, Some((title, &id)));
            let reply = world.ask(&world.stranger, route, &theirs).await;
            let expected = [403, 404, 405];
            let is_empty = reply.body["results"] == json!([]);
            if HISTORIES.contains(&route.name.as_str()) && is_empty {
                continue;
            }
            if !expected.contains(&reply.status.as_u16()) {
                let (name, status) = (&route.name, reply.status);
                faults.push(format!("{name}\n    of another project: {status}"));
            }
            let ends = route.path.trim_end_matches('/').ends_with('}');
            if route.method == "GET" && ends && route.path.matches('{').count() == 2 {
                last = Some((route, world.path(route, &world.ids, Some((title, &id)))));
            }
        }
        if let Some((route, path)) = last {
            let reply = world.ask(&world.owner, route, &path).await;
            if reply.status != 200 {
                faults.push(format!("{}\n    is gone: {}", route.name, reply.status));
            }
        }
    }
    assert!(faults.is_empty(), "made {made:?}\n{}", faults.join("\n"));
    assert!(made.len() >= 10, "{made:?}");
}
