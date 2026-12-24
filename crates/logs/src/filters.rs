//! PostHog's filters for logs and spans as conditions in SQL. Values are always
//! parameters, never part of the text.

use app_core::clickhouse::Statement;
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::teams::Team;
use app_query::dates::{Clock, Precision};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;

use crate::rows::write_time;
use crate::settings;

/// Filters in one request.
const MAX_FILTERS: usize = 200;
/// Distinct ids of a person. Parameters must fit in a URL.
const MAX_DISTINCT_IDS: i64 = 500;

#[derive(Clone, Default)]
pub struct Params(Vec<Param>);

#[derive(Clone)]
enum Param {
    Text(String),
    List(Vec<String>),
}

impl Params {
    fn add(&mut self, param: Param, kind: &str) -> String {
        self.0.push(param);
        format!("{{p{}:{kind}}}", self.0.len() - 1)
    }

    pub fn text(&mut self, value: impl Into<String>) -> String {
        self.add(Param::Text(value.into()), "String")
    }

    pub fn list(&mut self, values: Vec<String>) -> String {
        self.add(Param::List(values), "Array(String)")
    }

    pub fn time(&mut self, time: DateTime<Utc>) -> String {
        self.add(Param::Text(write_time(time)), "DateTime64(6, 'UTC')")
    }

    pub fn number(&mut self, number: f64) -> String {
        self.add(Param::Text(number.to_string()), "Float64")
    }

    pub fn uuid(&mut self, id: uuid::Uuid) -> String {
        self.add(Param::Text(id.to_string()), "UUID")
    }

