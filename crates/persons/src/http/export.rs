//! Persons as a CSV file: all of them, those of a search, the members of a cohort, or those
//! behind a number of an insight.

use app_core::auth::Scope;
use app_core::context::Context;
use app_core::csv::push_line;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{ProjectId, TeamId};
use app_core::query::{Freshness, QueryRequest};
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::{Semaphore, SemaphorePermit};
use utoipa::IntoParams;
use uuid::Uuid;

use super::persons::{
    Cursor, FEW_IDS, PersonBody, READ, Row, in_order, page_of_all, query_for_all, with_ids,
};
use super::{query, team};
use crate::text::clean;

/// Persons that are read at once. Large ones make it fewer.
const PAGE: usize = 500;
/// Properties with a column of their own. The rest is in the last column.
const MAX_COLUMNS: i64 = 200;
/// Exports at the same time: each holds up to 1,000,000 ids and a page of persons.
static RUNNING: Semaphore = Semaphore::const_new(2);

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Selection {
    /// As in the list of persons.
    search: Option<String>,
    /// Property filters as JSON, as in the list of persons. A cohort is a filter too:
    /// `[{"type": "cohort", "key": "id", "value": 5}]`.
    properties: Option<String>,
    /// The `source` of an `ActorsQuery` as JSON, for the persons behind a number of an
    /// insight. Not with the others.
    source: Option<String>,
    /// Filters of a dashboard as JSON, laid over `source`.
    filters_override: Option<String>,
}

enum Which {
    /// The last one that was written.
    All(Option<Cursor>),
    These {
        ids: Vec<Uuid>,
        next: usize,
    },
    Done,
}

struct Export {
    context: Context,
    team: TeamId,
    which: Which,
    columns: Vec<String>,
    _running: SemaphorePermit<'static>,
}

/// A file with a line for each person. At most 1,000,000 persons of a search, a cohort or an
/// insight; of all persons there is no limit.
#[utoipa::path(get, path = "/api/projects/{team_id}/persons/export",
    operation_id = "exportPersons", params(("team_id" = i64, Path), Selection),
    responses((status = 200, body = String, content_type = "text/csv"),
        (status = 400, body = ErrorBody), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 503, description = "Too many exports at once", body = ErrorBody)))]
pub(crate) async fn export(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    selection: Result<Query<Selection>, QueryRejection>,
) -> Result<Response, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, READ).await?;
    let selection = query(selection)?;
    if selection.source.is_some() {
        let query = Scope::read("query");
        context.auth.team(&headers, team, query).await?;
    }
    let running = RUNNING.try_acquire().map_err(|_| {
        ApiError::Unavailable("Two exports are running. Try again in a moment.".into())
    })?;
    let mut export = Export {
        which: which(&context, team, selection).await?,
        columns: columns(&context, access.team.project_id).await?,
        context,
        team,
        _running: running,
    };
    // What can fail mostly fails here, when there still is an answer to give.
    let first = export.header() + &export.page().await?.unwrap_or_default();
    let rest = futures::stream::try_unfold(export, async |mut export: Export| {
        match export.page().await {
            Ok(page) => Ok(page.map(|page| (Bytes::from(page), export))),
            // The connection breaks off, so that nobody takes the file for a whole one.
            Err(error) => {
                tracing::warn!(team = %export.team, %error, "an export of persons broke off");
                Err(std::io::Error::other("the export broke off"))
            }
        }
    });
    let first = futures::stream::once(async { Ok(Bytes::from(first)) });
    let name = format!("persons-{}.csv", Utc::now().format("%Y-%m-%d"));
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        ),
        (header::CACHE_CONTROL, "no-store".to_owned()),
    ];
    let body = Body::from_stream(futures::StreamExt::chain(first, rest));
    Ok((headers, body).into_response())
}

