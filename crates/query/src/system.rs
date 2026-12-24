//! The tables of PostHog with what people have made: `system.insights`, `system.feature_flags`
//! and so on, and `system.information_schema` with the names of all tables and columns.
//!
//! They are in Postgres and not in ClickHouse. So their rows are read first, for this project
//! and only if the caller may see such things, and the text of the query gets them as one
//! value instead of the name. What is deleted is left out. A request to ClickHouse has little
//! room, so only columns that the query names are read, and it fails if that is still too much.

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use axum::http::HeaderMap;
use serde_json::Value;

use crate::hogql::lexer::{Token, tokenize};
use crate::hogql::schema::TABLES as OWN;
use crate::hogql::types::Type;

/// Base64 of all rows of all tables of one query.
const MAX_ROOM: usize = 52_000;
const MAX_ROWS: i64 = 2000;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Int,
    Float,
    Text,
    Bool,
    Time,
}
use Kind::{Bool, Float, Int, Text, Time};

struct Table {
    name: &'static str,
    /// What the caller must be allowed to read.
    object: &'static str,
    /// Each with where it is in Postgres.
    columns: &'static [(&'static str, Kind, &'static str)],
    /// `$1` is the environment and `$2` its project.
    from: &'static str,
    /// The first rows, so that the order is the same each time.
    order: &'static str,
}

