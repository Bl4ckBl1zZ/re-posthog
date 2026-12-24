//! Persons as a CSV file: all of them, those of a search, the members of a cohort, or those
//! behind a number of an insight.

use std::collections::HashSet;
use std::io;
use std::pin::pin;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::csv::push_line;
use app_core::error::{ApiError, ErrorBody};
use app_core::ids::{ProjectId, TeamId, UserId};
use app_core::query::{Freshness, QueryRequest};
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse as _, Response};
use bytes::Bytes;
use chrono::Utc;
use futures::{Stream, StreamExt as _, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, SemaphorePermit, mpsc};
use utoipa::IntoParams;
use uuid::Uuid;

use super::persons::{
    Cursor, FEW_IDS, PersonBody, READ, Row, in_order, page_of_all, query_for_all, with_ids,
};
use super::{query, read_stored, team};
use crate::text::clean;

/// Persons that are read at once. Large ones make it fewer.
const PAGE: usize = 500;
/// Properties with a column of their own. The rest is in the last column.
const MAX_COLUMNS: i64 = 200;
/// Exports at the same time: each holds up to 1,000,000 ids and a page of persons.
static RUNNING: Semaphore = Semaphore::const_new(2);
/// A large project over a slow line needs hours, but nobody keeps a place for ever.
const LONGEST: Duration = Duration::from_secs(6 * 60 * 60);
/// Those with an export at this moment. Each can have one.
static EXPORTING: Mutex<Option<HashSet<Whose>>> = Mutex::new(None);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Whose {
    User(UserId),
    /// With a secret key of the team.
    Team(TeamId),
}

/// The place of someone in [`EXPORTING`], until it is dropped.
struct Place(Whose);

impl Place {
    fn take(access: &TeamAccess) -> Result<Self, ApiError> {
        let whose = access
            .user_id
            .map_or(Whose::Team(access.team.id), Whose::User);
        let mut all = EXPORTING.lock().unwrap_or_else(PoisonError::into_inner);
        match all.get_or_insert_default().insert(whose) {
            true => Ok(Self(whose)),
            false => Err(ApiError::Unavailable(
                "One of your exports is still running. Try again when it is done.".into(),
            )),
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut all = EXPORTING.lock().unwrap_or_else(PoisonError::into_inner);
        all.get_or_insert_default().remove(&self.0);
    }
}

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
    /// What the file has, in this order, as a JSON list: `id`, `name`, `distinct_id`,
    /// `other_distinct_ids`, `is_identified`, `first_seen`, `properties.<name>` and
    /// `other_properties`. All of it if missing.
    columns: Option<String>,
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
    _place: Place,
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
    let mut selection = query(selection)?;
    let chosen = chosen(selection.columns.take())?;
    if selection.source.is_some() {
        let query = Scope::read("query");
        context.auth.team(&headers, team, query).await?;
    }
    let place = Place::take(&access)?;
    let running = RUNNING.try_acquire().map_err(|_| {
        ApiError::Unavailable("Two exports are running. Try again in a moment.".into())
    })?;
    let mut export = Export {
        which: which(&context, team, selection).await?,
        columns: match chosen {
            Some(columns) => columns,
            None => all_columns(&context, access.team.project_id).await?,
        },
        context,
        team,
        _place: place,
        _running: running,
    };
    // What can fail mostly fails here, when there still is an answer to give.
    let first = export.header() + &export.page().await?.unwrap_or_default();
    let rest = stream::try_unfold(export, async |mut export: Export| {
        let page = export.page().await?;
        Ok(page.map(|page| (page, export)))
    });
    let pages = stream::once(async { Ok(first) }).chain(rest);
    let name = format!("persons-{}.csv", Utc::now().format("%Y-%m-%d"));
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{name}\""),
        ),
        (header::CACHE_CONTROL, "no-store".to_owned()),
    ];
    let body = Body::from_stream(sent(team, pages, LONGEST));
    Ok((headers, body).into_response())
}

