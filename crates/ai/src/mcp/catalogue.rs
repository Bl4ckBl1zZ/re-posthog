//! All tools with their arguments, and which of them a client gets. What a tool takes comes
//! from the description of our own API where the table does not say it, so a new field is
//! there for assistants as well.

use std::collections::HashMap;

use axum::http::{HeaderMap, Method, Uri};
use serde_json::{Map, Value, json};

use super::more::MORE;
use super::tools::{Does, TOOLS, Tool};

/// How deep the parts of a schema are followed. Below that anything is taken, and our API
/// says what is wrong.
const DEPTH: usize = 5;

/// What an assistant gets without asking: enough for most questions, and little enough to
/// leave room for them. `exec` finds and calls the others.
const USUAL: &[&str] = &[
    "projects-get",
    "read-data-schema",
    "execute-sql",
    "query-trends",
    "query-funnel",
    "query-retention",
    "insights-list",
    "insight-get",
    "insight-query",
    "insight-create",
    "dashboards-get-all",
    "dashboard-get",
    "dashboard-create",
    "feature-flag-get-all",
    "feature-flag-get-definition-by-key",
    "create-feature-flag",
    "update-feature-flag",
    "experiment-list",
    "experiment-get",
    "surveys-get-all",
    "query-error-tracking-issues-list",
    "query-error-tracking-issue",
    "query-error-tracking-issue-events",
    "query-session-recordings-list",
    "persons-list",
    "query-logs",
    "query-llm-traces-list",
    "annotation-create",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Place {
    Path,
    Query,
    Body,
}

pub(super) struct Argument {
    /// As the assistant calls it.
    pub given: String,
    /// As our API does.
    pub sent: String,
    pub place: Place,
    pub is_needed: bool,
    about: Value,
}

pub(super) struct Listed {
    pub tool: &'static Tool,
    pub group: &'static str,
    pub arguments: Vec<Argument>,
    /// Others are taken as well.
    pub takes_all: bool,
}

pub(super) struct Catalogue {
    /// In the same order for everyone, so that clients and models can keep the list.
    all: Vec<Listed>,
    places: HashMap<&'static str, usize>,
}

impl Catalogue {
    /// `doc` is the OpenAPI description of our API.
    pub fn new(doc: &Value) -> Self {
        let tools = TOOLS.iter().chain(MORE);
        let mut all: Vec<_> = tools.map(|tool| Listed::new(tool, doc)).collect();
        all.sort_by_key(|listed| listed.tool.name);
        let places = all.iter().enumerate();
        let places = places.map(|(place, listed)| (listed.tool.name, place));
        let places = places.collect();
        Self { all, places }
    }

    pub fn find(&self, name: &str) -> Option<&Listed> {
        self.places.get(name).map(|place| &self.all[*place])
    }

    pub fn all(&self) -> impl Iterator<Item = &Listed> {
        self.all.iter()
    }

    /// Open tools whose address the description does not have. For a test.
    pub fn strangers(&self, doc: &Value) -> Vec<String> {
        let open = self.all.iter().filter(|listed| listed.tool.is_open);
        let open = open.filter(|listed| operation(doc, listed.tool).is_none());
        let open = open.map(|listed| format!("{} {}", listed.tool.method, listed.tool.path));
        open.collect()
    }
}

impl Listed {
    fn new(tool: &'static Tool, doc: &Value) -> Self {
        let mut arguments = Vec::new();
        if tool.has_project() {
            let text = "From projects-get. Can be left out if the connection has a project, or sees only one";
            arguments.push(Argument {
                given: "project_id".into(),
                sent: "project_id".into(),
                place: Place::Path,
                is_needed: false,
                about: json!({"type": "integer", "description": text}),
            });
        }
        let known = match tool.is_open {
            true => operation(doc, tool),
            false => None,
        };
        // An address that only the translations know takes what it is given.
        let is_unknown = tool.is_open && known.is_none();
        let mut from_api = match known {
            Some(known) => described(doc, tool, known),
            None => in_path(tool),
        };
        for ((given, sent, is_needed), (_, kind, text)) in tool.names().zip(tool.fields) {
            let mut about = match *kind {
                "any" => json!({"description": text}),
                "array" => json!({"type": "array", "description": text, "items": {}}),
                kind => json!({"type": kind, "description": text}),
            };
            let old = from_api.iter().position(|old| old.sent == sent);
            let place = match old.map(|old| from_api.remove(old)) {
                Some(old) => {
                    if *kind == "any" {
                        about = old.about;
                        about["description"] = (*text).into();
                    }
                    old.place
                }
                None if tool.path.contains(&format!("{{{sent}}}")) => Place::Path,
                None if tool.method == Method::GET => Place::Query,
                None => Place::Body,
            };
            arguments.push(Argument {
                given: given.into(),
                sent: sent.into(),
                place,
                is_needed,
                about,
            });
        }
        // What the tool says itself is not an argument.
        if let Does::Adds(name, _) = tool.does {
            from_api.retain(|one| one.sent != name || one.place == Place::Path);
        }
        // Deleting takes nothing but what is deleted.
        if matches!(tool.does, Does::Adds("deleted", "true")) {
            from_api.retain(|one| one.place == Place::Path);
        }
        arguments.append(&mut from_api);
        Self {
            tool,
            group: group(tool),
            arguments,
            takes_all: is_unknown || matches!(tool.does, Does::Asks(_)),
        }
    }

    pub fn schema(&self) -> Value {
        let properties = self.arguments.iter();
        let properties = properties.map(|one| (one.given.clone(), one.about.clone()));
        let needed = self.arguments.iter().filter(|one| one.is_needed);
        json!({
            "type": "object",
            "properties": Map::from_iter(properties),
            "required": needed.map(|one| one.given.as_str()).collect::<Vec<_>>(),
            "additionalProperties": self.takes_all,
        })
    }

    pub fn describe(&self) -> Value {
        json!({
            "name": self.tool.name,
            "title": title(self.tool.name),
            "description": self.tool.description,
            "inputSchema": self.schema(),
            "annotations": self.hints(),
        })
    }

    pub fn hints(&self) -> Value {
        let name = self.tool.name;
        let only_reads = self.tool.only_reads();
        // The others overwrite, merge or remove something.
        let adds = ["create", "duplicate", "create-tile", "create-feature-flag"];
        let changes = [
            "merge-create",
            "split-create",
            "delete-create",
            "tags-create",
        ];
        let adds = adds.iter().any(|end| name.ends_with(end))
            && !changes.iter().any(|end| name.ends_with(end));
        let is_destructive = self.tool.is_dangerous || (!only_reads && !adds);
        json!({
            "readOnlyHint": only_reads,
            "destructiveHint": is_destructive,
            "idempotentHint": only_reads || self.tool.is_dangerous,
            "openWorldHint": false,
        })
    }
}

fn title(name: &str) -> String {
    let text = name.replace('-', " ");
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => text,
    }
}