const TABLES: [Table; 25] = [
    Table {
        name: "insights",
        object: "insight",
        columns: &[
            ("id", Int, "id"),
            ("short_id", Text, "short_id"),
            ("team_id", Int, "team_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("filters", Text, "imported_filters::text"),
            ("query", Text, "query::text"),
            ("deleted", Bool, "false"),
            ("saved", Bool, "saved"),
            ("favorited", Bool, "favorited"),
            ("created_at", Time, "created_at"),
            ("created_by_id", Int, "created_by"),
            ("last_modified_at", Time, "last_modified_at"),
            ("last_modified_by_id", Int, "last_modified_by"),
            ("updated_at", Time, "updated_at"),
        ],
        from: "insights WHERE team_id = $1 AND deleted_at IS NULL",
        order: "last_modified_at DESC, id",
    },
    Table {
        name: "dashboards",
        object: "dashboard",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "team_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("pinned", Bool, "pinned"),
            ("filters", Text, "filters::text"),
            ("variables", Text, "variables::text"),
            ("deleted", Bool, "false"),
            ("created_at", Time, "created_at"),
            ("created_by_id", Int, "created_by"),
            ("last_accessed_at", Time, "last_accessed_at"),
        ],
        from: "dashboards WHERE team_id = $1 AND deleted_at IS NULL",
        order: "created_at DESC, id",
    },
    Table {
        name: "dashboard_tiles",
        object: "dashboard",
        columns: &[
            ("id", Int, "t.id"),
            ("team_id", Int, "t.team_id"),
            ("dashboard_id", Int, "t.dashboard_id"),
            ("insight_id", Int, "t.insight_id"),
            ("text", Text, "t.text_body"),
            ("color", Text, "t.color"),
            ("deleted", Bool, "false"),
        ],
        from: "dashboard_tiles t JOIN dashboards d ON d.id = t.dashboard_id
             WHERE t.team_id = $1 AND d.team_id = $1 AND d.deleted_at IS NULL",
        order: "t.id",
    },
    Table {
        name: "feature_flags",
        object: "feature_flag",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "team_id"),
            ("key", Text, "key"),
            ("name", Text, "name"),
            // Our API does not show encrypted payloads either, not even sealed.
            (
                "filters",
                Text,
                "(CASE WHEN has_encrypted_payloads THEN filters - 'payloads' ELSE filters END)::text",
            ),
            (
                "rollout_percentage",
                Int,
                "(filters->'groups'->0->>'rollout_percentage')::numeric::bigint",
            ),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
            ("updated_at", Time, "updated_at"),
            ("deleted", Bool, "false"),
            ("archived", Bool, "archived_at IS NOT NULL"),
            ("active", Bool, "active"),
        ],
        from: "feature_flags WHERE team_id = $1 AND deleted_at IS NULL",
        order: "created_at DESC, id",
    },
    Table {
        name: "experiments",
        object: "experiment",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "team_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("type", Text, "type"),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
            ("updated_at", Time, "updated_at"),
            ("parameters", Text, "parameters::text"),
            ("start_date", Time, "start_date"),
            ("end_date", Time, "end_date"),
            ("archived", Bool, "archived"),
            ("feature_flag_id", Int, "feature_flag_id"),
            (
                "status",
                Text,
                "CASE WHEN end_date IS NOT NULL THEN 'stopped' WHEN start_date IS NOT NULL
                     THEN 'running' ELSE 'draft' END",
            ),
            ("conclusion", Text, "conclusion"),
            ("conclusion_comment", Text, "conclusion_comment"),
            ("metrics", Text, "metrics::text"),
            ("metrics_secondary", Text, "metrics_secondary::text"),
            ("exposure_criteria", Text, "exposure_criteria::text"),
            ("stats_config", Text, "stats_config::text"),
            ("deleted", Bool, "false"),
        ],
        from: "experiments WHERE team_id = $1 AND deleted_at IS NULL",
        order: "created_at DESC, id",
    },
    Table {
        name: "experiment_saved_metrics",
        object: "experiment",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "team_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("query", Text, "query::text"),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
            ("updated_at", Time, "updated_at"),
        ],
        from: "experiment_saved_metrics WHERE team_id = $1",
        order: "created_at DESC, id",
    },
    Table {
        name: "surveys",
        object: "survey",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "team_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("type", Text, "type"),
            ("questions", Text, "questions::text"),
            ("appearance", Text, "appearance::text"),
            ("start_date", Time, "start_date"),
            ("end_date", Time, "end_date"),
            ("archived", Bool, "archived"),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
        ],
        from: "surveys WHERE team_id = $1",
        order: "created_at DESC, id",
    },
    Table {
        name: "cohorts",
        object: "cohort",
        columns: &[
            ("id", Int, "c.id"),
            ("team_id", Int, "$1::bigint"),
            ("name", Text, "c.name"),
            ("description", Text, "c.description"),
            ("deleted", Bool, "false"),
            ("filters", Text, "c.filters::text"),
            ("query", Text, "c.query::text"),
            ("created_by_id", Int, "c.created_by"),
            ("created_at", Time, "c.created_at"),
            ("last_calculation", Time, "k.calculated_at"),
            ("version", Int, "k.version"),
            ("count", Int, "k.member_count"),
            ("is_static", Bool, "c.is_static"),
        ],
        from: "cohorts c LEFT JOIN cohort_calculations k ON k.cohort_id = c.id AND k.team_id = $1
             WHERE c.project_id = $2 AND c.deleted_at IS NULL",
        order: "c.created_at DESC, c.id",
    },
    Table {
        name: "cohort_calculation_history",
        object: "cohort",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "team_id"),
            ("cohort_id", Int, "cohort_id"),
            ("count", Int, "member_count"),
            (
                "started_at",
                Time,
                "finished_at - make_interval(secs => duration_ms / 1000.0)",
            ),
            ("finished_at", Time, "finished_at"),
            ("error_code", Text, "error"),
        ],
        from: "cohort_history WHERE team_id = $1",
        order: "id DESC",
    },
    Table {
        name: "actions",
        object: "action",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "$1::bigint"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("deleted", Bool, "false"),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
            ("updated_at", Time, "updated_at"),
            ("steps_json", Text, "steps::text"),
        ],
        from: "actions WHERE project_id = $2 AND deleted_at IS NULL",
        order: "created_at DESC, id",
    },
    Table {
        name: "annotations",
        object: "annotation",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "$1::bigint"),
            ("content", Text, "content"),
            ("date_marker", Time, "date_marker"),
            ("dashboard_id", Int, "dashboard_id"),
            ("insight_id", Int, "insight_id"),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
            ("updated_at", Time, "updated_at"),
            ("deleted", Bool, "false"),
        ],
        // Without a project they are for the whole organisation.
        from: "annotations WHERE project_id = $2 OR (project_id IS NULL
             AND organization_id = (SELECT organization_id FROM projects WHERE id = $2))",
        order: "date_marker DESC, id",
    },
    Table {
        name: "event_definitions",
        object: "event_definition",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "$1::bigint"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("verified", Bool, "verified"),
            ("hidden", Bool, "hidden"),
            ("created_at", Time, "first_seen_at"),
            ("last_seen_at", Time, "last_seen_at"),
            ("tags", Text, "to_jsonb(tags)::text"),
        ],
        from: "event_definitions WHERE project_id = $2",
        order: "last_seen_at DESC NULLS LAST, name",
    },
    Table {
        name: "property_definitions",
        object: "property_definition",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "$1::bigint"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("type", Int, "type"),
            ("group_type_index", Int, "group_type_index"),
            ("property_type", Text, "property_type"),
            (
                "is_numerical",
                Bool,
                "coalesce(property_type = 'Numeric', false)",
            ),
            ("tags", Text, "to_jsonb(tags)::text"),
        ],
        from: "property_definitions WHERE project_id = $2",
        order: "type, name, id",
    },
    Table {
        name: "teams",
        object: "project",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "id"),
            ("name", Text, "name"),
            ("timezone", Text, "timezone"),
            ("test_account_filters", Text, "test_account_filters::text"),
            ("created_at", Time, "created_at"),
        ],
        from: "teams WHERE id = $1",
        order: "id",
    },
    Table {
        name: "insight_variables",
        object: "insight_variable",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "$1::bigint"),
            ("name", Text, "name"),
            ("type", Text, "type"),
            ("code_name", Text, "code_name"),
            ("values", Text, "options::text"),
            ("default_value", Text, "default_value::text"),
        ],
        from: "query_variables WHERE project_id = $2",
        order: "name, id",
    },
    Table {
        name: "group_type_mappings",
        object: "group",
        columns: &[
            ("id", Int, "type_index"),
            ("team_id", Int, "$1::bigint"),
            ("group_type_index", Int, "type_index"),
            ("group_type", Text, "group_type"),
            ("name_singular", Text, "name_singular"),
            ("name_plural", Text, "name_plural"),
        ],
        from: "group_types WHERE project_id = $2",
        order: "type_index",
    },
    Table {
        name: "early_access_features",
        object: "early_access_feature",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "team_id"),
            ("feature_flag_id", Int, "flag_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("stage", Text, "stage"),
            ("documentation_url", Text, "documentation_url"),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
        ],
        from: "early_access_features WHERE team_id = $1",
        order: "created_at DESC, id",
    },
    Table {
        name: "error_tracking_issues",
        object: "error_tracking",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "team_id"),
            ("created_at", Time, "created_at"),
            ("first_seen", Time, "first_seen"),
            ("status", Text, "status"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("assignee_id", Int, "assignee_id"),
        ],
        from: "error_issues WHERE team_id = $1",
        order: "created_at DESC, id",
    },
    Table {
        name: "error_tracking_issue_fingerprints",
        object: "error_tracking",
        columns: &[
            ("team_id", Int, "team_id"),
            ("issue_id", Text, "issue_id"),
            ("fingerprint", Text, "fingerprint"),
            ("first_seen", Time, "first_seen"),
        ],
        from: "error_fingerprints WHERE team_id = $1",
        order: "first_seen DESC, fingerprint",
    },
    Table {
        name: "session_recording_playlists",
        object: "session_recording_playlist",
        columns: &[
            ("id", Int, "id"),
            ("short_id", Text, "short_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("team_id", Int, "team_id"),
            ("deleted", Bool, "false"),
            ("filters", Text, "filters::text"),
            ("created_at", Time, "created_at"),
            ("created_by_id", Int, "created_by"),
        ],
        from: "recording_playlists WHERE team_id = $1 AND deleted_at IS NULL",
        order: "created_at DESC, id",
    },
    Table {
        // Never the inputs: they can have secrets.
        name: "hog_functions",
        object: "hog_function",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "team_id"),
            ("name", Text, "name"),
            ("description", Text, "description"),
            ("type", Text, "'destination'"),
            ("enabled", Bool, "enabled"),
            ("deleted", Bool, "false"),
            ("template_id", Text, "template_id"),
            ("filters", Text, "filters::text"),
            ("created_at", Time, "created_at"),
            ("updated_at", Time, "updated_at"),
        ],
        from: "destinations WHERE team_id = $1 AND deleted_at IS NULL",
        order: "created_at DESC, id",
    },
    Table {
        name: "batch_exports",
        object: "batch_export",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "team_id"),
            ("name", Text, "name"),
            ("model", Text, "'events'"),
            ("interval", Text, "interval"),
            ("paused", Bool, "NOT enabled"),
            ("deleted", Bool, "false"),
            ("created_at", Time, "created_at"),
            ("last_updated_at", Time, "updated_at"),
        ],
        from: "batch_exports WHERE team_id = $1 AND deleted_at IS NULL",
        order: "created_at DESC, id",
    },
    Table {
        name: "alerts",
        object: "alert",
        columns: &[
            ("id", Text, "id"),
            ("team_id", Int, "team_id"),
            ("insight_id", Int, "insight_id"),
            ("name", Text, "name"),
            ("enabled", Bool, "enabled"),
            ("state", Text, "state"),
            ("calculation_interval", Text, "calculation_interval"),
            ("condition", Text, "condition::text"),
            ("last_checked_at", Time, "last_checked_at"),
            ("last_notified_at", Time, "last_notified_at"),
            ("created_by_id", Int, "created_by"),
            ("created_at", Time, "created_at"),
        ],
        from: "alerts WHERE team_id = $1",
        order: "created_at DESC, id",
    },
    Table {
        name: "alert_checks",
        object: "alert",
        columns: &[
            ("id", Text, "k.id"),
            ("alert_id", Text, "k.alert_id"),
            ("created_at", Time, "k.created_at"),
            ("calculated_value", Float, "k.calculated_value"),
            ("state", Text, "k.state"),
        ],
        from: "alert_checks k JOIN alerts a ON a.id = k.alert_id WHERE a.team_id = $1
             AND k.created_at > now() - interval '30 days'",
        order: "k.created_at DESC, k.id",
    },
    Table {
        name: "activity_logs",
        object: "activity_log",
        columns: &[
            ("id", Int, "id"),
            ("team_id", Int, "team_id"),
            ("user_id", Int, "user_id"),
            ("activity", Text, "action"),
            ("item_id", Text, "item_id"),
            ("scope", Text, "scope"),
            ("detail", Text, "detail::text"),
            ("created_at", Time, "created_at"),
        ],
        // More would hardly fit.
        from: "activity_log WHERE team_id = $1 AND created_at > now() - interval '30 days'",
        order: "id DESC",
    },
];

