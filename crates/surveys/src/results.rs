//! What people answered, read from the events of surveys.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use app_core::clickhouse::{self, Statement};
use app_core::context::Context;
use app_core::csv::cell;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::patterns::Budget;
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::Team;
use app_query::dates::{Clock, Precision};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::record::Survey;

/// PostHog's name for answers that somebody typed next to the choices.
const OTHER: &str = "<other>";

/// Queries that run at the same time, for all projects. Others wait.
static ROOM: Semaphore = Semaphore::const_new(4);

/// The most that one answer of the database can have, since anybody can send long texts.
const MAX_ANSWER: u64 = 32 * 1024 * 1024;

/// Lists show this many characters of a text. An export has all of them.
const SHOWN: usize = 20_000;

/// Responses that an export reads at once, if their texts are not long.
const EXPORT_PAGE: usize = 5000;

/// Events that property filters can leave over. As many as a query gives.
const MAX_FILTERED: usize = 50_000;
const MAX_ANSWER_FILTERS: usize = 100;
const MAX_ANSWER_VALUES: usize = 100;

/// The most that an export can have.
const MAX_CSV: usize = 64 * 1024 * 1024;

/// An export can take much memory, so there is one at a time. Others wait.
static EXPORT: Semaphore = Semaphore::const_new(1);

const TOO_LARGE: &str = "too_large";

async fn rows<T: DeserializeOwned>(statement: Statement<'_>) -> Result<Vec<T>, ApiError> {
    let _turn = clickhouse::turn(&ROOM).await?;
    statement.rows().await.map_err(unavailable)
}

pub fn unavailable(error: clickhouse::Error) -> ApiError {
    match error {
        // The answer is longer than `MAX_ANSWER`.
        clickhouse::Error::Rejected { code: 396, .. } => {
            too_large("The texts are too long for one page. Ask for fewer or a shorter time.")
        }
        error if error.is_temporary() => ApiError::Unavailable("The database is busy.".into()),
        error => ApiError::internal(error),
    }
}

fn too_large(detail: &str) -> ApiError {
    ApiError::Invalid {
        code: TOO_LARGE,
        detail: detail.into(),
        attr: None,
    }
}

/// The events that count, and the answers that do not.
#[derive(Debug, Clone, Default)]
pub struct Window {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    pub archived: Vec<Uuid>,
    /// Only these events.
    pub only: Option<Vec<Uuid>>,
    /// Only responses that fit all of these. What is no answer always counts.
    pub answers: Vec<AnswerFilter>,
}

impl Window {
    /// `from` and `to` are dates as in insights: `-7d`, `2026-12-01`, or a time.
    pub fn parse(team: &Team, from: Option<&str>, to: Option<&str>) -> Result<Self, ApiError> {
        let clock = Clock {
            now: Utc::now(),
            timezone: team.timezone.parse().unwrap_or_default(),
            week_starts_monday: team.week_starts_monday,
        };
        let parse = |text: Option<&str>, attr: &str, end: bool| {
            let Some(text) = text.filter(|text| !text.is_empty() && *text != "all") else {
                return Ok(None);
            };
            let date = clock
                .parse(text)
                .and_then(|(time, precision)| match precision {
                    Precision::Day if end => clock.end_of_day(time),
                    Precision::Day => clock.start_of_day(time),
                    _ => Some(time),
                });
            let detail = "Use a time such as 2026-01-31T00:00:00Z, or -7d, -24h or -1m.";
            date.map(Some)
                .ok_or_else(|| ApiError::invalid(attr, detail))
        };
        let window = Self {
            from: parse(from, "date_from", false)?,
            to: parse(to, "date_to", true)?,
            ..Self::default()
        };
        match (window.from, window.to) {
            (Some(from), Some(to)) if from > to => {
                Err(ApiError::invalid("date_from", "It is after date_to."))
            }
            _ => Ok(window),
        }
    }

    /// Nothing is older than the survey.
    pub fn of(mut self, survey: &Survey) -> Self {
        let start = survey
            .start_date
            .map_or(survey.created_at, |start| start.min(survey.created_at));
        self.from = Some(self.from.map_or(start, |from| from.max(start)));
        self
    }