async fn which(context: &Context, team: TeamId, selection: Selection) -> Result<Which, ApiError> {
    let given = |text: Option<String>| {
        let text = text.map(|text| clean(text.trim()));
        text.filter(|text| !text.is_empty())
    };
    let (term, properties) = (given(selection.search), given(selection.properties));
    let read = |name: &'static str, text: &str| -> Result<Value, ApiError> {
        serde_json::from_str(text).map_err(|_| ApiError::invalid(name, "Must be JSON."))
    };
    let query = if let Some(source) = given(selection.source) {
        if term.is_some() || properties.is_some() {
            let detail = "Not together with a search or filters.";
            return Err(ApiError::invalid("source", detail));
        }
        let source = read("source", &source)?;
        let query = json!({"kind": "ActorsQuery", "select": ["actor"], "source": source});
        match given(selection.filters_override) {
            None => query,
            Some(over) => context.query.with_overrides(&QueryRequest {
                query,
                filters_override: Some(read("filters_override", &over)?),
                variables_override: None,
                freshness: Freshness::Recalculate,
            })?,
        }
    } else if term.is_some() || properties.is_some() {
        query_for_all(context, team, properties.as_deref(), term).await?
    } else {
        return Ok(Which::All(None));
    };
    let people = context.query.people(team, &query).await?;
    let ids = people.ids.into_iter();
    Ok(Which::These {
        ids: ids.filter_map(|id| id.parse().ok()).collect(),
        next: 0,
    })
}

/// The properties that persons have, those of the app first.
async fn columns(context: &Context, project: ProjectId) -> Result<Vec<String>, ApiError> {
    let names = sqlx::query_scalar(
        "SELECT name FROM property_definitions WHERE project_id = $1 AND type = 2
         GROUP BY name ORDER BY name LIKE '$%', name LIMIT $2",
    );
    let names = names.bind(project).bind(MAX_COLUMNS);
    Ok(names.fetch_all(&context.postgres).await?)
}

const FIXED: [&str; 6] = [
    "id",
    "name",
    "distinct_id",
    "other_distinct_ids",
    "is_identified",
    "first_seen",
];

fn shown(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

impl Export {
    fn header(&self) -> String {
        let mut out = String::new();
        let named = self.columns.iter().map(|name| format!("properties.{name}"));
        let named: Vec<String> = named.collect();
        let cells = FIXED.into_iter().chain(named.iter().map(String::as_str));
        push_line(&mut out, cells.chain(["other_properties"]));
        out
    }

    fn line(&self, out: &mut String, person: PersonBody) {
        let mut ids = person.distinct_ids.into_iter();
        let mut cells = vec![
            person.uuid.to_string(),
            person.name,
            ids.next().unwrap_or_default(),
            ids.collect::<Vec<_>>().join(" "),
            person.is_identified.to_string(),
            person.created_at.to_rfc3339(),
        ];
        let mut properties: Map<String, Value> = person.properties;
        let own = self.columns.iter().map(|name| {
            let value = properties.remove(name);
            value.as_ref().map_or_else(String::new, shown)
        });
        cells.extend(own);
        cells.push(match properties.is_empty() {
            true => String::new(),
            false => Value::Object(properties).to_string(),
        });
        push_line(out, cells.iter().map(String::as_str));
    }

    /// The next lines. None at the end.
    async fn page(&mut self) -> Result<Option<String>, ApiError> {
        let rows = self.rows().await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let mut out = String::new();
        for person in with_ids(&self.context, self.team, rows, FEW_IDS).await? {
            self.line(&mut out, person);
        }
        Ok(Some(out))
    }

    async fn rows(&mut self) -> Result<Vec<Row>, ApiError> {
        loop {
            match &mut self.which {
                Which::Done => return Ok(Vec::new()),
                Which::All(cursor) => {
                    let rows = page_of_all(&self.context, self.team, *cursor, PAGE as i64).await?;
                    let is_last = rows
                        .first()
                        .is_none_or(|row| row.found == rows.len() as i64);
                    self.which = match rows.last() {
                        Some(last) if !is_last => Which::All(Some(last.cursor())),
                        _ => Which::Done,
                    };
                    return Ok(rows);
                }
                Which::These { ids, next } => {
                    if *next >= ids.len() {
                        self.which = Which::Done;
                        continue;
                    }
                    let wanted = &ids[*next..(*next + PAGE).min(ids.len())];
                    let rows = in_order(&self.context, self.team, wanted).await?;
                    let found = rows.first().map_or(0, |row| row.found);
                    *next += match rows.last() {
                        // Some were too large for this page.
                        Some(last) if found > rows.len() as i64 => last.position as usize,
                        _ => wanted.len(),
                    };
                    // All of a page can be deleted by now.
                    if !rows.is_empty() {
                        return Ok(rows);
                    }
                }
            }
        }
    }
}