const TABLE_NAMES: &str = "information_schema.tables";
const COLUMN_NAMES: &str = "information_schema.columns";

/// A name in the text of the query, with where it stands.
struct Use {
    name: String,
    start: usize,
    end: usize,
    /// After `FROM` or `JOIN`, and not in front of a column.
    is_source: bool,
    has_alias: bool,
}

/// Puts the rows of such tables into a query that names some.
pub(crate) async fn fill(
    context: &Context,
    headers: &HeaderMap,
    access: &TeamAccess,
    query: &mut Value,
) -> Result<(), ApiError> {
    let mut node = query;
    for _ in 0..5 {
        if node["kind"] == "HogQLQuery" || !node["source"].is_object() {
            break;
        }
        node = &mut node["source"];
    }
    if node["kind"] != "HogQLQuery" {
        return Ok(());
    }
    let Some(text) = node["query"].as_str().filter(|text| has_system(text)) else {
        return Ok(());
    };
    let text = text.to_owned();
    let Some(uses) = uses(&text) else {
        // Something else is wrong with it, which the compiler explains.
        return Ok(());
    };
    let wanted = Wanted::of(&text);
    let mut made: Vec<(String, Columns, String)> = Vec::new();
    let mut room = 0;
    for one in &uses {
        if !one.is_source || made.iter().any(|(name, ..)| *name == one.name) {
            continue;
        }
        let (columns, rows) = match one.name.as_str() {
            TABLE_NAMES => (
                names(&["table_name", "about"]),
                encode(context, table_names()).await?,
            ),
            COLUMN_NAMES => {
                let columns = names(&["table_name", "column_name", "data_type"]);
                (columns, encode(context, column_names()).await?)
            }
            name => {
                let Some(table) = TABLES.iter().find(|table| table.name == name) else {
                    continue;
                };
                read(context, headers, access, table, &wanted).await?
            }
        };
        room += rows.len();
        if room > MAX_ROOM {
            return Err(too_much(&one.name));
        }
        made.push((one.name.clone(), columns, rows));
    }
    if made.is_empty() {
        return Ok(());
    }
    let source = |name: &str| {
        let (name, columns, _) = made.iter().find(|(made, ..)| made == name)?;
        Some(source_of(&placeholder(name), columns))
    };
    node["query"] = rewrite(&text, &uses, source).into();
    if !node["values"].is_object() {
        node["values"] = serde_json::json!({});
    }
    for (name, _, rows) in &made {
        node["values"][placeholder(name)] = rows.as_str().into();
    }
    Ok(())
}