    /// Keeps the events that fit property filters, as in insights: a list or a group.
    pub async fn with_properties(
        mut self,
        context: &Context,
        team: TeamId,
        survey: Uuid,
        filters: Value,
    ) -> Result<Self, ApiError> {
        let is_empty = match &filters {
            Value::Array(all) => all.is_empty(),
            Value::Object(group) => group["values"].as_array().is_none_or(Vec::is_empty),
            Value::Null => true,
            _ => {
                return Err(ApiError::invalid(
                    "properties",
                    "A list of filters is needed.",
                ));
            }
        };
        if is_empty {
            return Ok(self);
        }
        let time = |time: DateTime<Utc>| time.to_rfc3339_opts(SecondsFormat::Micros, true);
        let query = json!({
            "kind": "HogQLQuery",
            "query": format!(
                "SELECT uuid FROM events WHERE event IN \
                   ('survey shown', 'survey sent', 'survey dismissed', 'survey abandoned') \
                   AND properties.$survey_id = {{survey}} AND {{filters}} LIMIT {MAX_FILTERED}"
            ),
            "values": {"survey": survey},
            "filters": {
                "dateRange": {
                    "date_from": self.from.map(time),
                    "date_to": time(self.to.unwrap_or_else(Utc::now)),
                    "explicitDate": true,
                },
                "properties": filters,
            },
        });
        let request = QueryRequest {
            query,
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        let found = context.query.run(team, request).await?.results;
        let found = found.as_array().map(Vec::as_slice).unwrap_or_default();
        if found.len() >= MAX_FILTERED {
            return Err(too_large(
                "Too many events fit these filters. Choose a shorter time or more filters.",
            ));
        }
        let ids = found.iter().filter_map(|row| row[0].as_str()?.parse().ok());
        self.only = Some(ids.collect());
        Ok(self)
    }
}

/// A filter on the answer to a question, as in the results of a survey.
#[derive(Debug, Deserialize)]
struct AnswerInput {
    question_id: String,
    operator: String,
    #[serde(default)]
    value: Value,
}

#[derive(Debug, Clone)]
pub struct AnswerFilter {
    /// JSON of the answer, in the properties of an event.
    raw: String,
    /// `{last}` is the answer that counts, and `{values}` are the values.
    condition: String,
    values: Vec<String>,
}

impl AnswerFilter {
    /// `text` is a JSON list of `{"question_id", "operator", "value"}`.
    pub fn read(survey: &Survey, text: &str) -> Result<Vec<Self>, ApiError> {
        let wrong = |detail: String| ApiError::invalid("answers", detail);
        let all: Vec<AnswerInput> =
            serde_json::from_str(text).map_err(|error| wrong(error.to_string()))?;
        if all.len() > MAX_ANSWER_FILTERS {
            return Err(wrong(format!("At most {MAX_ANSWER_FILTERS} filters.")));
        }
        let mut budget = Budget::default();
        let one = |input| Self::one(survey, input, &mut budget).map_err(wrong);
        all.into_iter().map(one).collect()
    }