/// The parts of a path, with `{}` for each that is filled in. `environments` and `projects`
/// are the same for most endpoints.
fn parts(path: &str) -> impl Iterator<Item = &str> {
    let path = path.trim_matches('/').split('/');
    path.map(|part| match part {
        "environments" => "projects",
        part if part.starts_with('{') => "{}",
        part => part,
    })
}

fn operation<'a>(doc: &'a Value, tool: &Tool) -> Option<(&'a str, &'a Value)> {
    let paths = doc["paths"].as_object()?;
    let method = tool.method.as_str().to_lowercase();
    let same = |path: &str| {
        // `@me` and the like stand where the description has a name in braces.
        let (mut own, mut other) = (parts(tool.path), parts(path));
        loop {
            match (own.next(), other.next()) {
                (None, None) => return true,
                (Some(a), Some(b)) if a == b || (b == "{}" && a.starts_with('@')) => {}
                _ => return false,
            }
        }
    };
    let found = paths.iter().filter(|(path, _)| same(path));
    let found = found.filter_map(|(path, methods)| Some((path.as_str(), methods.get(&method)?)));
    // A project and an environment themselves are not the same.
    let kind = tool.path.split('/').nth(2);
    found.min_by_key(|(path, _)| path.split('/').nth(2) != kind)
}