/// Reads the pages in a task of its own: a reader that has stopped reading asks for nothing
/// more, and would keep what `pages` holds. It is dropped before the reader sees the end.
///
/// A file that is not whole ends with an error. The connection breaks off then, so that nobody
/// takes it for a whole one.
fn sent(
    team: TeamId,
    pages: impl Stream<Item = Result<String, ApiError>> + Send + 'static,
    longest: Duration,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    // `None` is the end of a whole file.
    let (sender, receiver) = mpsc::channel::<Option<Bytes>>(1);
    tokio::spawn(async move {
        let send_all = async {
            let mut pages = pin!(pages);
            while let Some(page) = pages.next().await {
                match page {
                    Ok(page) => {
                        if sender.send(Some(page.into())).await.is_err() {
                            return false;
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%team, %error, "an export of persons broke off");
                        return false;
                    }
                }
            }
            true
        };
        let is_whole = tokio::select! {
            () = sender.closed() => false,
            done = tokio::time::timeout(longest, send_all) => done.unwrap_or_else(|_| {
                tracing::warn!(%team, "an export of persons took too long");
                false
            }),
        };
        if is_whole {
            let _ = sender.send(None).await;
        }
    });
    let pages = stream::unfold(Some(receiver), async |receiver| {
        let mut receiver = receiver?;
        match receiver.recv().await {
            Some(Some(page)) => Some((Ok(page), Some(receiver))),
            Some(None) => None,
            None => Some((Err(io::Error::other("the export broke off")), None)),
        }
    });
    // The compression asks once more after the end, which `unfold` answers with a panic.
    pages.fuse()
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

/// The columns that somebody wants, each once.
fn chosen(text: Option<String>) -> Result<Option<Vec<String>>, ApiError> {
    let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
        return Ok(None);
    };
    let wrong = |detail: String| ApiError::invalid("columns", detail);
    let names: Vec<String> = serde_json::from_str(&text)
        .map_err(|_| wrong("Must be a JSON list of names.".to_owned()))?;
    let mut columns: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let is_known = FIXED.contains(&name.as_str())
            || name == REST
            || name
                .strip_prefix(PROPERTY)
                .is_some_and(|key| !key.is_empty());
        if !is_known {
            return Err(wrong(format!("There is no column `{name}`.")));
        }
        if !columns.contains(&name) {
            columns.push(name);
        }
    }
    if columns.is_empty() || columns.len() as i64 > MAX_COLUMNS {
        return Err(wrong(format!("Choose 1 to {MAX_COLUMNS} columns.")));
    }
    Ok(Some(columns))
}

/// Everything, with the properties that persons have, those of the app first.
async fn all_columns(context: &Context, project: ProjectId) -> Result<Vec<String>, ApiError> {
    let names = sqlx::query_scalar(
        "SELECT name FROM property_definitions WHERE project_id = $1 AND type = 2
         GROUP BY name ORDER BY name LIKE '$%', name LIMIT $2",
    );
    let names = names.bind(project).bind(MAX_COLUMNS);
    let names: Vec<String> = names.fetch_all(&context.postgres).await?;
    let named = names.into_iter().map(|name| format!("{PROPERTY}{name}"));
    let fixed = FIXED.into_iter().map(str::to_owned);
    Ok(fixed.chain(named).chain([REST.to_owned()]).collect())
}