    fn one(survey: &Survey, input: AnswerInput, budget: &mut Budget) -> Result<Self, String> {
        let questions = survey.questions();
        let place = questions
            .iter()
            .position(|question| question["id"] == *input.question_id);
        let place = place.ok_or("The survey has no such question.")?;
        let question = &questions[place];
        let mut values: Vec<String> = match input.value {
            Value::Null => vec![],
            Value::Array(all) => all.into_iter().map(plain).collect(),
            one => vec![plain(one)],
        };
        let operator = input.operator.as_str();
        let needs_value = !["is_set", "is_not_set"].contains(&operator);
        if needs_value && values.is_empty() {
            return Err("A filter has no value.".to_owned());
        }
        if values.iter().any(|value| value.contains('\0')) || values.len() > MAX_ANSWER_VALUES {
            return Err("The values of a filter are not valid.".to_owned());
        }
        // The texts of the answer: several for a multiple choice.
        const ITEMS: &str = "if(startsWith(assumeNotNull({last}), '['), \
            arrayMap(x -> if(startsWith(x, '\"'), JSONExtractString(x), x), \
              JSONExtractArrayRaw(assumeNotNull({last}))), \
            [if(startsWith(assumeNotNull({last}), '\"'), JSONExtractString(assumeNotNull({last})), \
              assumeNotNull({last}))])";
        let any = |test: &str| format!("arrayExists(x -> {test}, {ITEMS})");
        let given = "{last} IS NOT NULL";
        let condition = match operator {
            "is_set" => given.to_owned(),
            "is_not_set" => "{last} IS NULL".to_owned(),
            "exact" | "is_not" => {
                let names = choice_names(question);
                let mut fits = String::from("has({values}, x)");
                if values.iter().any(|value| value == OTHER) {
                    // Typed next to the choices: none of their names. The names are values as
                    // well, and stand after the mark.
                    values.retain(|value| value != OTHER);
                    let wanted = with_translations(&names, std::mem::take(&mut values));
                    let count = wanted.len();
                    values = wanted;
                    values.extend(names.keys().map(|name| (*name).to_owned()));
                    fits = format!(
                        "(has(arraySlice({{values}}, 1, {count}), x) \
                          OR NOT has(arraySlice({{values}}, {}), x))",
                        count + 1
                    );
                } else {
                    values = with_translations(&names, values);
                }
                format!("{given} AND {}", any(&fits))
            }
            "icontains" | "not_icontains" => {
                let fits = "arrayExists(v -> positionCaseInsensitiveUTF8(x, v) > 0, {values})";
                format!("{given} AND {}", any(fits))
            }
            "regex" | "not_regex" => {
                for value in &values {
                    budget.pattern(value, false)?;
                }
                let one = |place| format!("match(x, {{values}}[{place}])");
                let fits: Vec<String> = (1..=values.len()).map(one).collect();
                format!("{given} AND {}", any(&fits.join(" OR ")))
            }
            "gt" | "gte" | "lt" | "lte" => {
                let number = values[0].trim().parse::<f64>();
                let number = number.ok().filter(|number| number.is_finite());
                let number = number.ok_or("This filter needs a number.")?;
                values = vec![number.to_string()];
                let sign = match operator {
                    "gt" => ">",
                    "gte" => ">=",
                    "lt" => "<",
                    _ => "<=",
                };
                let fits = format!("ifNull(toFloat64OrNull(x) {sign} toFloat64({{values}}[1]), 0)");
                format!("{given} AND {}", any(&fits))
            }
            other => return Err(format!("Answers do not have the operator `{other}`.")),
        };
        // An answer that is missing is also not this one.
        let is_negated = operator.starts_with("not_") || operator == "is_not";
        Ok(Self {
            raw: answer_sql(place, question),
            condition: match is_negated {
                true => format!("NOT ({condition})"),
                false => condition,
            },
            values,
        })
    }
}

fn plain(value: Value) -> String {
    match value {
        Value::String(text) => text,
        other => other.to_string(),
    }
}

/// These choices, and what they are called in other languages.
fn with_translations(names: &HashMap<&str, &str>, wanted: Vec<String>) -> Vec<String> {
    let translated = names.iter().filter(|(_, choice)| {
        let mut wanted = wanted.iter();
        wanted.any(|value| value == **choice)
    });
    let mut all: Vec<String> = translated.map(|(name, _)| (*name).to_owned()).collect();
    all.extend(wanted);
    all.sort_unstable();
    all.dedup();
    all
}

/// `ids` are of the surveys to read. Ids are checked, so they can be in the SQL, where
/// there is room for many.
fn list(ids: &[Uuid]) -> String {
    let ids: Vec<String> = ids.iter().map(|id| format!("'{id}'")).collect();
    ids.join(",")
}

/// The events of surveys. `answer`: it has answers. An answer can come in several events
/// with the same `submission`. `extra` are more columns.
fn events(window: &Window, surveys: Option<&[Uuid]>, extra: &str) -> String {
    let sql = plain_events(window, surveys, extra);
    if window.answers.is_empty() {
        return sql;
    }
    // By submission, since its answers can come in several events.
    let (mut raw, mut last, mut conditions) = (String::new(), Vec::new(), Vec::new());
    for (index, filter) in window.answers.iter().enumerate() {
        let _ = write!(raw, ", {} AS wanted_{index}", filter.raw);
        last.push(format!(
            "argMaxIf(wanted_{index}, timestamp, wanted_{index} IS NOT NULL) AS last_{index}"
        ));
        let values = format!("{{answer_{index}:Array(String)}}");
        let condition = filter.condition.replace("{values}", &values);
        conditions.push(condition.replace("{last}", &format!("last_{index}")));
    }
    format!(
        "SELECT * FROM ({sql}) WHERE NOT answer OR submission IN (SELECT submission FROM ( \
           SELECT submission, {} FROM ({}) WHERE answer GROUP BY submission) WHERE ({}))",
        last.join(", "),
        plain_events(window, surveys, &raw),
        conditions.join(") AND (")
    )
}

fn plain_events(window: &Window, surveys: Option<&[Uuid]>, extra: &str) -> String {
    let mut sql = format!(
        "SELECT uuid, event, timestamp, person_id, \
           JSONExtractString(properties, '$survey_id') AS survey, \
           event = 'survey sent' OR (event IN ('survey dismissed', 'survey abandoned') AND \
             trim(BOTH '\"' FROM JSONExtractRaw(properties, '$survey_partially_completed')) \
               = 'true') AS answer, \
           if(JSONExtractString(properties, '$survey_submission_id') = '', toString(uuid), \
             JSONExtractString(properties, '$survey_submission_id')) AS submission{extra} \
         FROM events FINAL WHERE team_id = {{team:Int64}} AND event IN \
           ('survey shown', 'survey sent', 'survey dismissed', 'survey abandoned')"
    );
    if window.from.is_some() {
        sql.push_str(" AND timestamp >= parseDateTime64BestEffort({from:String}, 6, 'UTC')");
    }
    if window.to.is_some() {
        sql.push_str(" AND timestamp <= parseDateTime64BestEffort({to:String}, 6, 'UTC')");
    }
    if let Some(only) = &window.only {
        let _ = match &only[..] {
            [] => write!(sql, " AND false"),
            only => write!(sql, " AND uuid IN ({})", list(only)),
        };
    }
    let _ = match surveys {
        // Other texts are not ids, and can be long.
        None => write!(sql, " AND length(survey) = 36"),
        Some([]) => write!(sql, " AND false"),
        Some(surveys) => write!(sql, " AND survey IN ({})", list(surveys)),
    };
    sql
}

/// The last event of a submission stands for it, also when it is archived.
fn not_archived(window: &Window) -> String {
    match window.archived.is_empty() {
        true => "true".into(),
        false => format!(
            "argMax(uuid, (timestamp, uuid)) NOT IN ({})",
            list(&window.archived)
        ),
    }
}

fn statement<'a>(
    context: &'a Context,
    team: TeamId,
    window: &Window,
    sql: String,
) -> Statement<'a> {
    let mut statement = context
        .clickhouse_read
        .statement(sql)
        .param("team", team)
        .setting("do_not_merge_across_partitions_select_final", 1)
        .setting("max_query_size", 64 << 20)
        .max_answer(MAX_ANSWER);
    for (name, time) in [("from", window.from), ("to", window.to)] {
        if let Some(time) = time {
            statement = statement.param(name, time.format("%Y-%m-%d %H:%M:%S%.6f"));
        }
    }
    for (index, filter) in window.answers.iter().enumerate() {
        statement = statement.param_array(&format!("answer_{index}"), &filter.values);
    }
    statement
}