fn too_much(name: &str) -> ApiError {
    let detail = format!(
        "There is too much in system.{name} for one query. Name only the columns that you need \
         instead of *, without long ones such as query and filters, or use the tool or the \
         address that lists these things."
    );
    ApiError::invalid("query", detail)
}

type Columns = Vec<(&'static str, Kind)>;

fn names(names: &[&'static str]) -> Columns {
    names.iter().map(|name| (*name, Text)).collect()
}

/// The name of the value with the rows, which cannot have a `.`.
fn placeholder(name: &str) -> String {
    format!("system_{}", name.replace('.', "_"))
}

fn has_system(text: &str) -> bool {
    text.to_ascii_lowercase().contains("system")
}

/// The word that a token is, if it can be a name.
fn word(token: &Token) -> Option<&str> {
    match token {
        Token::Word(word) | Token::Quoted(word) => Some(word),
        _ => None,
    }
}

/// `None` if the text cannot be read.
fn uses(text: &str) -> Option<Vec<Use>> {
    let tokens = tokenize(text).ok()?;
    let at = |place: usize| tokens.get(place).map(|one| &one.token);
    let is_dot = |place: usize| at(place) == Some(&Token::Symbol("."));
    let mut found = Vec::new();
    for start in 0..tokens.len() {
        // `a.system.b` is a property of something.
        let is_first = start == 0 || !is_dot(start - 1);
        let is_system =
            matches!(at(start), Some(Token::Word(word)) if word.eq_ignore_ascii_case("system"));
        if !is_system || !is_first || !is_dot(start + 1) {
            continue;
        }
        let mut last = start + 2;
        let Some(mut name) = at(last).and_then(word).map(str::to_ascii_lowercase) else {
            continue;
        };
        if name == "information_schema" && is_dot(last + 1) {
            let Some(more) = at(last + 2).and_then(word) else {
                continue;
            };
            name = format!("{name}.{}", more.to_ascii_lowercase());
            last += 2;
        }
        let before = start.checked_sub(1).and_then(at);
        let is_after = matches!(before, Some(Token::Word(word))
            if ["from", "join"].iter().any(|one| word.eq_ignore_ascii_case(one)));
        let is_source = is_after && !is_dot(last + 1) && at(last + 1) != Some(&Token::Symbol("("));
        let has_alias = match at(last + 1) {
            Some(Token::Quoted(_)) => true,
            Some(Token::Word(word)) => !goes_on(word),
            _ => false,
        };
        let (from, to) = (tokens.get(start)?.span, tokens.get(last)?.span);
        found.push(Use {
            name,
            start: from.start,
            end: to.end,
            is_source,
            has_alias,
        });
    }
    Some(found)
}

/// Words that can come after a table and are no other name for it.
fn goes_on(word: &str) -> bool {
    const WORDS: [&str; 26] = [
        "any",
        "anti",
        "array",
        "asof",
        "cross",
        "except",
        "final",
        "full",
        "global",
        "group",
        "having",
        "inner",
        "intersect",
        "join",
        "left",
        "limit",
        "offset",
        "on",
        "order",
        "prewhere",
        "qualify",
        "right",
        "sample",
        "semi",
        "union",
        "using",
    ];
    let word = word.to_ascii_lowercase();
    WORDS.contains(&word.as_str())
        || ["where", "window", "settings", "format"].contains(&word.as_str())
}

/// Which columns a query can mean.
struct Wanted {
    words: Vec<String>,
    /// It has a `*` that is not one of `count(*)` or between two numbers.
    all: bool,
}

impl Wanted {
    fn of(text: &str) -> Self {
        let tokens = tokenize(text).unwrap_or_default();
        let words = tokens.iter().filter_map(|one| word(&one.token));
        let all = tokens.windows(2).any(|pair| {
            let begins = match &pair[0].token {
                Token::Word(word) => {
                    word.eq_ignore_ascii_case("select") || word.eq_ignore_ascii_case("distinct")
                }
                Token::Symbol(symbol) => [",", "."].contains(symbol),
                _ => false,
            };
            begins && pair[1].token == Token::Symbol("*")
        });
        Self {
            words: words.map(str::to_owned).collect(),
            all,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.all || self.words.iter().any(|word| word == name)
    }
}

/// The columns that are needed, and the rows as Base64 of a list of lists.
async fn read(
    context: &Context,
    headers: &HeaderMap,
    access: &TeamAccess,
    table: &Table,
    wanted: &Wanted,
) -> Result<(Columns, String), ApiError> {
    let scope = Scope::read(table.object);
    let allowed = context.auth.team(headers, access.team.id, scope).await;
    allowed.map_err(|error| match error {
        ApiError::Forbidden => {
            let (name, object) = (table.name, table.object);
            let detail = format!("system.{name} needs a key with the scope {object}:read.");
            ApiError::invalid("query", detail)
        }
        error => error,
    })?;
    let mut columns: Vec<_> = table
        .columns
        .iter()
        .filter(|one| wanted.has(one.0))
        .collect();
    if columns.is_empty() {
        // For `count()`, or for the message about a column that is not there.
        columns.extend(table.columns.first());
    }
    let list = columns.iter().map(|(_, _, sql)| *sql);
    let list = list.collect::<Vec<_>>().join(", ");
    let rows = format!(
        "FROM (SELECT json_build_array({list}) AS r, $1::bigint AS team, $2::bigint AS project
             FROM {} ORDER BY {} LIMIT {}) rows",
        table.from,
        table.order,
        MAX_ROWS + 1
    );
    // First only how much it is. 2,000 large queries in one value would take all the memory
    // that Postgres and this server have, to be refused afterwards.
    let size = format!("SELECT count(*), coalesce(sum(octet_length(r::text)), 0)::bigint {rows}");
    // Both are only made of the constants above.
    let size = sqlx::query_as(sqlx::AssertSqlSafe(size));
    let (count, bytes): (i64, i64) = size
        .bind(access.team.id.0)
        .bind(access.team.project_id.0)
        .fetch_one(&context.postgres)
        .await?;
    if count > MAX_ROWS || bytes > MAX_ROOM as i64 {
        return Err(too_much(table.name));
    }
    let query = format!("SELECT {ENCODED} {rows}");
    let query = sqlx::query_scalar(sqlx::AssertSqlSafe(query));
    let rows: String = query
        .bind(access.team.id.0)
        .bind(access.team.project_id.0)
        .fetch_one(&context.postgres)
        .await?;
    let columns = columns.into_iter().map(|(name, kind, _)| (*name, *kind));
    Ok((columns.collect(), rows))
}

/// Base64 needs less room in an address than JSON, whose quotes take three letters each.
const ENCODED: &str = "translate(encode(convert_to(coalesce(json_agg(r)::text, '[]'), 'UTF8'), \
     'base64'), E'\\n', '')";

async fn encode(context: &Context, rows: Vec<Vec<String>>) -> Result<String, ApiError> {
    let query = "SELECT translate(encode(convert_to($1, 'UTF8'), 'base64'), E'\\n', '')";
    let rows = serde_json::to_string(&rows).map_err(ApiError::internal)?;
    let rows = sqlx::query_scalar(query).bind(rows);
    Ok(rows.fetch_one(&context.postgres).await?)
}

/// What stands in the query instead of the table.
fn source_of(placeholder: &str, columns: &Columns) -> String {
    let columns = columns.iter().enumerate().map(|(place, (name, kind))| {
        let place = place + 1;
        let value = match kind {
            Int => format!("JSONExtract(r, {place}, 'Nullable(Int64)')"),
            Float => format!("JSONExtract(r, {place}, 'Nullable(Float64)')"),
            Bool => format!("JSONExtract(r, {place}, 'Nullable(Bool)')"),
            Text => format!("JSONExtract(r, {place}, 'Nullable(String)')"),
            Time => {
                format!("parseDateTimeBestEffortOrNull(JSONExtract(r, {place}, 'String'))")
            }
        };
        format!("{value} AS `{name}`")
    });
    format!(
        "(SELECT {} FROM (SELECT arrayJoin(JSONExtractArrayRaw(base64Decode({{{placeholder}}}))) AS r))",
        columns.collect::<Vec<_>>().join(", ")
    )
}

/// `source`: what to write for a table, if there is such a one.
fn rewrite(text: &str, uses: &[Use], source: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for one in uses {
        let Some(made) = source(&one.name) else {
            continue;
        };
        // PostHog calls it so if the query does not say how.
        let short = one.name.rsplit('.').next().unwrap_or(&one.name);
        out.push_str(&text[done..one.start]);
        match (one.is_source, one.has_alias) {
            (true, true) => out.push_str(&made),
            (true, false) => out.push_str(&format!("{made} AS {short}")),
            (false, _) => out.push_str(short),
        }
        done = one.end;
    }
    out.push_str(&text[done..]);
    out
}

/// Those of the compiler, and the ones above.
fn table_names() -> Vec<Vec<String>> {
    let own = OWN.iter();
    let own = own.map(|(name, _, about)| vec![(*name).to_owned(), (*about).to_owned()]);
    let made = TABLES.iter().map(|table| {
        let about = format!("Made in this project: {}", table.name.replace('_', " "));
        vec![format!("system.{}", table.name), about]
    });
    own.chain(made).collect()
}

fn column_names() -> Vec<Vec<String>> {
    let own = OWN.iter().flat_map(|(name, view, _)| {
        let columns = view.columns().iter();
        columns.map(|column| {
            let kind = Type::new(column.base).name();
            vec![(*name).to_owned(), column.name.to_owned(), kind.to_owned()]
        })
    });
    let made = TABLES.iter().flat_map(|table| {
        let columns = table.columns.iter();
        columns.map(|(name, kind, _)| {
            let kind = match kind {
                Int => "Integer",
                Float => "Float",
                Text => "String",
                Bool => "Boolean",
                Time => "DateTime",
            };
            let table = format!("system.{}", table.name);
            vec![table, (*name).to_owned(), kind.to_owned()]
        })
    });
    own.chain(made).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(text: &str) -> String {
        let uses = uses(text).unwrap_or_default();
        let known = |name: &str| name == "insights" || name.starts_with("information_schema.");
        rewrite(text, &uses, |name| known(name).then(|| "(X)".to_owned()))
    }

    #[test]
    fn finds_the_tables() {
        for (text, expected) in [
            (
                "SELECT id FROM system.insights",
                "SELECT id FROM (X) AS insights",
            ),
            (
                "SELECT system.insights.id FROM system.insights WHERE id > 1",
                "SELECT insights.id FROM (X) AS insights WHERE id > 1",
            ),
            (
                "SELECT i.id FROM events e LEFT JOIN System.Insights AS i ON 1",
                "SELECT i.id FROM events e LEFT JOIN (X) AS i ON 1",
            ),
            ("SELECT 1 FROM system.insights i", "SELECT 1 FROM (X) i"),
            (
                "SELECT 1 FROM (SELECT * FROM system.insights) LIMIT 1",
                "SELECT 1 FROM (SELECT * FROM (X) AS insights) LIMIT 1",
            ),
            (
                "SELECT table_name FROM system.information_schema.tables ORDER BY 1",
                "SELECT table_name FROM (X) AS tables ORDER BY 1",
            ),
        ] {
            assert_eq!(written(text), expected);
        }
        // The compiler says that there is no such table. ClickHouse's own are never reached.
        for same in [
            "SELECT * FROM system.tables",
            "SELECT * FROM `system.insights`",
            "SELECT 'FROM system.insights'",
            "SELECT properties.system.insights FROM events",
            "SELECT 1 -- FROM system.insights",
            "SELECT * FROM system.insights(1)",
        ] {
            let uses = uses(same).unwrap_or_default();
            assert!(
                uses.iter()
                    .all(|one| !one.is_source || one.name != "insights"),
                "{same}"
            );
        }
    }

    #[test]
    fn reads_only_columns_that_are_named() {
        let wanted = Wanted::of("SELECT name, count(*) FROM system.insights WHERE 2 * id > 5");
        assert!(wanted.has("name") && wanted.has("id") && !wanted.has("query"));
        for all in [
            "SELECT * FROM x",
            "SELECT 1, * FROM x",
            "SELECT i.* FROM x i",
        ] {
            assert!(Wanted::of(all).has("query"), "{all}");
        }
    }

    /// Whatever is written instead must be HogQL that our compiler takes.
    #[test]
    fn the_sources_can_be_read() {
        for table in &TABLES {
            let columns = table.columns.iter().map(|(name, kind, _)| (*name, *kind));
            let source = source_of("rows", &columns.collect());
            let query = format!("SELECT * FROM {source} AS x");
            let read = crate::hogql::parse_query(&query);
            assert!(read.is_ok(), "{}: {:?}", table.name, read.err());
        }
        let names: Vec<_> = TABLES.iter().map(|table| table.name).collect();
        let own = OWN.iter().filter(|(name, ..)| *name == "insights");
        assert_eq!((names.len(), own.count()), (25, 0));
    }

    /// Every table must be limited to the project.
    #[test]
    fn each_table_is_of_one_project() {
        for table in &TABLES {
            let from = table.from;
            assert!(
                from.contains("= $1") || from.contains("project_id = $2"),
                "{from}"
            );
        }
    }
}
