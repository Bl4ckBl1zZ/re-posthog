//! The tools. Names and arguments are PostHog's where it has the same tool, since that is
//! what assistants and their users know.

use axum::http::Method;
use serde_json::{Value, json};

pub(super) struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// A key without it does not see the tool. Our API checks it again.
    pub scope: &'static str,
    pub method: Method,
    /// `{…}` is filled in from the arguments. The others go into the query, or the body.
    pub path: &'static str,
    pub fields: Fields,
    pub does: Does,
}

/// Name, JSON type, description. A `*` at the end of the name: required. `a>b`: our API
/// calls it `b`.
type Fields = &'static [(&'static str, &'static str, &'static str)];

/// What happens to the arguments.
pub(super) enum Does {
    Nothing,
    /// This is sent too: a name and JSON.
    Adds(&'static str, &'static str),
    /// They are a query of this kind, with all fields that it has.
    Asks(&'static str),
    Sql,
    /// The body is the argument `data`. `{id}` is that of the event with the name `eventName`.
    Event,
    /// The same for `propertyName`.
    Property,
    /// `{id}` is that of the flag with this `key`.
    Flag,
    Costs,
    /// PostHog's defaults for a list of issues.
    Errors,
    Schema,
}

const fn tool(
    name: &'static str,
    scope: &'static str,
    method: Method,
    path: &'static str,
    description: &'static str,
    fields: Fields,
) -> Tool {
    Tool {
        name,
        description,
        scope,
        method,
        path,
        fields,
        does: Does::Nothing,
    }
}

const fn query(
    name: &'static str,
    kind: &'static str,
    description: &'static str,
    fields: Fields,
) -> Tool {
    let mut tool = tool(name, "query:read", POST, QUERY, description, fields);
    tool.does = Does::Asks(kind);
    tool
}

impl Tool {
    const fn does(mut self, does: Does) -> Self {
        self.does = does;
        self
    }

    const fn deletes(self) -> Self {
        self.does(Does::Adds("deleted", "true"))
    }

    /// Whether the answer can have text that anybody sent: names of events, errors, prompts.
    pub fn has_foreign_text(&self) -> bool {
        let object = self.scope.split(':').next().unwrap_or_default();
        [
            "query",
            "insight",
            "dashboard",
            "event_definition",
            "property_definition",
            "error_tracking",
            "person",
            "session_recording",
        ]
        .contains(&object)
    }

    pub fn has_project(&self) -> bool {
        self.path.contains("{project_id}")
    }

    /// The name for the assistant, the one for our API, and whether it must be there.
    pub fn names(&self) -> impl Iterator<Item = (&'static str, &'static str, bool)> {
        self.fields.iter().map(|(name, _, _)| {
            let bare = name.trim_end_matches('*');
            let (given, sent) = bare.split_once('>').unwrap_or((bare, bare));
            (given, sent, bare != *name)
        })
    }

    pub fn describe(&self) -> Value {
        let mut properties = serde_json::Map::new();
        if self.has_project() {
            let text = "From projects-get. Can be left out if the key sees one project only";
            let about = json!({"type": "integer", "description": text});
            properties.insert("project_id".into(), about);
        }
        for ((name, _, _), (_, kind, text)) in self.names().zip(self.fields) {
            let mut about = json!({"type": kind, "description": text});
            if *kind == "array" {
                about["items"] = json!({});
            }
            if *kind == "any" {
                about = json!({"description": text});
            }
            properties.insert(name.into(), about);
        }
        let required = self.names().filter(|name| name.2).map(|name| name.0);
        let only_reads = self.scope.ends_with(":read");
        // The others overwrite, merge or remove something.
        let adds = ["create", "duplicate", "create-tile", "create-feature-flag"];
        let adds = adds.iter().any(|end| self.name.ends_with(end))
            && !["merge-create", "split-create"]
                .iter()
                .any(|end| self.name.ends_with(end));
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": {
                "type": "object", "properties": properties,
                "required": required.collect::<Vec<_>>(),
                "additionalProperties": matches!(self.does, Does::Asks(_)),
            },
            "annotations": {
                "readOnlyHint": only_reads,
                "destructiveHint": !only_reads && !adds,
                "openWorldHint": false,
            },
        })
    }
}

const GET: Method = Method::GET;
const POST: Method = Method::POST;
const PATCH: Method = Method::PATCH;
const QUERY: &str = "/api/environments/{project_id}/query/";