/// Answers by survey.
pub async fn counts(
    context: &Context,
    team: TeamId,
    surveys: Option<&[Uuid]>,
    window: &Window,
) -> Result<HashMap<Uuid, i64>, ApiError> {
    #[derive(Deserialize)]
    struct Row {
        survey: String,
        answers: i64,
    }
    let sql = format!(
        "SELECT survey, toInt32(count()) AS answers FROM (SELECT survey, submission FROM ({}) \
         WHERE answer GROUP BY survey, submission HAVING {}) GROUP BY survey",
        events(window, surveys, ""),
        not_archived(window)
    );
    let rows = rows::<Row>(statement(context, team, window, sql)).await?;
    let rows = rows.into_iter();
    Ok(rows
        .filter_map(|row| Some((row.survey.parse().ok()?, row.answers)))
        .collect())
}

#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct EventStats {
    total_count: i64,
    unique_persons: i64,
    first_seen: Option<String>,
    last_seen: Option<String>,
    /// Who saw it and did nothing. Only for `survey shown`.
    unique_persons_only_seen: i64,
    total_count_only_seen: i64,
}

#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Stats {
    #[serde(rename = "survey shown")]
    shown: EventStats,
    #[serde(rename = "survey dismissed")]
    dismissed: EventStats,
    #[serde(rename = "survey sent")]
    sent: EventStats,
}

/// Percentages of those who saw it.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Rates {
    response_rate: f64,
    dismissal_rate: f64,
    unique_users_response_rate: f64,
    unique_users_dismissal_rate: f64,
}

fn percentage(part: i64, whole: i64) -> f64 {
    match whole {
        0 => 0.0,
        whole => (part as f64 / whole as f64 * 10_000.0).round() / 100.0,
    }
}

/// One row for each kind of event and `by`. A submission counts once.
fn totals(window: &Window, surveys: &[Uuid], by: &str) -> String {
    format!(
        "SELECT kind, {by} AS day, toInt32(count()) AS total, toInt32(uniqExact(person)) AS persons, \
           toString(min(first)) AS first_seen, toString(max(last)) AS last_seen \
         FROM (SELECT if(answer, 'survey sent', event) AS kind, \
             argMax(person_id, timestamp) AS person, min(timestamp) AS first, \
             max(timestamp) AS last \
           FROM ({}) WHERE answer OR event != 'survey abandoned' \
           GROUP BY kind, survey, if(answer, submission, toString(uuid)) \
           HAVING kind != 'survey sent' OR {}) GROUP BY kind, day",
        events(window, Some(surveys), ""),
        not_archived(window)
    )
}

#[derive(Deserialize)]
struct Total {
    kind: String,
    day: String,
    total: i64,
    persons: i64,
    first_seen: String,
    last_seen: String,
}

pub async fn stats(
    context: &Context,
    team: TeamId,
    window: &Window,
    surveys: &[Uuid],
) -> Result<(Stats, Rates), ApiError> {
    let sql = totals(window, surveys, "''");
    let both = format!(
        "SELECT toInt32(count()) AS n FROM (SELECT person_id FROM ({}) GROUP BY person_id \
         HAVING countIf(answer) > 0 AND countIf(event = 'survey dismissed' AND NOT answer) > 0)",
        events(window, Some(surveys), "")
    );
    #[derive(Deserialize)]
    struct Count {
        n: i64,
    }
    let (totals, both) = tokio::try_join!(
        rows::<Total>(statement(context, team, window, sql)),
        rows::<Count>(statement(context, team, window, both))
    )?;
    let mut stats = Stats::default();
    for row in totals {
        let time = |time: &str| Some(format!("{}Z", time.replace(' ', "T")));
        let found = EventStats {
            total_count: row.total,
            unique_persons: row.persons,
            first_seen: time(&row.first_seen),
            last_seen: time(&row.last_seen),
            ..EventStats::default()
        };
        match row.kind.as_str() {
            "survey shown" => stats.shown = found,
            "survey dismissed" => stats.dismissed = found,
            _ => stats.sent = found,
        }
    }
    let Stats {
        shown,
        dismissed,
        sent,
    } = &mut stats;
    let both = both.first().map_or(0, |count| count.n);
    dismissed.unique_persons = (dismissed.unique_persons - both).max(0);
    shown.unique_persons_only_seen =
        (shown.unique_persons - dismissed.unique_persons - sent.unique_persons).max(0);
    shown.total_count_only_seen =
        (shown.total_count - dismissed.total_count - sent.total_count).max(0);
    let rates = Rates {
        response_rate: percentage(sent.total_count, shown.total_count),
        dismissal_rate: percentage(dismissed.total_count, shown.total_count),
        unique_users_response_rate: percentage(sent.unique_persons, shown.unique_persons),
        unique_users_dismissal_rate: percentage(dismissed.unique_persons, shown.unique_persons),
    };
    Ok((stats, rates))
}