/// What the address itself names, for an open tool that the description does not know.
fn in_path(tool: &Tool) -> Vec<Argument> {
    let parts = tool.path.split('/').filter(|_| tool.is_open);
    let names = parts.filter_map(|part| part.strip_prefix('{')?.strip_suffix('}'));
    let names = names.filter(|name| *name != "project_id");
    let all = names.map(|name| Argument {
        given: name.into(),
        sent: name.into(),
        place: Place::Path,
        is_needed: true,
        about: json!({"type": "string"}),
    });
    all.collect()
}

/// The arguments of an operation in the description.
fn described(doc: &Value, tool: &Tool, (path, about): (&str, &Value)) -> Vec<Argument> {
    let mut all = Vec::new();
    let listed = about["parameters"].as_array().into_iter().flatten();
    let listed: Vec<_> = listed.collect();
    // The table names what is in the path, in the same order.
    let theirs = path.trim_matches('/').split('/');
    for (own, their) in tool.path.trim_matches('/').split('/').zip(theirs) {
        let bare = |part: &str| {
            let part = part.strip_prefix('{')?.strip_suffix('}')?;
            Some(part.trim_start_matches('*').to_owned())
        };
        let (Some(own), Some(their)) = (bare(own), bare(their)) else {
            continue;
        };
        if own == "project_id" {
            continue;
        }
        let one = listed.iter().find(|one| one["name"] == *their);
        all.push(Argument {
            given: own.clone(),
            sent: own,
            place: Place::Path,
            is_needed: true,
            about: match one {
                Some(one) => explained(doc, &one["schema"], &one["description"]),
                None => json!({"type": "string"}),
            },
        });
    }
    for one in listed.iter().filter(|one| one["in"] == "query") {
        let name = one["name"].as_str().unwrap_or_default();
        all.push(Argument {
            given: name.into(),
            sent: name.into(),
            place: Place::Query,
            is_needed: one["required"] == true,
            about: explained(doc, &one["schema"], &one["description"]),
        });
    }
    let body = &about["requestBody"]["content"]["application/json"]["schema"];
    let mut fields = Vec::new();
    collect(doc, body, DEPTH, &mut fields);
    for (name, schema, is_needed) in fields {
        // One that stands in the path or query already is said there.
        if !all.iter().any(|one: &Argument| one.sent == name) {
            all.push(Argument {
                given: name.clone(),
                sent: name,
                place: Place::Body,
                is_needed,
                about: resolved(doc, &schema, DEPTH),
            });
        }
    }
    all
}

fn explained(doc: &Value, schema: &Value, text: &Value) -> Value {
    let mut about = resolved(doc, schema, DEPTH);
    if let (Some(text), Some(about)) = (text.as_str(), about.as_object_mut()) {
        about.insert("description".into(), text.into());
    }
    about
}

fn target<'a>(doc: &'a Value, schema: &'a Value) -> &'a Value {
    let name = schema["$ref"].as_str();
    let name = name.and_then(|name| name.strip_prefix("#/components/schemas/"));
    match name {
        Some(name) => &doc["components"]["schemas"][name],
        None => schema,
    }
}

/// The fields of a body, also of one that is put together from several.
fn collect(doc: &Value, schema: &Value, depth: usize, out: &mut Vec<(String, Value, bool)>) {
    let schema = target(doc, schema);
    if depth == 0 {
        return;
    }
    for part in ["allOf", "oneOf", "anyOf"] {
        for part in schema[part].as_array().into_iter().flatten() {
            collect(doc, part, depth - 1, out);
        }
    }
    let needed = schema["required"].as_array();
    for (name, about) in schema["properties"].as_object().into_iter().flatten() {
        let is_needed = needed.is_some_and(|all| all.iter().any(|one| one == name));
        if !out.iter().any(|(known, _, _)| known == name) {
            out.push((name.clone(), about.clone(), is_needed));
        }
    }
}