type Field = (&'static str, &'static str, &'static str);
const LIMIT: Field = ("limit", "integer", "Most rows");
const OFFSET: Field = ("offset", "integer", "Rows to skip");
const SEARCH: Field = ("search", "string", "Part of the name");
const ID: Field = ("id*", "integer", "Id");
const TAGS: Field = ("tags", "array", "List of texts. Replaces the old ones");
const FLAG: Field = ("id*", "integer", "Id of the flag, not its key");
const ISSUE: Field = ("id*", "string", "Id of the issue");
const PROMPT: Field = ("prompt_name*", "string", "Name");
const SERIES: Field = (
    "series*",
    "array",
    "[{\"kind\":\"EventsNode\",\"event\":\"$pageview\",\"math\":\"dau\"}], or ActionsNode with an id. math: total, dau, weekly_active, unique_session, or sum, avg, p90 and others with math_property",
);
const DATES: Field = (
    "dateRange",
    "object",
    "{\"date_from\":\"-7d\",\"date_to\":null}",
);
const PROPERTIES: Field = (
    "properties",
    "array",
    "Filters: [{\"key\":\"$browser\",\"value\":[\"Chrome\"],\"operator\":\"exact\",\"type\":\"event\"}]. type: event, person, session, group, cohort, hogql",
);
const TEST: Field = (
    "filterTestAccounts",
    "boolean",
    "Leaves out internal and test users",
);
const INTERVAL: Field = ("interval", "string", "hour, day, week or month");
const BREAKDOWN: Field = (
    "breakdownFilter",
    "object",
    "{\"breakdowns\":[{\"property\":\"$browser\",\"type\":\"event\"}]}",
);
const COMPARE: Field = (
    "compareFilter",
    "object",
    "{\"compare\":true} for the period before",
);
const SOURCE: Field = (
    "source*",
    "object",
    "The whole query of the insight, with its kind",
);
const DAY: Field = ("day", "any", "The date of the data point, or its number");
const DETAIL: Field = (
    "detail",
    "string",
    "summary leaves out prompts, answers and the like. full if left out",
);

pub(super) static TOOLS: &[Tool] = &[
    tool(
        "projects-get",
        "project:read",
        GET,
        "/api/projects/",
        "Projects that the API key can see. Their id is the project_id of the other tools.",
        &[],
    ),
    tool(
        "project-get",
        "project:read",
        GET,
        "/api/environments/{project_id}/",
        "Settings of a project: time zone, token and others.",
        &[],
    ),
    // Queries
    tool(
        "execute-sql",
        "query:read",
        POST,
        QUERY,
        "Runs a query in HogQL: ClickHouse SQL over the tables events, persons, groups, sessions and cohort_people, with properties as properties.$browser or person.properties.email. Always filter events by timestamp, and limit rows.",
        &[
            ("query*", "string", "HogQL text"),
            (
                "filters",
                "object",
                "For {filters} in the text: dateRange, properties, filterTestAccounts",
            ),
        ],
    )
    .does(Does::Sql),
    tool(
        "query-run",
        "query:read",
        POST,
        QUERY,
        "Runs a query node of any kind, such as the query of a saved insight.",
        &[("query*", "object", "Query node with its kind")],
    ),
    tool(
        "read-data-schema",
        "event_definition:read",
        GET,
        "/api/projects/{project_id}/",
        "What data there is: names of events, properties and their values. Look here before you write a query.",
        &[(
            "query*",
            "object",
            "{\"kind\":\"events\"}, or kind event_properties with event_name; entity_properties with entity (person or a group type); action_properties with action_id; event_property_values with event_name and property_name; entity_property_values with entity and property_name; actions",
        )],
    )
    .does(Does::Schema),
    query(
        "query-trends",
        "TrendsQuery",
        "Counts of events over time.",
        &[
            SERIES,
            DATES,
            INTERVAL,
            PROPERTIES,
            BREAKDOWN,
            COMPARE,
            TEST,
            (
                "trendsFilter",
                "object",
                "{\"display\":\"ActionsLineGraph\",\"formula\":\"A/B\"}",
            ),
        ],
    ),
    query(
        "query-funnel",
        "FunnelsQuery",
        "How many go from one step to the next.",
        &[
            SERIES,
            DATES,
            PROPERTIES,
            BREAKDOWN,
            TEST,
            (
                "funnelsFilter",
                "object",
                "{\"funnelWindowInterval\":14,\"funnelWindowIntervalUnit\":\"day\",\"funnelOrderType\":\"ordered\"}",
            ),
        ],
    ),
    query(
        "query-retention",
        "RetentionQuery",
        "How many come back.",
        &[
            (
                "retentionFilter*",
                "object",
                "{\"period\":\"Week\",\"totalIntervals\":8,\"targetEntity\":{\"id\":\"$pageview\",\"type\":\"events\"},\"returningEntity\":{…}}",
            ),
            DATES,
            PROPERTIES,
            TEST,
        ],
    ),
    query(
        "query-stickiness",
        "StickinessQuery",
        "On how many days people do something.",
        &[SERIES, DATES, INTERVAL, PROPERTIES, COMPARE, TEST],
    ),
    query(
        "query-lifecycle",
        "LifecycleQuery",
        "New, returning, resurrecting and dormant people.",
        &[SERIES, DATES, INTERVAL, PROPERTIES, TEST],
    ),
    query(
        "query-paths",
        "PathsQuery",
        "Which way people go.",
        &[
            (
                "pathsFilter*",
                "object",
                "{\"includeEventTypes\":[\"$pageview\"],\"stepLimit\":5,\"startPoint\":\"/\"}",
            ),
            DATES,
            PROPERTIES,
            TEST,
        ],
    ),
    query(
        "query-trends-actors",
        "InsightActorsQuery",
        "The people behind a data point of a trend.",
        &[
            SOURCE,
            DAY,
            ("series", "integer", "Number of the series, from 0"),
            ("breakdown", "any", "Value of the breakdown"),
        ],
    ),
    query(
        "query-lifecycle-actors",
        "InsightActorsQuery",
        "The people behind a data point of a lifecycle.",
        &[
            SOURCE,
            DAY,
            (
                "status",
                "string",
                "new, returning, resurrecting or dormant",
            ),
        ],
    ),
    query(
        "query-paths-actors",
        "InsightActorsQuery",
        "The people who went a way.",
        &[SOURCE],
    ),
    query(
        "query-retention-actors",
        "InsightActorsQuery",
        "The people of a group of a retention, and when they came back.",
        &[
            SOURCE,
            (
                "interval",
                "integer",
                "Number of the row in the table, from 0",
            ),
        ],
    ),
    query(
        "query-stickiness-actors",
        "InsightActorsQuery",
        "The people behind a data point of a stickiness.",
        &[
            SOURCE,
            DAY,
            ("series", "integer", "Number of the series, from 0"),
        ],
    ),
    query(
        "query-funnel-actors",
        "FunnelsActorsQuery",
        "The people who reached a step of a funnel, or left before it.",
        &[
            SOURCE,
            (
                "funnelStep*",
                "integer",
                "2: reached the second step. -2: left before it",
            ),
            (
                "funnelStepBreakdown",
                "any",
                "Value of the breakdown",
            ),
        ],
    ),
    query(
        "query-web-overview",
        "WebOverviewQuery",
        "Visitors, page views, sessions, their length and the bounce rate.",
        &[
            DATES,
            ("properties*", "array", "Filters, or an empty list"),
            COMPARE,
            TEST,
        ],
    ),
    query(
        "query-web-stats",
        "WebStatsTableQuery",
        "Visitors and views by page, source, browser, country and others.",
        &[
            (
                "breakdownBy*",
                "string",
                "Page, InitialPage, ExitPage, InitialReferringDomain, InitialChannelType, InitialUTMSource, Browser, OS, DeviceType, Country, City, Language and others",
            ),
            ("properties*", "array", "Filters, or an empty list"),
            DATES,
            COMPARE,
            TEST,
            LIMIT,
        ],
    ),
    // Insights and dashboards
    tool(
        "insights-list",
        "insight:read",
        GET,
        "/api/projects/{project_id}/insights/",
        "Saved insights (charts).",
        &[
            SEARCH,
            ("insight", "string", "TRENDS, FUNNELS, RETENTION, PATHS, STICKINESS, LIFECYCLE or SQL"),
            ("saved", "boolean", "Without those that nobody named"),
            ("favorited", "boolean", "Only those with a star"),
            ("tags", "string", "JSON list of texts"),
            ("order", "string", "Such as -last_modified_at"),
            LIMIT,
            OFFSET,
        ],
    ),
    tool(
        "insight-get",
        "insight:read",
        GET,
        "/api/projects/{project_id}/insights/{id}/",
        "One saved insight with its query and its last results.",
        &[
            ("id*", "string", "Id or short id"),
            ("refresh", "string", "blocking for new results"),
        ],
    ),
    tool(
        "insight-query",
        "insight:read",
        GET,
        "/api/projects/{project_id}/insights/{insightId}/",
        "Runs a saved insight and gives its results.",
        &[
            ("insightId*", "string", "Id or short id"),
            (
                "filters_override",
                "object",
                "For this time only: date_from, date_to, properties",
            ),
            (
                "variables_override",
                "object",
                "For this time only: {\"<id>\":{\"code_name\":…,\"variableId\":…,\"value\":…}}",
            ),
        ],
    )
    .does(Does::Adds("refresh", "\"blocking\"")),
    tool(
        "insight-create",
        "insight:write",
        POST,
        "/api/projects/{project_id}/insights/",
        "Saves an insight. Try its query first.",
        &[
            ("name*", "string", "Title"),
            ("description", "string", "What it shows"),
            (
                "query*",
                "object",
                "{\"kind\":\"InsightVizNode\",\"source\":<query node>}",
            ),
            ("dashboards", "array", "Ids of dashboards to put it on"),
            ("favorited", "boolean", "With a star"),
            TAGS,
        ],
    ),
    tool(
        "insight-update",
        "insight:write",
        PATCH,
        "/api/projects/{project_id}/insights/{id}/",
        "Changes a saved insight.",
        &[
            ("id*", "string", "Id or short id"),
            ("name", "string", "Title"),
            ("description", "string", "What it shows"),
            ("query", "object", "Replaces the old one"),
            ("dashboards", "array", "Ids of all dashboards it is on"),
            ("favorited", "boolean", "With a star"),
            TAGS,
        ],
    ),
    tool(
        "insight-delete",
        "insight:write",
        PATCH,
        "/api/projects/{project_id}/insights/{id}/",
        "Deletes a saved insight. It can be restored in the web app.",
        &[("id*", "string", "Id or short id")],
    )
    .deletes(),
    tool(
        "dashboards-get-all",
        "dashboard:read",
        GET,
        "/api/projects/{project_id}/dashboards/",
        "Dashboards, without their insights.",
        &[
            SEARCH,
            ("pinned", "boolean", "Only pinned ones"),
            LIMIT,
            OFFSET,
        ],
    ),
    tool(
        "dashboard-get",
        "dashboard:read",
        GET,
        "/api/projects/{project_id}/dashboards/{id}/",
        "One dashboard with its insights and their last results.",
        &[
            ID,
            ("refresh", "string", "blocking for new results"),
            ("basic", "boolean", "Leaves the results out"),
            (
                "filters_override",
                "object",
                "For this time only: date_from, date_to, properties",
            ),
            ("variables_override", "object", "For this time only"),
        ],
    ),
    tool(
        "dashboard-insights-run",
        "dashboard:read",
        GET,
        "/api/projects/{project_id}/dashboards/{id}/",
        "Runs all insights of a dashboard and gives their results.",
        &[
            ID,
            (
                "filters_override",
                "object",
                "For this time only: date_from, date_to, properties",
            ),
            ("variables_override", "object", "For this time only"),
        ],
    )
    .does(Does::Adds("refresh", "\"blocking\"")),
    tool(
        "dashboard-create",
        "dashboard:write",
        POST,
        "/api/projects/{project_id}/dashboards/",
        "Adds an empty dashboard. Put insights on it with insight-create or insight-update.",
        &[
            ("name*", "string", "Title"),
            ("description", "string", "What it is for"),
            ("pinned", "boolean", "Shown first"),
            TAGS,
        ],
    ),
    tool(
        "dashboard-update",
        "dashboard:write",
        PATCH,
        "/api/projects/{project_id}/dashboards/{id}/",
        "Changes a dashboard.",
        &[
            ID,
            ("name", "string", "Title"),
            ("description", "string", "What it is for"),
            ("pinned", "boolean", "Shown first"),
            TAGS,
            ("filters", "object", "Filters for all its insights"),
        ],
    ),
    tool(
        "dashboard-delete",
        "dashboard:write",
        PATCH,
        "/api/projects/{project_id}/dashboards/{id}/",
        "Deletes a dashboard. Its insights stay, and it can be restored in the web app.",
        &[ID],
    )
    .deletes(),
    tool(
        "dashboard-create-tile",
        "dashboard:write",
        POST,
        "/api/projects/{project_id}/dashboards/{id}/create_text_tile/",
        "Puts a text on a dashboard. For an insight use insight-update.",
        &[
            ID,
            ("body*", "string", "Markdown"),
            (
                "layouts",
                "object",
                "{\"sm\":{\"x\":0,\"y\":0,\"w\":6,\"h\":5}}, 12 columns",
            ),
        ],
    ),
    tool(
        "dashboard-update-text-tile",
        "dashboard:write",
        POST,
        "/api/projects/{project_id}/dashboards/{id}/update_text_tile/",
        "Changes a text on a dashboard.",
        &[
            ID,
            ("tile_id*", "integer", "Id of the tile, from dashboard-get"),
            ("body", "string", "Markdown"),
            ("layouts", "object", "As in dashboard-create-tile"),
        ],
    ),
    tool(
        "dashboard-delete-tile",
        "dashboard:write",
        POST,
        "/api/projects/{project_id}/dashboards/{id}/delete_tile/",
        "Takes a tile off a dashboard. Its insight stays.",
        &[
            ID,
            ("tile_id*", "integer", "Id of the tile, from dashboard-get"),
        ],
    ),
    tool(
        "dashboard-reorder-tiles",
        "dashboard:write",
        POST,
        "/api/projects/{project_id}/dashboards/{id}/reorder_tiles/",
        "Puts the tiles of a dashboard in an order.",
        &[
            ID,
            ("tile_order*", "array", "Ids of the tiles"),
            (
                "layout",
                "string",
                "preserve, two_column, three_column or full_width",
            ),
        ],
    ),
    // Feature flags
    tool(
        "feature-flag-get-all",
        "feature_flag:read",
        GET,
        "/api/projects/{project_id}/feature_flags/",
        "Feature flags.",
        &[
            ("search", "string", "Part of the key or name"),
            ("active", "string", "true, false or STALE"),
            ("archived", "boolean", "Archived ones"),
            LIMIT,
            OFFSET,
        ],
    ),
    tool(
        "feature-flag-get-definition",
        "feature_flag:read",
        GET,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "One feature flag with its conditions.",
        &[FLAG],
    ),
    tool(
        "feature-flag-get-definition-by-key",
        "feature_flag:read",
        GET,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "One feature flag with its conditions, by the key that programs use. found is false if there is none.",
        &[("key*", "string", "Exactly the key")],
    )
    .does(Does::Flag),
    tool(
        "create-feature-flag",
        "feature_flag:write",
        POST,
        "/api/projects/{project_id}/feature_flags/",
        "Adds a feature flag.",
        &[
            ("key*", "string", "What programs ask for"),
            ("name", "string", "Description"),
            ("active", "boolean", "Whether it is on"),
            (
                "filters*",
                "object",
                "{\"groups\":[{\"properties\":[],\"rollout_percentage\":100}]}",
            ),
            TAGS,
        ],
    ),
    tool(
        "update-feature-flag",
        "feature_flag:write",
        PATCH,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "Changes a feature flag. This changes what users see at once.",
        &[
            FLAG,
            ("key", "string", "What programs ask for"),
            ("name", "string", "Description"),
            ("active", "boolean", "Whether it is on"),
            (
                "filters",
                "object",
                "All conditions. They replace the old ones",
            ),
            TAGS,
        ],
    ),
    tool(
        "delete-feature-flag",
        "feature_flag:write",
        PATCH,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "Deletes a feature flag. Programs get no value for it any more.",
        &[FLAG],
    )
    .deletes(),
    tool(
        "feature-flag-enable",
        "feature_flag:write",
        PATCH,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "Switches a feature flag on.",
        &[FLAG],
    )
    .does(Does::Adds("active", "true")),
    tool(
        "feature-flag-disable",
        "feature_flag:write",
        PATCH,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "Switches a feature flag off.",
        &[FLAG],
    )
    .does(Does::Adds("active", "false")),
    tool(
        "feature-flag-archive",
        "feature_flag:write",
        PATCH,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "Archives a feature flag that is off.",
        &[FLAG],
    )
    .does(Does::Adds("archived", "true")),
    tool(
        "feature-flag-unarchive",
        "feature_flag:write",
        PATCH,
        "/api/projects/{project_id}/feature_flags/{id}/",
        "Takes a feature flag out of the archive. It stays off.",
        &[FLAG],
    )
    .does(Does::Adds("archived", "false")),
    tool(
        "feature-flags-test-evaluation-create",
        "feature_flag:read",
        POST,
        "/api/projects/{project_id}/feature_flags/{id}/test_evaluation/",
        "What a person gets for a feature flag, and why.",
        &[
            FLAG,
            ("distinct_id", "string", "Of the person"),
            ("person_id", "string", "Uuid, instead of distinct_id"),
            ("groups", "object", "{\"company\":\"acme\"}"),
        ],
    ),
    // Definitions
    tool(
        "event-definitions-list",
        "event_definition:read",
        GET,
        "/api/projects/{project_id}/event_definitions/",
        "Names of events that were seen, with descriptions.",
        &[SEARCH, LIMIT, OFFSET],
    ),
    tool(
        "event-definition-get",
        "event_definition:read",
        GET,
        "/api/projects/{project_id}/event_definitions/{id}/",
        "What is known about an event: description, tags, when it was last seen.",
        &[("eventName*", "string", "Exactly the name")],
    )
    .does(Does::Event),
    tool(
        "event-definition-update",
        "event_definition:write",
        PATCH,
        "/api/projects/{project_id}/event_definitions/{id}/",
        "Describes an event.",
        &[
            ("eventName*", "string", "Exactly the name"),
            (
                "data*",
                "object",
                "description, tags (replace the old ones), verified, hidden",
            ),
        ],
    )
    .does(Does::Event),
    tool(
        "properties-list",
        "property_definition:read",
        GET,
        "/api/projects/{project_id}/property_definitions/",
        "Names and types of properties.",
        &[
            ("type", "string", "event, person or group"),
            SEARCH,
            LIMIT,
            OFFSET,
        ],
    ),
    tool(
        "property-definition-update",
        "property_definition:write",
        PATCH,
        "/api/projects/{project_id}/property_definitions/{id}/",
        "Describes a property.",
        &[
            ("propertyName*", "string", "Exactly the name"),
            ("type", "string", "event, person or group. event if left out"),
            ("groupTypeIndex", "integer", "Which type of group"),
            (
                "data*",
                "object",
                "description, tags (replace the old ones), verified, hidden, property_type (DateTime, String, Numeric or Boolean)",
            ),
        ],
    )
    .does(Does::Property),
    tool(
        "actions-get-all",
        "action:read",
        GET,
        "/api/projects/{project_id}/actions/",
        "Actions: names for groups of events.",
        &[SEARCH, LIMIT, OFFSET],
    ),
    tool(
        "action-get",
        "action:read",
        GET,
        "/api/projects/{project_id}/actions/{id}/",
        "One action with its steps.",
        &[ID],
    ),
    tool(
        "action-create",
        "action:write",
        POST,
        "/api/projects/{project_id}/actions/",
        "Adds an action.",
        &[
            ("name*", "string", "Title"),
            ("description", "string", "What it means"),
            (
                "steps*",
                "array",
                "[{\"event\":\"$pageview\",\"url\":\"/buy\",\"url_matching\":\"contains\"}]. One of them is enough",
            ),
            TAGS,
        ],
    ),
    tool(
        "action-update",
        "action:write",
        PATCH,
        "/api/projects/{project_id}/actions/{id}/",
        "Changes an action. All insights with it change too.",
        &[
            ID,
            ("name", "string", "Title"),
            ("description", "string", "What it means"),
            ("steps", "array", "Replace the old ones"),
            TAGS,
        ],
    ),
    tool(
        "action-delete",
        "action:write",
        PATCH,
        "/api/projects/{project_id}/actions/{id}/",
        "Deletes an action.",
        &[ID],
    )
    .deletes(),
    tool(
        "annotations-list",
        "annotation:read",
        GET,
        "/api/projects/{project_id}/annotations/",
        "Notes on charts, such as releases.",
        &[SEARCH, LIMIT, OFFSET],
    ),
    tool(
        "annotation-retrieve",
        "annotation:read",
        GET,
        "/api/projects/{project_id}/annotations/{id}/",
        "One note.",
        &[ID],
    ),
    tool(
        "annotation-create",
        "annotation:write",
        POST,
        "/api/projects/{project_id}/annotations/",
        "Adds a note at a time to charts.",
        &[
            ("content*", "string", "The text"),
            ("date_marker*", "string", "ISO 8601"),
            (
                "scope",
                "string",
                "project, organization, dashboard or dashboard_item (an insight)",
            ),
            ("dashboard_item", "integer", "Id of the insight"),
            ("dashboard_id", "integer", "Id of the dashboard"),
            ("emoji", "string", "Shown on the chart"),
        ],
    ),
    tool(
        "annotations-partial-update",
        "annotation:write",
        PATCH,
        "/api/projects/{project_id}/annotations/{id}/",
        "Changes a note.",
        &[
            ID,
            ("content", "string", "The text"),
            ("date_marker", "string", "ISO 8601"),
            ("scope", "string", "As in annotation-create"),
            ("emoji", "string", "Shown on the chart"),
        ],
    ),
    tool(
        "annotation-delete",
        "annotation:write",
        PATCH,
        "/api/projects/{project_id}/annotations/{id}/",
        "Deletes a note.",
        &[ID],
    )
    .deletes(),
    // Errors
    tool(
        "query-error-tracking-issues-list",
        "error_tracking:read",
        POST,
        "/api/projects/{project_id}/error_tracking/issues/query/",
        "Issues of error tracking, with how often they happen.",
        &[
            (
                "searchQuery>search",
                "string",
                "Part of the name or description",
            ),
            (
                "status",
                "string",
                "active, resolved, suppressed or all. active if left out",
            ),
            (
                "orderBy>order_by",
                "string",
                "occurrences (if left out), last_seen, first_seen, users or sessions",
            ),
            (
                "orderDirection>direction",
                "string",
                "ASC or DESC (if left out)",
            ),
            (
                "dateRange>date_range",
                "object",
                "{\"date_from\":\"-7d\"}",
            ),
            (
                "filterGroup>filters",
                "array",
                "Filters of the events, as properties in query-trends",
            ),
            (
                "filterTestAccounts>filter_test_accounts",
                "boolean",
                "Leaves out internal and test users. true if left out",
            ),
            (
                "assignee",
                "object",
                "{\"type\":\"user\",\"id\":1}",
            ),
            ("limit", "integer", "Most rows. 10 if left out"),
            OFFSET,
        ],
    )
    .does(Does::Errors),
    tool(
        "query-error-tracking-issue",
        "error_tracking:read",
        GET,
        "/api/projects/{project_id}/error_tracking/issues/{issueId}/",
        "One issue of error tracking with its fingerprints.",
        &[("issueId*", "string", "Id of the issue")],
    ),
    tool(
        "query-error-tracking-issue-events",
        "error_tracking:read",
        POST,
        "/api/projects/{project_id}/error_tracking/issues/{issueId}/events/",
        "Events of an issue with their stack traces, the newest first.",
        &[
            ("issueId*", "string", "Id of the issue"),
            (
                "dateRange>date_range",
                "object",
                "{\"date_from\":\"-7d\"}",
            ),
            (
                "filterGroup>filters",
                "array",
                "Filters of the events, as properties in query-trends",
            ),
            (
                "filterTestAccounts>filter_test_accounts",
                "boolean",
                "Leaves out internal and test users",
            ),
            LIMIT,
            OFFSET,
        ],
    ),
    tool(
        "error-tracking-issues-partial-update",
        "error_tracking:write",
        PATCH,
        "/api/projects/{project_id}/error_tracking/issues/{id}/",
        "Changes the status or the name of an issue.",
        &[
            ISSUE,
            ("status", "string", "active, resolved or suppressed"),
            ("name", "string", "Title"),
            ("description", "string", "More about it"),
        ],
    ),
    tool(
        "error-tracking-issues-assign-partial-update",
        "error_tracking:write",
        PATCH,
        "/api/projects/{project_id}/error_tracking/issues/{id}/assign/",
        "Gives an issue to a person of the team.",
        &[
            ISSUE,
            (
                "assignee",
                "object",
                "{\"type\":\"user\",\"id\":1}. Nobody if left out",
            ),
        ],
    ),
    tool(
        "error-tracking-issues-merge-create",
        "error_tracking:write",
        POST,
        "/api/projects/{project_id}/error_tracking/issues/{id}/merge/",
        "Puts other issues into this one.",
        &[ISSUE, ("ids*", "array", "Ids of the others")],
    ),
    tool(
        "error-tracking-issues-split-create",
        "error_tracking:write",
        POST,
        "/api/projects/{project_id}/error_tracking/issues/{id}/split/",
        "Makes issues of their own from fingerprints of this one.",
        &[
            ISSUE,
            (
                "fingerprints*",
                "array",
                "Texts, from query-error-tracking-issue",
            ),
        ],
    ),
    // People
    tool(
        "persons-list",
        "person:read",
        GET,
        "/api/projects/{project_id}/persons/",
        "People, newest first.",
        &[
            (
                "search",
                "string",
                "A whole distinct id, or part of the e-mail address or name",
            ),
            ("distinct_id", "string", "Exactly this one"),
            ("email", "string", "Exactly this address"),
            LIMIT,
        ],
    ),
    tool(
        "persons-retrieve",
        "person:read",
        GET,
        "/api/projects/{project_id}/persons/{id}/",
        "One person with all properties and distinct ids.",
        &[("id*", "string", "Uuid or number of the person")],
    ),
    tool(
        "persons-property-set",
        "person:write",
        POST,
        "/api/projects/{project_id}/persons/{id}/update_property/",
        "Sets a property of a person.",
        &[
            ("id*", "string", "Uuid or number of the person"),
            ("key", "string", "Name of the property"),
            ("value", "any", "Its value"),
            ("properties", "object", "Several at once, instead"),
        ],
    ),
    tool(
        "persons-property-delete",
        "person:write",
        POST,
        "/api/projects/{project_id}/persons/{id}/delete_property/",
        "Removes a property of a person.",
        &[
            ("id*", "string", "Uuid or number of the person"),
            ("unset>$unset*", "string", "Name of the property"),
        ],
    ),
    tool(
        "cohorts-list",
        "cohort:read",
        GET,
        "/api/projects/{project_id}/cohorts/",
        "Cohorts: groups of people.",
        &[SEARCH, LIMIT, OFFSET],
    ),
    tool(
        "cohorts-retrieve",
        "cohort:read",
        GET,
        "/api/projects/{project_id}/cohorts/{id}/",
        "One cohort with its conditions and size.",
        &[ID],
    ),
    tool(
        "cohorts-create",
        "cohort:write",
        POST,
        "/api/projects/{project_id}/cohorts/",
        "Adds a cohort.",
        &[
            ("name*", "string", "Title"),
            ("description", "string", "Who is in it"),
            (
                "filters",
                "object",
                "{\"properties\":{\"type\":\"OR\",\"values\":[{\"type\":\"AND\",\"values\":[{\"key\":\"plan\",\"type\":\"person\",\"value\":[\"pro\"],\"operator\":\"exact\"}]}]}}",
            ),
            ("is_static", "boolean", "A fixed list"),
        ],
    ),
    tool(
        "cohorts-partial-update",
        "cohort:write",
        PATCH,
        "/api/projects/{project_id}/cohorts/{id}/",
        "Changes a cohort. This changes flags and insights that use it.",
        &[
            ID,
            ("name", "string", "Title"),
            ("description", "string", "Who is in it"),
            ("filters", "object", "Replace the old ones"),
        ],
    ),
    // Recordings
    tool(
        "query-session-recordings-list",
        "session_recording:read",
        GET,
        "/api/projects/{project_id}/session_recordings/",
        "Recordings of sessions.",
        &[
            ("date_from", "string", "Such as -7d. -3d if left out"),
            ("date_to", "string", "As date_from"),
            ("person_uuid>person_id", "string", "Only of this person"),
            ("session_ids", "array", "Only these"),
            (
                "order",
                "string",
                "start_time, duration, active_seconds, click_count, console_error_count and others",
            ),
            ("order_direction>direction", "string", "ASC or DESC"),
            LIMIT,
            ("after", "string", "next of the page before"),
        ],
    ),
    tool(
        "session-recording-get",
        "session_recording:read",
        GET,
        "/api/projects/{project_id}/session_recordings/{id}/",
        "One recording: when, who, how long and what happened, without the pictures.",
        &[("id*", "string", "Id of the session")],
    ),
    // AI
    tool(
        "get-llm-total-costs-for-project",
        "query:read",
        GET,
        "/api/projects/{project_id}/ai/overview/",
        "Cost, tokens, latency and errors of calls to AI models: in all, per day, model, user and tool.",
        &[
            ("days", "integer", "How many. 6 if left out"),
            ("model", "string", "Only this model"),
            ("user", "string", "Only this distinct id"),
        ],
    )
    .does(Does::Costs),
    query(
        "query-llm-traces-list",
        "TracesQuery",
        "Traces of AI calls, newest first.",
        &[
            DATES,
            PROPERTIES,
            ("personId", "string", "Only of this person"),
            TEST,
            ("randomOrder", "boolean", "A sample"),
            LIMIT,
            OFFSET,
            DETAIL,
        ],
    ),
    query(
        "query-llm-trace",
        "TraceQuery",
        "One trace with all its events.",
        &[("traceId*", "string", "Id of the trace"), DATES, DETAIL],
    ),
    tool(
        "query-llm-event",
        "query:read",
        GET,
        "/api/projects/{project_id}/ai/events/{id}/",
        "One AI event with its whole prompt and answer.",
        &[("id*", "string", "Uuid of the event, from query-llm-trace")],
    ),
    tool(
        "llma-prompt-list",
        "llm_prompt:read",
        GET,
        "/api/projects/{project_id}/llm_prompts/",
        "Prompts that programs fetch, in their newest version.",
        &[
            ("search", "string", "Part of the name or the text"),
            ("label", "string", "Only those with it, in that version"),
            ("content", "string", "full, preview or none for the texts"),
            LIMIT,
            OFFSET,
        ],
    ),
    tool(
        "llma-prompt-get",
        "llm_prompt:read",
        GET,
        "/api/projects/{project_id}/llm_prompts/name/{prompt_name}/",
        "One prompt.",
        &[
            PROMPT,
            ("version", "integer", "The newest if left out"),
            (
                "label",
                "string",
                "Such as production, instead of a version",
            ),
            (
                "resolve",
                "boolean",
                "false: leaves references to other prompts as they are",
            ),
        ],
    ),
    tool(
        "llma-prompt-create",
        "llm_prompt:write",
        POST,
        "/api/projects/{project_id}/llm_prompts/",
        "Adds a prompt.",
        &[
            ("name*", "string", "Letters, digits, - and _"),
            ("prompt*", "any", "The text"),
            ("config", "object", "Model, temperature and the like"),
            ("version_description", "string", "Note about the version"),
        ],
    ),
    tool(
        "llma-prompt-update",
        "llm_prompt:write",
        PATCH,
        "/api/projects/{project_id}/llm_prompts/name/{prompt_name}/",
        "Publishes a new version of a prompt. Programs that fetch the newest one get it at once.",
        &[
            PROMPT,
            (
                "base_version*",
                "integer",
                "The newest version, which you have read",
            ),
            ("prompt", "any", "The whole new text"),
            (
                "edits",
                "array",
                "[{\"old\":\"text that is there once\",\"new\":\"text\"}], instead of prompt",
            ),
            ("config", "object", "Replaces the old one"),
            ("version_description", "string", "What has changed"),
        ],
    ),
    tool(
        "llma-prompt-duplicate",
        "llm_prompt:write",
        POST,
        "/api/projects/{project_id}/llm_prompts/name/{prompt_name}/duplicate/",
        "Copies the newest version of a prompt.",
        &[PROMPT, ("new_name*", "string", "Name of the copy")],
    ),
    tool(
        "llma-prompt-label-set",
        "llm_prompt:write",
        Method::PUT,
        "/api/projects/{project_id}/llm_prompts/name/{prompt_name}/labels/{label_name}/",
        "Puts a label such as production on a version. Programs that fetch by label get this version.",
        &[
            PROMPT,
            ("label_name*", "string", "Lower case"),
            ("version*", "integer", "Version"),
        ],
    ),
    tool(
        "llma-prompt-label-delete",
        "llm_prompt:write",
        Method::DELETE,
        "/api/projects/{project_id}/llm_prompts/name/{prompt_name}/labels/{label_name}/",
        "Removes a label. Programs that fetch by it get nothing any more.",
        &[PROMPT, ("label_name*", "string", "Lower case")],
    ),
];