/// One day in the time zone of the project.
#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Day {
    day: String,
    shown: i64,
    dismissed: i64,
    sent: i64,
}

/// Only days with events, oldest first.
pub async fn days(
    context: &Context,
    team: &Team,
    window: &Window,
    survey: Uuid,
) -> Result<Vec<Day>, ApiError> {
    let sql = totals(window, &[survey], "toString(toDate(last, {zone:String}))");
    let statement = statement(context, team.id, window, sql).param("zone", &team.timezone);
    let rows = rows::<Total>(statement).await?;
    let mut days: BTreeMap<String, Day> = BTreeMap::new();
    for row in rows {
        let day = days.entry(row.day.clone()).or_insert_with(|| Day {
            day: row.day,
            ..Day::default()
        });
        match row.kind.as_str() {
            "survey shown" => day.shown = row.total,
            "survey dismissed" => day.dismissed = row.total,
            _ => day.sent = row.total,
        }
    }
    Ok(days.into_values().collect())
}

/// The JSON of the answer to a question. SDKs send it by the id of the question, old ones
/// by its place.
fn answer_sql(index: usize, question: &Value) -> String {
    let old = match index {
        0 => "$survey_response".to_owned(),
        index => format!("$survey_response_{index}"),
    };
    let raw = |key: &str| {
        let key = key.replace('\\', "\\\\").replace('\'', "\\'");
        format!("JSONExtractRaw(properties, '{key}')")
    };
    // Empty is the same as no answer.
    let given =
        |raw: String| format!("nullIf(nullIf(nullIf(nullIf({raw}, ''), 'null'), '\"\"'), '[]')");
    match question["id"].as_str().filter(|id| !id.is_empty()) {
        Some(id) => format!(
            "coalesce({}, {})",
            given(raw(&format!("$survey_response_{id}"))),
            given(raw(&old))
        ),
        None => given(raw(&old)),
    }
}

/// The same JSON, or its first characters as a JSON text if it is long.
fn cut_answer(raw: &str) -> String {
    let text = format!("if(startsWith({raw}, '\"'), JSONExtractString({raw}), {raw})");
    format!(
        "if(lengthUTF8({text}) > {SHOWN}, toJSONString({}), {raw})",
        start(&text)
    )
}

fn cut_text(text: &str) -> String {
    format!("if(lengthUTF8({text}) > {SHOWN}, {}, {text})", start(text))
}

fn start(text: &str) -> String {
    format!("concat(substringUTF8({text}, 1, {SHOWN}), ' …')")
}

/// An answer as a text, or a list of texts.
fn read_answer(raw: &str) -> Value {
    let text = |value: Value| match value {
        Value::String(text) => text,
        other => other.to_string(),
    };
    match serde_json::from_str(raw) {
        Ok(Value::Array(items)) => items.into_iter().map(text).collect::<Vec<_>>().into(),
        Ok(value) => text(value).into(),
        Err(_) => raw.into(),
    }
}