/// A schema without references, because clients only get this part.
fn resolved(doc: &Value, schema: &Value, depth: usize) -> Value {
    if depth == 0 {
        return json!({});
    }
    if schema["$ref"].is_string() {
        let mut full = resolved(doc, target(doc, schema), depth - 1);
        // What is said at the place itself counts more.
        if let (Some(text), Some(full)) = (schema.get("description"), full.as_object_mut()) {
            full.insert("description".into(), text.clone());
        }
        return full;
    }
    match schema {
        Value::Object(fields) => {
            let fields = fields.iter().map(|(name, value)| {
                let value: Value = match name.as_str() {
                    // Names of fields, not words of the schema.
                    "properties" => {
                        let own = value.as_object().into_iter().flatten();
                        let own = own
                            .map(|(name, value)| (name.clone(), resolved(doc, value, depth - 1)));
                        Map::from_iter(own).into()
                    }
                    "items" | "additionalProperties" => resolved(doc, value, depth - 1),
                    "oneOf" | "anyOf" | "allOf" | "prefixItems" => {
                        let all = value.as_array().into_iter().flatten();
                        all.map(|value| resolved(doc, value, depth)).collect()
                    }
                    _ => value.clone(),
                };
                (name.clone(), value)
            });
            Map::from_iter(fields).into()
        }
        value => value.clone(),
    }
}

/// PostHog's name for the product that a tool belongs to, for `?features=`.
fn group(tool: &Tool) -> &'static str {
    let (object, name) = (tool.scope.split(':').next().unwrap_or_default(), tool.name);
    match object {
        _ if name.starts_with("query-llm") || name.starts_with("get-llm") => "llm_analytics",
        _ if name.starts_with("query-web") || name.starts_with("web-") => "web_analytics",
        _ if name == "execute-sql" || name == "query-run" => "sql",
        _ if name == "read-data-schema" => "data_schema",
        _ if name.starts_with("scheduled-changes") => "flags",
        "query" => "insights",
        "insight" => "product_analytics",
        "feature_flag" => "flags",
        "experiment" => "experiments",
        "dashboard" | "dashboard_template" => "dashboards",
        "event_definition" | "property_definition" => "events",
        "session_recording" | "session_recording_playlist" => "replay",
        "llm_prompt" => "llm_analytics",
        "hog_function" => "hog_functions",
        "batch_export" => "batch_exports",
        "insight_variable" => "data_warehouse",
        "early_access_feature" => "early_access_features",
        "error_tracking" => "error_tracking",
        "activity_log" | "organization" | "organization_member" => "platform_features",
        "action" => "actions",
        "alert" => "alerts",
        "annotation" => "annotations",
        "cohort" => "cohorts",
        "group" => "groups",
        "logs" => "logs",
        "person" => "persons",
        "subscription" => "subscriptions",
        "survey" => "surveys",
        "tracing" => "tracing",
        "comment" => "comments",
        _ => "core",
    }
}

/// What the address of the server says about the connection. It is part of each message, so
/// nothing has to be remembered.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Choice {
    pub project: Option<String>,
    pub only_reads: bool,
    /// One tool for everything.
    pub only_exec: bool,
    /// `exec` as two tools, of which one only reads.
    pub split: bool,
    everything: bool,
    groups: Vec<String>,
    tools: Vec<String>,
    without: Vec<String>,
}

fn list(text: &str) -> Vec<String> {
    let parts = text.split(',').map(str::trim);
    let parts = parts.filter(|part| !part.is_empty());
    parts.map(str::to_owned).collect()
}