const PROPERTY: &str = "properties.";
/// All properties without a column of their own, as JSON.
const REST: &str = "other_properties";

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
        push_line(&mut out, self.columns.iter().map(String::as_str));
        out
    }

    fn line(&self, out: &mut String, person: PersonBody) {
        let mut ids = person.distinct_ids.into_iter();
        let first_id = ids.next().unwrap_or_default();
        let other_ids = ids.collect::<Vec<_>>().join(" ");
        let (mut properties, _) = read_stored(&person.properties);
        let mut cells: Vec<String> = Vec::with_capacity(self.columns.len());
        for name in &self.columns {
            cells.push(match name.as_str() {
                "id" => person.uuid.to_string(),
                "name" => person.name.clone(),
                "distinct_id" => first_id.clone(),
                "other_distinct_ids" => other_ids.clone(),
                "is_identified" => person.is_identified.to_string(),
                "first_seen" => person.created_at.to_rfc3339(),
                name => {
                    let key = name.strip_prefix(PROPERTY);
                    let value = key.and_then(|key| properties.remove(key));
                    value.as_ref().map_or_else(String::new, shown)
                }
            });
        }
        // Only now it is known what is left.
        if let Some(place) = self.columns.iter().position(|name| name == REST)
            && !properties.is_empty()
        {
            cells[place] = Value::from(properties).to_string();
        }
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    async fn read(pages: Vec<Result<String, ApiError>>) -> Vec<Option<Bytes>> {
        let sent = sent(TeamId(1), stream::iter(pages), LONG);
        sent.map(Result::ok).collect().await
    }

    #[tokio::test]
    async fn only_a_whole_file_ends_without_an_error() {
        let page = |text: &str| Ok(text.to_owned());
        let bytes = |text: &'static str| Some(Bytes::from(text));
        let whole = read(vec![page("a"), page("b"), page("c")]).await;
        assert_eq!(whole, [bytes("a"), bytes("b"), bytes("c")]);
        let broken = read(vec![page("a"), Err(ApiError::NotFound), page("c")]).await;
        assert_eq!(broken, [bytes("a"), None]);
    }

    /// One that breaks off must not look whole behind the compression of the server either.
    #[tokio::test]
    async fn compression_keeps_the_end_of_a_file() {
        use axum::http::Request;
        use http_body_util::BodyExt as _;
        use tower::{Layer as _, ServiceExt as _, service_fn};
        use tower_http::compression::CompressionLayer;

        for is_whole in [true, false] {
            let answer = service_fn(move |_: Request<Body>| async move {
                let mut pages = vec![Ok("line\n".repeat(20_000)), Ok("line\n".repeat(20_000))];
                if !is_whole {
                    pages.push(Err(ApiError::NotFound));
                }
                let pages = sent(TeamId(1), stream::iter(pages), LONG);
                Ok::<_, std::convert::Infallible>(Response::new(Body::from_stream(pages)))
            });
            let request = Request::builder().header("accept-encoding", "gzip");
            let request = request.body(Body::empty()).unwrap();
            let answer = CompressionLayer::new().layer(answer);
            let answer = answer.oneshot(request).await.unwrap();
            assert_eq!(answer.headers()["content-encoding"], "gzip");
            assert_eq!(answer.into_body().collect().await.is_ok(), is_whole);
        }
    }

    /// Both a reader that stops reading and one that goes away.
    #[tokio::test]
    async fn an_export_does_not_keep_its_place_for_ever() {
        let start = |longest| {
            let place = Arc::new(());
            let own = place.clone();
            let pages = stream::repeat_with(move || {
                let _held = &own;
                Ok("line\n".to_owned())
            });
            (place, Box::pin(sent(TeamId(1), pages, longest)))
        };
        let is_free = async |place: &Arc<()>| {
            for _ in 0..100 {
                if Arc::strong_count(place) == 1 {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            false
        };
        let (place, mut stuck) = start(Duration::from_millis(200));
        assert!(stuck.next().await.unwrap().is_ok());
        assert!(is_free(&place).await);
        let rest: Vec<_> = stuck.collect().await;
        assert!(rest.last().unwrap().is_err());

        let (place, mut gone) = start(LONG);
        assert!(gone.next().await.unwrap().is_ok());
        assert_eq!(Arc::strong_count(&place), 2);
        drop(gone);
        assert!(is_free(&place).await);
    }
}