/// The choices that a translated answer stands for.
fn choice_names(question: &Value) -> HashMap<&str, &str> {
    let mut names = HashMap::new();
    let own: Vec<&str> = question["choices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|choice| choice.as_str().unwrap_or_default())
        .collect();
    let translations = question["translations"].as_object().into_iter().flatten();
    for (_, translation) in translations {
        let Some(translated) = translation["choices"].as_array() else {
            continue;
        };
        if translated.len() == own.len() {
            let translated = translated
                .iter()
                .map(|choice| choice.as_str().unwrap_or_default());
            names.extend(
                translated
                    .zip(own.iter().copied())
                    .filter(|(name, _)| !name.trim().is_empty()),
            );
        }
    }
    names.extend(own.iter().map(|choice| (*choice, *choice)));
    names
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Nps {
    /// 9 and 10.
    promoters: i64,
    /// 7 and 8.
    passives: i64,
    /// 0 to 6.
    detractors: i64,
    /// From -100 to 100.
    score: f64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QuestionStats {
    question_id: String,
    question_index: usize,
    question_text: String,
    question_type: String,
    response_count: i64,
    /// How often each answer was given. Empty for open questions. Typed answers of
    /// choices are together in `<other>`.
    #[schema(value_type = Object)]
    distribution: BTreeMap<String, i64>,
    average: Option<f64>,
    /// Only for ratings from 0 to 10.
    nps: Option<Nps>,
}

pub async fn questions(
    context: &Context,
    team: TeamId,
    window: &Window,
    survey: &Survey,
) -> Result<Vec<QuestionStats>, ApiError> {
    #[derive(Deserialize)]
    struct Row {
        answer: String,
        n: i64,
    }
    let mut result = Vec::new();
    for (index, question) in survey.questions().iter().enumerate() {
        let text = |name: &str| question[name].as_str().unwrap_or_default().to_owned();
        let kind = text("type");
        // Nobody can count texts that are all different.
        let shown = if kind == "open" { "''" } else { "last" };
        let sql = format!(
            "SELECT {shown} AS answer, toInt32(count()) AS n FROM (\
               SELECT argMaxIf(raw, timestamp, raw IS NOT NULL) AS last FROM ({}) WHERE answer \
               GROUP BY submission HAVING last IS NOT NULL AND {}) \
             GROUP BY answer ORDER BY n DESC, answer LIMIT 10000",
            events(
                window,
                Some(&[survey.id]),
                &format!(", {} AS raw", cut_answer(&answer_sql(index, question)))
            ),
            not_archived(window)
        );
        let rows = rows::<Row>(statement(context, team, window, sql)).await?;
        let mut stats = QuestionStats {
            question_id: text("id"),
            question_index: index,
            question_text: text("question"),
            response_count: rows.iter().map(|row| row.n).sum(),
            distribution: BTreeMap::new(),
            average: None,
            nps: None,
            question_type: kind,
        };
        if stats.question_type != "open" {
            count_answers(
                &mut stats,
                question,
                rows.iter().map(|row| (row.answer.as_str(), row.n)),
            );
        }
        result.push(stats);
    }
    Ok(result)
}

fn count_answers<'a>(
    stats: &mut QuestionStats,
    question: &Value,
    answers: impl Iterator<Item = (&'a str, i64)>,
) {
    let names = choice_names(question);
    let is_choice = stats.question_type.ends_with("_choice");
    let (mut sum, mut rated) = (0.0, 0);
    let mut groups = [0; 3];
    for (raw, count) in answers {
        let answers = match read_answer(raw) {
            Value::Array(answers) => answers,
            answer => vec![answer],
        };
        for answer in answers {
            let answer = answer.as_str().unwrap_or_default();
            let name = match is_choice {
                true => names.get(answer).copied().unwrap_or(OTHER),
                false => answer,
            };
            *stats.distribution.entry(name.to_owned()).or_default() += count;
            if stats.question_type == "rating"
                && let Ok(rating) = answer.parse::<f64>()
            {
                sum += rating * count as f64;
                rated += count;
                groups[usize::from(rating >= 7.0) + usize::from(rating >= 9.0)] += count;
            }
        }
    }
    if rated > 0 {
        stats.average = Some(sum / rated as f64);
        if question["scale"] == 10 && question["isNpsQuestion"] != false {
            let [detractors, passives, promoters] = groups;
            let score = (promoters - detractors) as f64 / rated as f64 * 1000.0;
            stats.nps = Some(Nps {
                promoters,
                passives,
                detractors,
                score: score.round() / 10.0,
            });
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Answer {
    question_id: String,
    question_index: usize,
    question_text: String,
    question_type: String,
    /// A text, or a list of texts for `multiple_choice`.
    #[schema(value_type = Object)]
    answer: Value,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct Response {
    /// The last event of the response.
    uuid: Uuid,
    distinct_id: String,
    person_id: Uuid,
    session_id: Option<String>,
    submitted_at: String,
    /// False if the person did not finish it.
    completed: bool,
    archived: bool,
    answers: Vec<Answer>,
    /// About the browser and the place.
    #[schema(value_type = Object)]
    extra: BTreeMap<String, Option<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct Selection {
    pub question: Option<String>,
    pub score_lte: Option<f64>,
    pub score_gte: Option<f64>,
    pub limit: usize,
    pub offset: usize,
    /// Only those that come later in the list than this one: its time and id.
    pub after: Option<(String, Uuid)>,
    /// With all of a long text.
    pub whole: bool,
}

const EXTRA: [(&str, &str); 9] = [
    ("device_type", "$device_type"),
    ("browser", "$browser"),
    ("os", "$os"),
    ("geoip_country_code", "$geoip_country_code"),
    ("geoip_country_name", "$geoip_country_name"),
    ("geoip_city_name", "$geoip_city_name"),
    ("current_url", "$current_url"),
    ("iteration", "$survey_iteration"),
    ("language", "$survey_language"),
];

/// The newest first, and whether there are more. `archived` are only marked, unless the
/// window leaves them out.
pub async fn responses(
    context: &Context,
    team: TeamId,
    window: &Window,
    survey: &Survey,
    archived: &[Uuid],
    selection: &Selection,
) -> Result<(Vec<Response>, bool), ApiError> {
    #[derive(Deserialize)]
    struct Row {
        id: Uuid,
        distinct: String,
        person: Uuid,
        session: String,
        at: String,
        completed: u8,
        answers: Vec<Option<String>>,
        extra: Vec<String>,
    }
    let questions: Vec<(usize, &Value)> = survey.questions().iter().enumerate().collect();
    if questions.is_empty() {
        return Ok((vec![], false));
    }
    let mut conditions = not_archived(window);
    if let Some(wanted) = &selection.question {
        let place = questions
            .iter()
            .position(|(_, question)| question["id"] == **wanted);
        let Some(place) = place else {
            return Ok((vec![], false));
        };
        let answer = format!("answers[{}]", place + 1);
        let _ = write!(conditions, " AND {answer} IS NOT NULL");
        let score = format!("toFloat64OrNull(trim(BOTH '\"' FROM {answer}))");
        if selection.score_lte.is_some() {
            let _ = write!(conditions, " AND {score} <= {{lte:Float64}}");
        }
        if selection.score_gte.is_some() {
            let _ = write!(conditions, " AND {score} >= {{gte:Float64}}");
        }
    }
    if selection.after.is_some() {
        conditions.push_str(" AND (at < {at:String} OR at = {at:String} AND id > {after:UUID})");
    }
    let (mut raw, mut last) = (String::new(), Vec::new());
    for (index, question) in &questions {
        let answer = answer_sql(*index, question);
        let answer = if selection.whole {
            answer
        } else {
            cut_answer(&answer)
        };
        let _ = write!(raw, ", {answer} AS raw_{index}");
        last.push(format!(
            "argMaxIf(raw_{index}, timestamp, raw_{index} IS NOT NULL)"
        ));
    }
    let extra: Vec<String> = EXTRA
        .iter()
        .map(|(_, name)| format!("trim(BOTH '\"' FROM JSONExtractRaw(properties, '{name}'))"))
        .map(|text| match selection.whole {
            true => text,
            false => cut_text(&text),
        })
        .collect();
    let _ = write!(
        raw,
        ", distinct_id, session_id, [{}] AS details, \
         event = 'survey sent' AND trim(BOTH '\"' FROM \
           JSONExtractRaw(properties, '$survey_completed')) != 'false' AS is_completed",
        extra.join(", ")
    );
    let sql = format!(
        "SELECT argMax(uuid, (timestamp, uuid)) AS id, argMax(distinct_id, timestamp) AS distinct, \
           argMax(person_id, timestamp) AS person, argMax(session_id, timestamp) AS session, \
           toString(max(timestamp)) AS at, max(is_completed) AS completed, \
           [{}] AS answers, argMax(details, timestamp) AS extra \
         FROM ({}) WHERE answer GROUP BY submission HAVING {conditions} \
         ORDER BY at DESC, id LIMIT {} OFFSET {}",
        last.join(", "),
        events(window, Some(&[survey.id]), &raw),
        selection.limit + 1,
        selection.offset
    );
    let mut statement = statement(context, team, window, sql)
        .param("lte", selection.score_lte.unwrap_or_default())
        .param("gte", selection.score_gte.unwrap_or_default());
    if let Some((at, id)) = &selection.after {
        statement = statement.param("at", at).param("after", id);
    }
    let mut rows = rows::<Row>(statement).await?;
    let has_more = rows.len() > selection.limit;
    rows.truncate(selection.limit);
    let show = |row: Row| {
        let answers = questions.iter().zip(&row.answers);
        let answers = answers
            .filter(|((_, question), _)| {
                let wanted = selection.question.as_ref();
                wanted.is_none_or(|wanted| question["id"] == **wanted)
            })
            .filter_map(|((index, question), raw)| {
                let text = |name: &str| question[name].as_str().unwrap_or_default().to_owned();
                Some(Answer {
                    question_id: text("id"),
                    question_index: *index,
                    question_text: text("question"),
                    question_type: text("type"),
                    answer: read_answer(raw.as_deref()?),
                })
            });
        let extra = EXTRA.iter().zip(row.extra);
        Response {
            archived: archived.contains(&row.id),
            uuid: row.id,
            distinct_id: row.distinct,
            person_id: row.person,
            session_id: Some(row.session).filter(|session| !session.is_empty()),
            submitted_at: format!("{}Z", row.at.replace(' ', "T")),
            completed: row.completed == 1,
            answers: answers.collect(),
            extra: extra
                .map(|((name, _), value)| {
                    let value = Some(value).filter(|value| !value.is_empty() && value != "null");
                    ((*name).to_owned(), value)
                })
                .collect(),
        }
    };
    Ok((rows.into_iter().map(show).collect(), has_more))
}

/// All that `selection` has as CSV, or an error if that is too much. It is read in pages.
pub async fn export(
    context: &Context,
    team: TeamId,
    window: &Window,
    survey: &Survey,
    archived: &[Uuid],
    mut selection: Selection,
) -> Result<String, ApiError> {
    let _turn = clickhouse::turn(&EXPORT).await?;
    let mut out = csv_header(survey);
    let mut left = selection.limit;
    let mut size = EXPORT_PAGE;
    selection.whole = true;
    while left > 0 {
        selection.limit = size.min(left);
        let page = responses(context, team, window, survey, archived, &selection).await;
        let (page, has_more) = match page {
            Err(ApiError::Invalid {
                code: TOO_LARGE, ..
            }) if selection.limit > 1 => {
                size = (selection.limit / 4).max(1);
                continue;
            }
            page => page?,
        };
        let before = out.len();
        csv_lines(survey, &page, &mut out);
        if out.len() > MAX_CSV {
            return Err(too_large(
                "This is too much for one file. Export a shorter time.",
            ));
        }
        left -= page.len();
        // A few long texts must not make all later pages small. In the answer of the database a
        // text can take twice as much or more.
        if (out.len() - before) as u64 * 8 < MAX_ANSWER {
            size = (size * 2).min(EXPORT_PAGE);
        }
        let Some(last) = page.last().filter(|_| has_more) else {
            break;
        };
        // Not by number, since new responses can come in between.
        let at = last.submitted_at.replace('T', " ");
        selection.after = Some((at.trim_end_matches('Z').to_owned(), last.uuid));
        selection.offset = 0;
    }
    Ok(out)
}

fn csv_line(out: &mut String, cells: impl Iterator<Item = String>) {
    let cells: Vec<String> = cells.map(|text| cell(&text)).collect();
    out.push_str(&cells.join(","));
    out.push_str("\r\n");
}

/// One column for each question.
fn csv_header(survey: &Survey) -> String {
    let mut out = String::new();
    let questions = survey.questions();
    let fixed = ["submitted_at", "distinct_id", "person_id", "completed"];
    let headers = fixed.into_iter().map(str::to_owned);
    let texts = questions
        .iter()
        .map(|question| question["question"].as_str().unwrap_or_default().to_owned());
    let extra = EXTRA.iter().map(|(name, _)| (*name).to_owned());
    let ids = ["session_id".into(), "uuid".into()];
    csv_line(&mut out, headers.chain(texts).chain(extra).chain(ids));
    out
}

fn csv_lines(survey: &Survey, responses: &[Response], out: &mut String) {
    let questions = survey.questions();
    for response in responses {
        let fixed = [
            response.submitted_at.clone(),
            response.distinct_id.clone(),
            response.person_id.to_string(),
            response.completed.to_string(),
        ];
        let answers = (0..questions.len()).map(|index| {
            let mut answers = response.answers.iter();
            match answers
                .find(|answer| answer.question_index == index)
                .map(|found| &found.answer)
            {
                Some(Value::Array(choices)) => {
                    let choices: Vec<&str> = choices.iter().filter_map(Value::as_str).collect();
                    choices.join("; ")
                }
                Some(answer) => answer.as_str().unwrap_or_default().to_owned(),
                None => String::new(),
            }
        });
        let extra = EXTRA.iter().map(|(name, _)| {
            response
                .extra
                .get(*name)
                .cloned()
                .flatten()
                .unwrap_or_default()
        });
        let ids = [
            response.session_id.clone().unwrap_or_default(),
            response.uuid.to_string(),
        ];
        csv_line(
            out,
            fixed.into_iter().chain(answers).chain(extra).chain(ids),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn count(question: Value, answers: &[(&str, i64)]) -> QuestionStats {
        let mut stats = QuestionStats {
            question_id: String::new(),
            question_index: 0,
            question_text: String::new(),
            question_type: question["type"].as_str().unwrap().into(),
            response_count: 0,
            distribution: BTreeMap::new(),
            average: None,
            nps: None,
        };
        count_answers(&mut stats, &question, answers.iter().copied());
        stats
    }

    #[test]
    fn nps() {
        let question = json!({"type": "rating", "scale": 10});
        let stats = count(
            question,
            &[("10", 3), ("\"9\"", 1), ("8", 2), ("6", 1), ("0", 1)],
        );
        let nps = stats.nps.unwrap();
        assert_eq!((nps.promoters, nps.passives, nps.detractors), (4, 2, 2));
        assert_eq!(nps.score, 25.0);
        assert_eq!(stats.distribution["9"], 1);
        assert_eq!(stats.average, Some(7.625));
        let other = json!({"type": "rating", "scale": 10, "isNpsQuestion": false});
        assert!(count(other, &[("10", 1)]).nps.is_none());
        assert!(
            count(json!({"type": "rating", "scale": 5}), &[("5", 1)])
                .nps
                .is_none()
        );
    }

    #[test]
    fn choices_in_other_languages() {
        let question = json!({"type": "multiple_choice", "choices": ["Red", "Blue"],
            "translations": {"es": {"choices": ["Rojo", "Azul"]}}});
        let answers = [
            ("[\"Rojo\",\"Blue\"]", 2),
            ("[\"Red\"]", 1),
            ("[\"mine\"]", 1),
        ];
        let stats = count(question, &answers);
        let expected = [("<other>", 1), ("Blue", 2), ("Red", 3)];
        let expected = expected.map(|(name, count)| (name.to_owned(), count));
        assert_eq!(stats.distribution, BTreeMap::from(expected));
    }

    #[test]
    fn cells() {
        assert_eq!(cell("a, \"b\""), "\"a, \"\"b\"\"\"");
        for formula in ["=1+1", "  =1+1", "\u{a0}@SUM(A1)", "\t+1", "-1+1"] {
            assert_eq!(cell(formula), format!("'{formula}"));
        }
        assert_eq!(cell("\n=1"), "\"'\n=1\"");
        assert_eq!(cell("-5"), "-5");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod room {
    use app_core::testing;

    use super::*;

    #[tokio::test]
    async fn queries_wait_for_their_turn() {
        let context = testing::context();
        testing::seed(&context).await;
        let team = testing::new_team(&context).await.id;
        let window = Window::default();
        let ask = || counts(&context, team, None, &window);
        let places = ROOM.available_permits() as u32;
        let all = ROOM.acquire_many(places).await.unwrap();
        let second = std::time::Duration::from_secs(1);
        let waits = tokio::time::timeout(second, ask()).await;
        assert!(waits.is_err());
        drop(all);
        assert!(ask().await.unwrap().is_empty());
    }
}