impl Choice {
    pub fn new(uri: &Uri, headers: &HeaderMap) -> Self {
        let given = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(uri);
        let given = given.map(|given| given.0).unwrap_or_default();
        let value = |names: &[&str]| {
            let mut all = given.iter();
            let found = all.find(|(name, _)| names.contains(&name.as_str()));
            let found = found.map(|(_, value)| value.as_str());
            let mut headers = names.iter().filter_map(|name| headers.get(*name));
            let header = || headers.next().and_then(|value| value.to_str().ok());
            found.or_else(header).map(str::trim).unwrap_or_default()
        };
        let is_on = |names: &[&str]| ["true", "1", "yes"].contains(&value(names));
        // Who writes it wants it, so only a clear no is a no: `?readonly`, `?readOnly=True` and
        // a header next to the address count too.
        let only_reads = {
            let names = ["readonly", "read_only", "x-posthog-read-only"];
            let is_no = |value: &str| {
                let value = value.trim().to_ascii_lowercase();
                ["false", "0", "no", "off"].contains(&value.as_str())
            };
            let is_name = |name: &str| names.iter().any(|one| name.eq_ignore_ascii_case(one));
            let mut in_address = given.iter();
            let mut in_headers = names.iter().flat_map(|name| headers.get_all(*name));
            in_address.any(|(name, value)| is_name(name) && !is_no(value))
                || in_headers.any(|value| !value.to_str().is_ok_and(is_no))
        };
        let tools = list(value(&["tools"]));
        let groups = list(value(&["features"]));
        let project = value(&["project_id", "x-posthog-project-id"]);
        Self {
            project: (!project.is_empty()).then(|| project.to_owned()),
            only_reads,
            only_exec: ["exec", "cli"].contains(&value(&["mode"])),
            split: is_on(&["split_writes"]),
            everything: tools.iter().any(|name| name == "all"),
            groups: groups.iter().map(|name| name.replace('-', "_")).collect(),
            tools,
            without: list(value(&["exclude_tools"])),
        }
    }

    /// Whether the connection can use a tool at all, also with `exec`.
    pub fn allows(&self, listed: &Listed) -> bool {
        let name = listed.tool.name;
        (!self.only_reads || listed.tool.only_reads()) && !self.without.iter().any(|no| no == name)
    }

    /// Whether the client gets it in its list.
    pub fn lists(&self, listed: &Listed) -> bool {
        let name = listed.tool.name;
        let is_named = self.tools.iter().any(|one| one == name);
        let is_in = self.groups.iter().any(|group| group == listed.group);
        let is_usual = match self.groups.is_empty() && self.tools.is_empty() {
            true => USUAL.contains(&name),
            // Without it nobody finds out what `project_id` is.
            false => name == "projects-get",
        };
        self.allows(listed) && !self.only_exec && (self.everything || is_named || is_in || is_usual)
    }