    pub fn apply(self, mut statement: Statement<'_>) -> Statement<'_> {
        for (index, param) in self.0.into_iter().enumerate() {
            let name = format!("p{index}");
            statement = match param {
                Param::Text(value) => statement.param(&name, value),
                Param::List(values) => statement.param_array(&name, values),
            };
        }
        statement
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Table {
    Logs,
    Spans,
}

impl Table {
    pub fn name(self) -> &'static str {
        match self {
            Self::Logs => "logs",
            Self::Spans => "trace_spans",
        }
    }
}

/// A filter of its own does not count in the numbers next to its choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Facet {
    Column(&'static str),
    Attribute(String),
    Resource(String),
}

#[derive(Debug, Clone, Copy)]
pub struct Range {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
}

/// The last hour, if the request does not say. Times are exact: `-7d` is seven days ago.
pub fn range(team: &Team, query: &Value) -> Result<Range, ApiError> {
    let clock = Clock {
        now: Utc::now(),
        timezone: team.timezone.parse().unwrap_or(chrono_tz::UTC),
        week_starts_monday: team.week_starts_monday,
    };
    let given = &query["dateRange"];
    let read = |name: &str| -> Result<Option<DateTime<Utc>>, ApiError> {
        let Some(text) = given[name]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        else {
            return Ok(None);
        };
        if text == "all" {
            return Ok(Some(DateTime::UNIX_EPOCH));
        }
        let wrong = || ApiError::invalid(name, format!("\"{text}\" is not a date."));
        let (time, precision) = clock.parse(text).ok_or_else(wrong)?;
        // A day that was written out is a whole day.
        let is_day = precision == Precision::Day && text.starts_with(|c: char| c.is_ascii_digit());
        let time = if text.ends_with("Start") {
            clock.start_of_day(time)
        } else if text.ends_with("End") || (is_day && name == "date_to") {
            clock.end_of_day(time)
        } else {
            Some(time)
        };
        Ok(Some(time.ok_or_else(wrong)?))
    };
    let from = read("date_from")?;
    let to = read("date_to")?.unwrap_or(clock.now);
    let from = from.unwrap_or(to - TimeDelta::hours(1));
    if from > to {
        return Err(ApiError::invalid(
            "dateRange",
            "The end is before the start.",
        ));
    }
    Ok(Range { from, to })
}

/// The conditions that all queries share.
#[derive(Clone)]
pub struct Filter {
    pub params: Params,
    pub parts: Vec<String>,
}

impl Filter {
    /// `query` is the object in the body. Reads only rows of `team` that have not expired.
    pub async fn new(
        context: &Context,
        team: &Team,
        table: Table,
        query: &Value,
        except: Option<&Facet>,
    ) -> Result<Self, ApiError> {
        let mut filter = Self::team(team.id);
        filter.push("expires_at > now()".into());
        let services = strings(&query["serviceNames"], "serviceNames")?;
        if !services.is_empty() && except != Some(&Facet::Column("service_name")) {
            filter.one_of("service_name", services);
        }
        match table {
            Table::Logs => {
                let levels = strings(&query["severityLevels"], "severityLevels")?;
                if !levels.is_empty() && except != Some(&Facet::Column("severity_text")) {
                    filter.one_of("severity_text", levels);
                }
                if let Some(text) = query["searchTerm"].as_str().filter(|text| !text.is_empty()) {
                    let found = filter.contains("body", text);
                    filter.push(found);
                }
                // A link to one log, together with a short time around it.
                if let Some(id) = query["logId"].as_str() {
                    let id = uuid::Uuid::parse_str(id)
                        .map_err(|_| ApiError::invalid("logId", "This is not the id of a log."))?;
                    let id = filter.params.uuid(id);
                    filter.push(format!("uuid = {id}"));
                }
                if let Some(id) = query["resourceFingerprint"].as_str() {
                    filter.one_of("toString(resource_fingerprint)", vec![id.to_owned()]);
                }
            }
            Table::Spans => {
                let codes = strings(&query["statusCodes"], "statusCodes")?;
                if !codes.is_empty() {
                    filter.one_of("toString(status_code)", codes);
                }
                if let Some(id) = query["traceId"].as_str() {
                    filter.one_of("trace_id", vec![hex(id)]);
                }
                if let Some(text) = query["searchTerm"].as_str().filter(|text| !text.is_empty()) {
                    let id = hex(text);
                    if id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        filter.one_of("trace_id", vec![id]);
                    } else {
                        let found = filter.contains("name", text);
                        filter.push(found);
                    }
                }
            }
        }
        let mut count = 0;
        let group = filter.group(table, &query["filterGroup"], except, &mut count)?;
        filter.parts.extend(group);

        // An empty id finds nothing, and not everything.
        let session = &query["sessionId"];
        if !session.is_null() {
            let id = text(session).unwrap_or_default();
            let ids = if id.is_empty() { vec![] } else { vec![id] };
            let keys = settings::read(context, team).await?.session_id_keys();
            filter.any_attribute(keys, ids);
        }
        let person = &query["personId"];
        if !person.is_null() {
            let id = text(person).unwrap_or_default();
            let ids = distinct_ids(context, team.id, &id).await?;
            let keys = settings::read(context, team).await?.distinct_id_keys();
            filter.any_attribute(keys, ids);
        }
        Ok(filter)
    }

    /// Without any filter yet.
    pub fn team(team: TeamId) -> Self {
        Self {
            params: Params::default(),
            parts: vec![format!("team_id = {}", team.0)],
        }
    }

    pub fn push(&mut self, condition: String) {
        self.parts.push(condition);
    }

    pub fn time(&mut self, range: Range) {
        let (from, to) = (self.params.time(range.from), self.params.time(range.to));
        self.push(format!("timestamp >= {from} AND timestamp < {to}"));
    }

    pub fn sql(&self) -> String {
        self.parts.join(" AND ")
    }

    fn one_of(&mut self, column: &str, values: Vec<String>) {
        let values = self.params.list(values);
        self.push(format!("has({values}, toString({column}))"));
    }

    /// Upper and lower case are the same for ASCII letters, as in the index.
    fn contains(&mut self, column: &str, text: &str) -> String {
        let pattern = self.params.text(format!("%{}%", like(text)));
        format!("lower({column}) LIKE {pattern}")
    }

    fn any_attribute(&mut self, keys: Vec<String>, values: Vec<String>) {
        if values.is_empty() {
            self.push("false".into());
            return;
        }
        let (keys, values) = (self.params.list(keys), self.params.list(values));
        let part = |map: &str| {
            // The first condition uses the index.
            format!(
                "(hasAny(mapValues({map}), {values}) AND arrayExists((k, v) -> \
                 has({keys}, toString(k)) AND has({values}, v), mapKeys({map}), mapValues({map})))"
            )
        };
        let (own, resource) = (part("attributes"), part("resource_attributes"));
        self.push(format!("({own} OR {resource})"));
    }

    /// A list of filters that must all be true, or groups of AND and OR.
    fn group(
        &mut self,
        table: Table,
        group: &Value,
        except: Option<&Facet>,
        count: &mut usize,
    ) -> Result<Option<String>, ApiError> {
        *count += 1;
        if *count > MAX_FILTERS {
            let detail = format!("Use at most {MAX_FILTERS} filters.");
            return Err(ApiError::invalid("filterGroup", detail));
        }
        let (values, is_or) = match group {
            Value::Null => return Ok(None),
            Value::Array(values) => (values, false),
            Value::Object(fields) => match fields.get("values") {
                Some(Value::Array(values)) => (values, fields.get("type") == Some(&"OR".into())),
                _ if fields.contains_key("key") => return self.leaf(table, group, except),
                _ => return Ok(None),
            },
            _ => {
                return Err(ApiError::invalid(
                    "filterGroup",
                    "This is not a group of filters.",
                ));
            }
        };
        let mut parts = vec![];
        for value in values {
            parts.extend(self.group(table, value, except, count)?);
        }
        Ok(match parts.len() {
            0 => None,
            1 => parts.pop(),
            _ => Some(format!(
                "({})",
                parts.join(if is_or { " OR " } else { " AND " })
            )),
        })
    }

    /// `None` for a filter that has no value yet.
    fn leaf(
        &mut self,
        table: Table,
        filter: &Value,
        except: Option<&Facet>,
    ) -> Result<Option<String>, ApiError> {
        let wrong = |detail: String| ApiError::invalid("filterGroup", detail);
        let key = filter["key"].as_str().unwrap_or_default();
        let kind = filter["type"].as_str().unwrap_or_default();
        let operator = filter["operator"].as_str().unwrap_or("exact");
        let mut values = match &filter["value"] {
            Value::Null => vec![],
            Value::Array(values) => values.iter().filter_map(text).collect(),
            value => text(value).into_iter().collect(),
        };
        values.retain(|value| !value.is_empty());
        // The expression, and whether there is a value.
        let (column, present) = match (table, kind) {
            (Table::Logs, "log_attribute") | (Table::Spans, "span_attribute") => {
                if except == Some(&Facet::Attribute(key.into())) {
                    return Ok(None);
                }
                let key = self.params.text(key);
                (
                    format!("attributes[{key}]"),
                    format!("mapContains(attributes, {key})"),
                )
            }
            (Table::Logs, "log_resource_attribute") | (Table::Spans, "span_resource_attribute") => {
                if except == Some(&Facet::Resource(key.into())) {
                    return Ok(None);
                }
                let key = self.params.text(key);
                let present = format!("mapContains(resource_attributes, {key})");
                (format!("resource_attributes[{key}]"), present)
            }
            (Table::Logs, "log") | (Table::Spans, "span") => {
                let column = match (table, key) {
                    (_, "service_name") => "service_name",
                    (_, "trace_id" | "span_id") => {
                        values = values.iter().map(|id| hex(id)).collect();
                        if key == "trace_id" {
                            "trace_id"
                        } else {
                            "span_id"
                        }
                    }
                    (Table::Logs, "message" | "body") => "body",
                    (Table::Logs, "severity_level" | "severity_text" | "level") => "severity_text",
                    (Table::Logs, "event_name") => "event_name",
                    (Table::Spans, "name") => "name",
                    (Table::Spans, "status_message") => "status_message",
                    (Table::Spans, "is_root_span") => "toString(is_root_span)",
                    (Table::Spans, "kind") => {
                        values = values.iter().map(|kind| kind_number(kind)).collect();
                        "toString(kind)"
                    }
                    (Table::Spans, "status_code") => {
                        let codes = values.iter().flat_map(|code| match code.as_str() {
                            "OK" => vec!["0".into(), "1".into()],
                            "Error" => vec!["2".into()],
                            other => vec![other.to_owned()],
                        });
                        values = codes.collect();
                        "toString(status_code)"
                    }
                    // In milliseconds, as people write it.
                    (Table::Spans, "duration") => "toString(duration_nano / 1000000)",
                    (Table::Spans, "duration_nano") => "toString(duration_nano)",
                    _ => return Err(wrong(format!("There is no filter for \"{key}\"."))),
                };
                let own = match column {
                    "severity_text" => except == Some(&Facet::Column("severity_text")),
                    "service_name" => except == Some(&Facet::Column("service_name")),
                    _ => false,
                };
                if own {
                    return Ok(None);
                }
                (column.to_owned(), format!("{column} != ''"))
            }
            _ => return Err(wrong(format!("\"{kind}\" is not a kind of filter here."))),
        };
        match operator {
            "is_set" => return Ok(Some(present)),
            "is_not_set" => return Ok(Some(format!("NOT {present}"))),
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
        let any = |parts: Vec<String>| format!("({})", parts.join(" OR "));
        let condition = match positive {
            "exact" => {
                let values = self.params.list(values);
                format!("has({values}, toString({column}))")
            }
            "icontains" => {
                let parts = values.iter().map(|text| self.contains(&column, text));
                any(parts.collect())
            }
            "starts_with" | "ends_with" => {
                let function = if positive == "starts_with" {
                    "startsWith"
                } else {
                    "endsWith"
                };
                let parts = values.iter().map(|text| {
                    let text = self.params.text(text);
                    format!("{function}({column}, {text})")
                });
                any(parts.collect())
            }
            "regex" => {
                let parts = values.iter().map(|pattern| {
                    let pattern = self.params.text(pattern);
                    format!("match({column}, {pattern})")
                });
                any(parts.collect())
            }
            "gt" | "gte" | "lt" | "lte" => {
                let number = values[0].trim().parse::<f64>().ok();
                let number = number.filter(|number| number.is_finite());
                let number =
                    number.ok_or_else(|| wrong(format!("\"{}\" is not a number.", values[0])))?;
                let number = self.params.number(number);
                let sign = match positive {
                    "gt" => ">",
                    "gte" => ">=",
                    "lt" => "<",
                    _ => "<=",
                };
                format!("ifNull(toFloat64OrNull({column}) {sign} {number}, false)")
            }
            _ => return Err(wrong(format!("\"{operator}\" does not work here."))),
        };
        Ok(Some(if is_not {
            format!("NOT {condition}")
        } else {
            condition
        }))
    }
}

/// Text for `LIKE` on a lower-case column.
pub fn like(text: &str) -> String {
    let text = text.to_ascii_lowercase().replace('\\', "\\\\");
    text.replace('%', "\\%").replace('_', "\\_")
}

pub fn hex(id: &str) -> String {
    id.trim().to_ascii_uppercase()
}

fn kind_number(kind: &str) -> String {
    let names = [
        "Unspecified",
        "Internal",
        "Server",
        "Client",
        "Producer",
        "Consumer",
    ];
    let number = names.iter().position(|name| *name == kind);
    number.map_or_else(|| kind.to_owned(), |number| number.to_string())
}

pub fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.trim_end_matches('\0').to_owned()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

pub fn strings(value: &Value, name: &str) -> Result<Vec<String>, ApiError> {
    let wrong = || ApiError::invalid(name, "This must be a list.");
    match value {
        Value::Null => Ok(vec![]),
        Value::Array(values) if values.len() <= MAX_FILTERS => values
            .iter()
            .map(|value| text(value).ok_or_else(wrong))
            .collect(),
        _ => Err(wrong()),
    }
}

/// Of a person with this uuid or number, or none if the team has no such person.
async fn distinct_ids(
    context: &Context,
    team: TeamId,
    person: &str,
) -> Result<Vec<String>, ApiError> {
    let rows = sqlx::query_scalar(
        "SELECT ids.distinct_id FROM person_distinct_ids ids \
         JOIN persons person ON person.team_id = ids.team_id AND person.id = ids.person_id \
         WHERE person.team_id = $1 AND (person.uuid = $2 OR person.id = $3) LIMIT $4",
    )
    .bind(team)
    .bind(uuid::Uuid::parse_str(person).ok())
    .bind(person.parse::<i64>().ok())
    .bind(MAX_DISTINCT_IDS);
    Ok(rows.fetch_all(&context.postgres).await?)
}