    /// Whoever has all tools needs none to find them.
    pub fn has_exec(&self) -> bool {
        !self.everything && !self.without.iter().any(|no| no == "exec")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn doc() -> Value {
        json!({
            "paths": {
                "/api/projects/{team_id}/surveys/{id}": {"patch": {
                    "parameters": [
                        {"name": "team_id", "in": "path", "schema": {"type": "integer"}},
                        {"name": "id", "in": "path", "schema": {"type": "string"}},
                    ],
                    "requestBody": {"content": {"application/json": {"schema":
                        {"$ref": "#/components/schemas/Change"}}}},
                }},
                "/api/projects/{team_id}/surveys": {"get": {"parameters": [
                    {"name": "status", "in": "query", "description": "Which", "schema": {"type": "string"}},
                ]}},
            },
            "components": {"schemas": {
                "Change": {"type": "object", "required": ["name"], "properties": {
                    "name": {"type": "string"},
                    "part": {"$ref": "#/components/schemas/Part", "description": "One"},
                }},
                "Part": {"type": "object", "description": "Any", "properties": {
                    "inner": {"$ref": "#/components/schemas/Part"}}},
            }},
        })
    }

    #[test]
    fn arguments_come_from_our_api() {
        let catalogue = Catalogue::new(&doc());
        let update = catalogue.find("survey-update").unwrap().schema();
        assert_eq!(update["properties"]["id"]["type"], "string", "{update}");
        assert_eq!(update["required"], json!(["id", "name"]));
        assert_eq!(update["additionalProperties"], false);
        let part = &update["properties"]["part"];
        assert_eq!(part["description"], "One");
        assert_eq!(part["properties"]["inner"]["description"], "Any");
        // It refers to itself, and ends somewhere.
        assert!(!update.to_string().contains("$ref"), "{update}");
        let all = catalogue.find("surveys-get-all").unwrap().schema();
        assert_eq!(all["properties"]["status"]["description"], "Which");
        assert_eq!(all["properties"]["project_id"]["type"], "integer");
        // Deleting a survey is the same request, but takes only its id.
        let delete = catalogue.find("survey-delete").unwrap().schema();
        let names: Vec<_> = delete["properties"].as_object().unwrap().keys().collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    #[test]
    fn names_are_there_once_and_usual() {
        let catalogue = Catalogue::new(&Value::Null);
        let names: Vec<_> = catalogue.all().map(|listed| listed.tool.name).collect();
        for pair in names.windows(2) {
            assert!(pair[0] < pair[1], "{pair:?}");
        }
        for name in USUAL {
            assert!(catalogue.find(name).is_some(), "{name}");
        }
        for listed in catalogue.all() {
            let name = listed.tool.name;
            let is_plain = |letter: char| letter.is_ascii_alphanumeric() || "-_".contains(letter);
            assert!(name.len() <= 64 && name.chars().all(is_plain), "{name}");
            // Everything that is filled into the address has an argument.
            for part in listed
                .tool
                .path
                .split('/')
                .filter(|part| part.starts_with('{'))
            {
                let part = part.trim_matches(['{', '}']);
                let known = listed.arguments.iter().any(|one| one.sent == part);
                let is_found =
                    matches!(listed.tool.does, Does::Flag | Does::Event | Does::Property);
                assert!(known || listed.takes_all || is_found, "{name}: {part}");
            }
        }
    }

    #[test]
    fn choices() {
        let catalogue = Catalogue::new(&Value::Null);
        let count = |query: &str| {
            let uri = format!("/mcp?{query}").parse().unwrap();
            let choice = Choice::new(&uri, &HeaderMap::new());
            let all = catalogue.all().filter(|one| choice.lists(one));
            (all.map(|one| one.tool.name).collect::<Vec<_>>(), choice)
        };
        let (usual, choice) = count("");
        assert_eq!(usual.len(), USUAL.len());
        assert!(choice.has_exec() && !choice.only_reads);
        let (all, choice) = count("tools=all");
        assert_eq!(all.len(), catalogue.all().count());
        assert!(!choice.has_exec());
        let (surveys, _) = count("features=surveys,early-access-features");
        assert!(surveys.contains(&"survey-launch") && surveys.contains(&"projects-get"));
        assert!(surveys.contains(&"early-access-feature-list"));
        assert!(!surveys.contains(&"insights-list"));
        let (reads, choice) = count("features=surveys&readonly=true&project_id=7");
        assert!(reads.contains(&"surveys-get-all") && !reads.contains(&"survey-launch"));
        assert_eq!(choice.project.as_deref(), Some("7"));
        let (named, _) = count("tools=survey-get,cohorts-list&exclude_tools=cohorts-list");
        assert_eq!(named, ["projects-get", "survey-get"]);
        let (none, choice) = count("mode=exec&split_writes=1");
        assert!(none.is_empty() && choice.has_exec() && choice.split);
        let headers = HeaderMap::from_iter([
            (
                "x-posthog-project-id".parse().unwrap(),
                "3".parse().unwrap(),
            ),
            (
                "x-posthog-read-only".parse().unwrap(),
                "true".parse().unwrap(),
            ),
        ]);
        let choice = Choice::new(&"/mcp".parse().unwrap(), &headers);
        assert_eq!(
            (choice.project.as_deref(), choice.only_reads),
            (Some("3"), true)
        );
    }

    #[test]
    fn only_a_clear_no_lets_it_write() {
        let only_reads = |uri: &str, header: Option<&str>| {
            let mut headers = HeaderMap::new();
            if let Some(value) = header {
                headers.insert("x-posthog-read-only", value.parse().unwrap());
            }
            Choice::new(&uri.parse().unwrap(), &headers).only_reads
        };
        for uri in [
            "/mcp?readonly",
            "/mcp?readonly=",
            "/mcp?readonly=True",
            "/mcp?readOnly=true",
            "/mcp?read_only=on",
            "/mcp?readonly=false&readonly=true",
        ] {
            assert!(only_reads(uri, None), "{uri}");
        }
        assert!(only_reads("/mcp?readonly=false", Some("true")));
        assert!(only_reads("/mcp", Some("TRUE")));
        assert!(!only_reads("/mcp", None));
        assert!(!only_reads("/mcp?readonly=false", Some("0")));
    }
}
