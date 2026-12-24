use std::collections::HashMap;

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::{ApiError, ErrorBody};
use app_core::http::{Page, PageQuery};
use app_core::ids::TeamId;
use app_core::persons::Properties;
use app_core::query::{Freshness, QueryRequest};
use app_core::teams::name_of;
use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::order::{Order, first_column};
use super::{
    MAX_PAGE_BYTES, Stored, begin_search, body, is_too_slow, next, pattern, query, read_stored,
    team, too_slow, unreadable,
};
use crate::edit::{self, Also, Key, Selection, Split};
use crate::text::clean;

pub(super) const READ: Scope = Scope::read("person");
const WRITE: Scope = Scope::write("person");

/// Distinct ids that one person shows, in a list and alone.
pub(super) const FEW_IDS: i64 = 10;
const MANY_IDS: i64 = 2_500;
/// Persons per bulk deletion, and properties per change, as in PostHog.
const MAX_ITEMS: usize = 1_000;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[schema(as = Person)]
pub(crate) struct PersonBody {
    pub id: i64,
    pub uuid: Uuid,
    /// The first property of `person_display_name_properties` that the person has, by default
    /// the e-mail address, name or user name, or else a distinct id.
    pub name: String,
    /// The first ones: up to 10 in a list, and 2,500 for one person.
    pub distinct_ids: Vec<String>,
    #[schema(value_type = HashMap<String, Value>)]
    pub properties: Box<RawValue>,
    pub is_identified: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct PersonPage {
    /// Address of the next page. Null on the last one.
    pub next: Option<String>,
    /// Always null: pages only go forward.
    pub previous: Option<String>,
    pub results: Vec<PersonBody>,
}

#[derive(Debug, sqlx::FromRow)]
pub(super) struct Row {
    pub(super) id: i64,
    uuid: Uuid,
    created_at: DateTime<Utc>,
    is_identified: bool,
    properties: Stored,
    /// Rows for this page, also those that make it too large.
    #[sqlx(default)]
    pub(super) found: i64,
    /// In what was asked for, counted from 1.
    #[sqlx(default)]
    pub(super) position: i64,
}

impl Row {
    pub(super) fn cursor(&self) -> Cursor {
        Cursor::Postgres(self.created_at, self.id)
    }
}

/// Made by an SDK, like a uuid: five parts of lower case letters and digits.
fn is_anonymous(id: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    id.split('-').count() == 5 && id.split('-').all(is_part)
}

fn display_name(
    names: &[String],
    row: &Row,
    properties: &Properties,
    distinct_ids: &[String],
) -> String {
    let known = name_of(names, properties);
    let known = known.or_else(|| distinct_ids.first().cloned());
    known.unwrap_or_else(|| row.uuid.to_string())
}

pub(super) async fn with_ids(
    context: &Context,
    team: TeamId,
    rows: Vec<Row>,
    limit: i64,
) -> Result<Vec<PersonBody>, ApiError> {
    let persons: Vec<_> = rows.iter().map(|row| row.id).collect();
    let ids: Vec<(i64, String)> = sqlx::query_as(
        "SELECT person, first.distinct_id FROM unnest($2::bigint[]) AS person
         CROSS JOIN LATERAL (
             SELECT distinct_id FROM person_distinct_ids
             WHERE team_id = $1 AND person_id = person LIMIT $3
         ) AS first",
    )
    .bind(team)
    .bind(persons)
    .bind(limit)
    .fetch_all(&context.postgres)
    .await?;
    let settings = context.teams.by_id(team).await?;
    let names = settings.map_or(vec![], |team| team.person_names());
    let mut by_person: HashMap<i64, Vec<String>> = HashMap::new();
    for (person, id) in ids {
        by_person.entry(person).or_default().push(id);
    }
    let persons = rows.into_iter().map(|row| {
        let mut distinct_ids = by_person.remove(&row.id).unwrap_or_default();
        distinct_ids.sort_by_cached_key(|id| (is_anonymous(id), id.clone()));
        let (properties, text) = read_stored(&row.properties.0);
        PersonBody {
            name: display_name(&names, &row, &properties, &distinct_ids),
            id: row.id,
            uuid: row.uuid,
            distinct_ids,
            is_identified: row.is_identified,
            created_at: row.created_at,
            properties: text,
        }
    });
    Ok(persons.collect())
}

async fn one(context: &Context, team: TeamId, key: Key) -> Result<PersonBody, ApiError> {
    let (id, uuid) = match key {
        Key::Id(id) => (Some(id), None),
        Key::Uuid(uuid) => (None, Some(uuid)),
    };
    let row: Row = sqlx::query_as(
        "SELECT id, uuid, created_at, is_identified, properties FROM persons
         WHERE team_id = $1 AND (id = $2 OR uuid = $3)",
    )
    .bind(team)
    .bind(id)
    .bind(uuid)
    .fetch_one(&context.postgres)
    .await?;
    let mut persons = with_ids(context, team, vec![row], MANY_IDS).await?;
    persons.pop().ok_or(ApiError::NotFound)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Filters {
    /// Finds a whole distinct id or uuid, or a part of the e-mail address or name.
    search: Option<String>,
    /// Exactly this one.
    distinct_id: Option<String>,
    /// Exactly this address, in the property `email`.
    email: Option<String>,
    /// Property filters as JSON, in the format of insights. New persons are found by them
    /// a few seconds later.
    properties: Option<String>,
    /// Such as `created_at DESC`, which is the order if it is not given, `is_identified`,
    /// `person_display_name` or `properties.$browser DESC`. Other HogQL on the table
    /// `persons` needs the scope `query:read`. Persons without a value come last.
    order_by: Option<String>,
    /// 1 to 1,000; 100 if not given. Large persons can make a page shorter.
    limit: Option<i64>,
    /// From the address in `next`.
    #[param(value_type = Option<String>)]
    cursor: Option<Cursor>,
}

/// The last person of a page. A place that is counted would move when somebody comes or
/// goes. `created_at` can become earlier, by an older event or a merge, but not later: a
/// person can come twice, and nobody is left out.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub(super) enum Cursor {
    Postgres(DateTime<Utc>, i64),
    /// Milliseconds and uuid: its times are shorter, and it sorts uuids in its own way.
    /// The next page has to come from there too.
    ClickHouse(i64, Uuid),
    /// Persons before it, in a list with an order of its own.
    Place(u32),
}

impl std::fmt::Display for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Postgres(at, id) => write!(f, "{}_{id}", at.timestamp_micros()),
            Self::ClickHouse(at, id) => write!(f, "{at}_{id}"),
            Self::Place(place) => write!(f, "place_{place}"),
        }
    }
}

impl TryFrom<String> for Cursor {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        // The first time that Postgres knows, in the year 4714 BC.
        const FIRST: i64 = -210_866_803_200_000_000;
        let parse = || {
            let (at, id) = text.split_once('_')?;
            if at == "place" {
                return Some(Self::Place(id.parse().ok()?));
            }
            let at = at.parse().ok()?;
            if let Ok(id) = id.parse() {
                let at = DateTime::from_timestamp_micros(at).filter(|_| at >= FIRST)?;
                return Some(Self::Postgres(at, id));
            }
            Some(Self::ClickHouse(at, id.parse().ok()?))
        };
        parse().ok_or("not a cursor")
    }
}

/// Persons with these filters, and with the term if there is one.
const MATCHES: &str = "{filters} AND ({all} OR toString(id) = {named} \
    OR properties.email ILIKE {pattern} OR properties.name ILIKE {pattern})";

/// What a query with [`MATCHES`] needs, still without its text.
async fn filter_query(
    context: &Context,
    team: TeamId,
    properties: &str,
    term: &Option<String>,
) -> Result<Value, ApiError> {
    let properties: Value = serde_json::from_str(properties)
        .map_err(|_| ApiError::invalid("properties", "Must be JSON."))?;
    // ClickHouse persons have no distinct ids.
    let named: Option<Uuid> = sqlx::query_scalar(
        "SELECT p.uuid FROM person_distinct_ids d
         JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id
         WHERE d.team_id = $1 AND d.distinct_id = $2",
    )
    .bind(team)
    .bind(term)
    .fetch_optional(&context.postgres)
    .await?;
    let named = named.map(|uuid| uuid.to_string()).or_else(|| term.clone());
    Ok(json!({
        "kind": "HogQLQuery", "filters": {"properties": properties},
        "values": {"all": term.is_none(), "named": named.unwrap_or_default(),
            "pattern": pattern(term.as_deref().unwrap_or_default())},
    }))
}

/// Persons that ClickHouse finds with property filters, newest first, and where the next
/// page begins if there are more.
async fn filtered(
    context: &Context,
    team: TeamId,
    properties: &str,
    term: &Option<String>,
    limit: i64,
    after: Option<(i64, Uuid)>,
) -> Result<(Vec<Row>, Option<Cursor>), ApiError> {
    let mut query = filter_query(context, team, properties, term).await?;
    let mut rest = "";
    if let Some((at, id)) = after {
        rest = "AND (toUnixTimestamp64Milli(created_at) < {at}
             OR toUnixTimestamp64Milli(created_at) = {at} AND id < toUUID({id}))";
        query["values"]["at"] = at.into();
        query["values"]["id"] = id.to_string().into();
    }
    query["query"] = format!(
        "SELECT toString(id), toString(toUnixTimestamp64Milli(created_at)) FROM persons
         WHERE {MATCHES} {rest} ORDER BY created_at DESC, id DESC LIMIT {}",
        limit + 1
    )
    .into();
    let request = QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = context.query.run(team, request).await?;
    let ids = answer.results.as_array().into_iter().flatten();
    let ids = ids.filter_map(|row| {
        let id: Uuid = row[0].as_str()?.parse().ok()?;
        let at: i64 = row[1].as_str()?.parse().ok()?;
        Some((id, at))
    });
    let (mut ids, times): (Vec<_>, Vec<_>) = ids.unzip();
    let has_more = ids.len() as i64 > limit;
    ids.truncate(limit as usize);
    let rows = in_order(context, team, &ids).await?;
    let is_cut = rows
        .first()
        .is_some_and(|row| row.found > rows.len() as i64);
    let last = match rows.last() {
        Some(last) if is_cut => Some(last.position as usize),
        _ => has_more.then_some(ids.len()),
    };
    let next = last.map(|last| Cursor::ClickHouse(times[last - 1], ids[last - 1]));
    Ok((rows, next))
}

/// Persons in another order than newest first. Each page sorts them all again, which
/// reads only the columns that the order needs.
async fn sorted(
    context: &Context,
    team: TeamId,
    properties: &str,
    term: &Option<String>,
    limit: i64,
    (order, place): (&Order, u32),
) -> Result<(Vec<Row>, Option<Cursor>), ApiError> {
    let mut query = filter_query(context, team, properties, term).await?;
    query["query"] = format!(
        "SELECT toString(id) FROM persons WHERE {MATCHES} ORDER BY {} LIMIT {} OFFSET {place}",
        order.clause("id"),
        limit + 1
    )
    .into();
    let request = QueryRequest {
        query,
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = context.query.run(team, request).await?;
    let ids = first_column(&answer.results);
    let mut ids: Vec<Uuid> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    let has_more = ids.len() as i64 > limit;
    ids.truncate(limit as usize);
    let rows = in_order(context, team, &ids).await?;
    let is_cut = rows
        .first()
        .is_some_and(|row| row.found > rows.len() as i64);
    let shown = match rows.last() {
        Some(last) if is_cut => Some(last.position),
        _ => has_more.then_some(ids.len() as i64),
    };
    let shown = shown.and_then(|shown| u32::try_from(shown).ok());
    Ok((
        rows,
        shown.map(|shown| Cursor::Place(place.saturating_add(shown))),
    ))
}

/// These persons, as many of the first ones as fit into an answer.
pub(super) async fn in_order(
    context: &Context,
    team: TeamId,
    uuids: &[Uuid],
) -> Result<Vec<Row>, ApiError> {
    let rows = sqlx::query_as(
        "SELECT * FROM (
             SELECT *, count(*) OVER () AS found,
                 sum(octet_length(properties::text)) OVER (ORDER BY position) AS total
             FROM (
                 SELECT id, uuid, created_at, is_identified, properties, position
                 FROM unnest($2::uuid[]) WITH ORDINALITY AS wanted (uuid, position)
                 JOIN persons USING (uuid) WHERE team_id = $1
             ) AS found
         ) AS page
         WHERE total <= $3 OR total = octet_length(properties::text) ORDER BY position",
    );
    let rows = rows.bind(team).bind(uuids).bind(MAX_PAGE_BYTES);
    Ok(rows.fetch_all(&context.postgres).await?)
}

/// Ways to search for a part of a name or address, each until its time is up. The index
/// is fast if few persons have the term. Otherwise the newest persons with it are found
/// soon by reading them in order.
const BY_INDEX: &str = begin_search!("300ms");
const NEWEST_FIRST: &str = begin_search!("500ms", "enable_bitmapscan = off", "enable_sort = off");
const PATIENT: &str = begin_search!("20s");

/// The index has groups of three letters or digits.
fn has_index(term: &str) -> bool {
    let mut words = term.split(|c: char| !c.is_alphanumeric());
    words.any(|word| word.chars().count() >= 3)
}

/// What to try, one after the other. `is_last`: nothing else can answer after these.
fn ways(term: Option<&str>, is_last: bool) -> Vec<&'static str> {
    let mut ways = vec![];
    if term.is_some_and(has_index) {
        ways.push(BY_INDEX);
    }
    if term.is_some() {
        ways.push(NEWEST_FIRST);
    }
    if is_last {
        ways.push(PATIENT);
    }
    ways
}

/// One row more than `limit`, if there is one.
async fn search(
    context: &Context,
    begin: &'static str,
    team: TeamId,
    limit: i64,
    (filters, term, email, distinct_id): (
        &Filters,
        &Option<String>,
        &Option<String>,
        &Option<String>,
    ),
) -> Result<Vec<Row>, sqlx::Error> {
    let after = match filters.cursor {
        Some(Cursor::Postgres(at, id)) => Some((at, id)),
        _ => None,
    };
    let mut transaction = context.postgres.begin_with(begin).await?;
    // The column `search` has the address and the name, for its index.
    let rows = sqlx::query_as(
        "SELECT * FROM (
             SELECT *, count(*) OVER () AS found, row_number() OVER newest AS position,
                 sum(octet_length(properties::text)) OVER newest AS total
             FROM (
         SELECT id, uuid, created_at, is_identified, properties FROM persons
         WHERE team_id = $1 AND ($2::bigint IS NULL OR (created_at, id) < ($11, $2))
             AND ($3::text IS NULL OR id = (SELECT person_id FROM person_distinct_ids
                 WHERE team_id = $1 AND distinct_id = $3))
             AND ($4::text IS NULL OR properties->>'email' = $4 AND search ILIKE $10)
             AND ($5::text IS NULL OR uuid = $6
                 OR id = (SELECT person_id FROM person_distinct_ids
                     WHERE team_id = $1 AND distinct_id = $5)
                 OR search ILIKE $7
                     AND (properties->>'email' ILIKE $7 OR properties->>'name' ILIKE $7))
         ORDER BY created_at DESC, id DESC LIMIT $8
             ) AS found WINDOW newest AS (ORDER BY created_at DESC, id DESC)
         ) AS page
         WHERE total <= $9 OR position = 1 ORDER BY position",
    )
    .bind(team)
    .bind(after.map(|(_, id)| id))
    .bind(distinct_id)
    .bind(email)
    .bind(term)
    .bind(term.as_ref().and_then(|term| term.parse::<Uuid>().ok()))
    .bind(term.as_deref().map(pattern))
    .bind(limit + 1)
    .bind(MAX_PAGE_BYTES)
    .bind(email.as_deref().map(pattern))
    .bind(after.map(|(at, _)| at))
    .fetch_all(&mut *transaction)
    .await?;
    transaction.rollback().await?;
    Ok(rows)
}

/// Those who were seen first most recently come first.
#[utoipa::path(get, path = "/api/projects/{team_id}/persons", operation_id = "listPersons",
    params(("team_id" = i64, Path), Filters),
    responses((status = 200, body = PersonPage), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "The search took too long", body = ErrorBody)))]
pub(crate) async fn list(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    filters: Result<Query<Filters>, QueryRejection>,
) -> Result<Json<PersonPage>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, READ).await?;
    let filters = query(filters)?;
    let limit = filters.limit.unwrap_or(100);
    if !(1..=1_000).contains(&limit) {
        return Err(ApiError::invalid("limit", "Must be between 1 and 1000."));
    }
    let given = |text: &Option<String>| {
        let text = text
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        text.map(clean)
    };
    let (term, email) = (given(&filters.search), given(&filters.email));
    let distinct_id = filters
        .distinct_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(clean);

    // Postgres is slow at some terms, such as two letters that nobody has. ClickHouse
    // reads only the properties.
    let is_plain = filters.properties.is_none() && email.is_none() && distinct_id.is_none();
    let mut properties = given(&filters.properties);
    let order = given(&filters.order_by);
    let order = order.map(|text| {
        let columns = ["id", "created_at", "is_identified"];
        Order::parse(&text, &columns, &access.team.person_names()).map(|order| (text, order))
    });
    if let Some((text, order)) = order.transpose()?
        && !order.is_newest_first()
    {
        if !order.is_plain {
            let scope = Scope::read("query");
            context.auth.team(&headers, team, scope).await?;
        }
        let place = match filters.cursor {
            None => 0,
            Some(Cursor::Place(place)) => place,
            Some(_) => return Err(ApiError::invalid("cursor", "Belongs to another list.")),
        };
        let wanted = properties.as_deref().unwrap_or("[]");
        let term = term.or(email).or(distinct_id);
        let (rows, last) = sorted(&context, team, wanted, &term, limit, (&order, place)).await?;
        let params = [
            ("search", term),
            ("properties", properties),
            ("order_by", Some(text)),
            ("limit", Some(limit.to_string())),
            ("cursor", last.map(|last| last.to_string())),
        ];
        let path = format!("/api/projects/{team}/persons");
        return Ok(Json(PersonPage {
            next: last.is_some().then(|| next(&context, &path, &params)),
            previous: None,
            results: with_ids(&context, team, rows, FEW_IDS).await?,
        }));
    }
    let after = match filters.cursor {
        Some(Cursor::ClickHouse(at, id)) if is_plain || properties.is_some() => Some((at, id)),
        Some(Cursor::Postgres(..)) if properties.is_none() => None,
        None => None,
        Some(_) => return Err(ApiError::invalid("cursor", "Belongs to another list.")),
    };
    if after.is_some() && properties.is_none() {
        properties = Some("[]".into());
    }
    let mut rows = vec![];
    if properties.is_none() {
        // Not in the middle of a list: the two have different cursors.
        let can_ask_clickhouse = is_plain && term.is_some() && filters.cursor.is_none();
        let ways = ways(term.as_deref(), !can_ask_clickhouse);
        for (index, begin) in ways.iter().copied().enumerate() {
            let is_last = index + 1 == ways.len();
            let wanted = (&filters, &term, &email, &distinct_id);
            match search(&context, begin, team, limit, wanted).await {
                Ok(found) => {
                    rows = found;
                    break;
                }
                Err(error) if is_too_slow(&error) && !is_last => {}
                Err(error) if is_too_slow(&error) && can_ask_clickhouse => {
                    properties = Some("[]".into());
                }
                Err(error) => return Err(too_slow(error)),
            }
        }
    }
    if let Some(properties) = properties {
        let term = term.or(email).or(distinct_id);
        let (rows, last) = filtered(&context, team, &properties, &term, limit, after).await?;
        let params = [
            ("search", term),
            ("properties", (!is_plain).then_some(properties)),
            ("limit", Some(limit.to_string())),
            ("cursor", last.map(|last| last.to_string())),
        ];
        let path = format!("/api/projects/{team}/persons");
        return Ok(Json(PersonPage {
            next: last.is_some().then(|| next(&context, &path, &params)),
            previous: None,
            results: with_ids(&context, team, rows, FEW_IDS).await?,
        }));
    }
    rows.truncate(limit as usize);
    let has_more = rows
        .first()
        .is_some_and(|row| row.found > rows.len() as i64);
    let last = rows.last().filter(|_| has_more);
    let next = last.map(|last| {
        let params = [
            ("search", term),
            ("distinct_id", distinct_id),
            ("email", email),
            ("limit", Some(limit.to_string())),
            ("cursor", Some(last.cursor().to_string())),
        ];
        next(&context, &format!("/api/projects/{team}/persons"), &params)
    });
    Ok(Json(PersonPage {
        next,
        previous: None,
        results: with_ids(&context, team, rows, FEW_IDS).await?,
    }))
}

/// One person, by uuid or id.
#[utoipa::path(get, path = "/api/projects/{team_id}/persons/{id}", operation_id = "getPerson",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id")),
    responses((status = 200, body = PersonBody), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(crate) async fn read(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
) -> Result<Json<PersonBody>, ApiError> {
    let team = team(&team_id)?;
    context.auth.team(&headers, team, READ).await?;
    Ok(Json(one(&context, team, Key::parse(&id)?).await?))
}

async fn change(
    context: &Context,
    access: &TeamAccess,
    key: Key,
    set: Properties,
    unset: Vec<String>,
) -> Result<Json<PersonBody>, ApiError> {
    let attr = if unset.is_empty() {
        "properties"
    } else {
        "$unset"
    };
    let count = set.len().max(unset.len());
    if !(1..=MAX_ITEMS).contains(&count) {
        return Err(ApiError::invalid(attr, "Must be 1 to 1000 properties."));
    }
    let id = edit::set_properties(context, access, key, set, unset).await?;
    Ok(Json(one(context, access.team.id, Key::Id(id)).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct PersonUpdate {
    /// Only these are set. The others stay.
    #[schema(value_type = HashMap<String, Value>)]
    properties: Properties,
}

/// Sets properties. The answer already has them.
#[utoipa::path(patch, path = "/api/projects/{team_id}/persons/{id}",
    operation_id = "updatePerson",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id")),
    request_body = PersonUpdate,
    responses((status = 200, body = PersonBody), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn update(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
    update: Result<Json<PersonUpdate>, JsonRejection>,
) -> Result<Json<PersonBody>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let update = body(update)?;
    change(
        &context,
        &access,
        Key::parse(&id)?,
        update.properties,
        vec![],
    )
    .await
}

/// Either `key` and `value`, or `properties`.
#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct PropertyUpdate {
    key: Option<String>,
    /// Any JSON value.
    #[serde(default, deserialize_with = "present")]
    value: Option<Value>,
    #[schema(value_type = Option<HashMap<String, Value>>)]
    properties: Option<Properties>,
}

/// Tells null from nothing.
fn present<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(from).map(Some)
}

/// Sets one property or several.
#[utoipa::path(post, path = "/api/projects/{team_id}/persons/{id}/update_property",
    operation_id = "updatePersonProperty",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id")),
    request_body = PropertyUpdate,
    responses((status = 200, body = PersonBody), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn update_property(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
    update: Result<Json<PropertyUpdate>, JsonRejection>,
) -> Result<Json<PersonBody>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let update = body(update)?;
    let set = match update.properties {
        Some(properties) => properties,
        None => {
            let missing = |attr| ApiError::invalid(attr, "This field is required.");
            let key = update.key.ok_or_else(|| missing("key"))?;
            let value = update.value.ok_or_else(|| missing("value"))?;
            Properties::from_iter([(key, value)])
        }
    };
    change(&context, &access, Key::parse(&id)?, set, vec![]).await
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(untagged)]
pub(crate) enum Keys {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct PropertyDeletion {
    /// The key, or several.
    #[serde(rename = "$unset")]
    pub unset: Keys,
}

/// Removes properties. Keys that the person does not have are ignored.
#[utoipa::path(post, path = "/api/projects/{team_id}/persons/{id}/delete_property",
    operation_id = "deletePersonProperty",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id")),
    request_body = PropertyDeletion,
    responses((status = 200, body = PersonBody), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn delete_property(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
    deletion: Result<Json<PropertyDeletion>, JsonRejection>,
) -> Result<Json<PersonBody>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let keys = match body(deletion)?.unset {
        Keys::One(key) => vec![key],
        Keys::Many(keys) => keys,
    };
    change(&context, &access, Key::parse(&id)?, Properties::new(), keys).await
}

/// PostHog looks only at whether these parameters are there. We also take a no.
fn is_set(params: &HashMap<String, String>, name: &str) -> bool {
    let value = params.get(name);
    value.is_some_and(|value| !matches!(value.to_lowercase().as_str(), "false" | "0"))
}

fn unsupported(name: &str) -> ApiError {
    // Never ignored: the caller would think that it was done.
    ApiError::invalid(name, "Not supported.")
}

/// Deletes a person. Its distinct ids can come back later with a new one.
#[utoipa::path(delete, path = "/api/projects/{team_id}/persons/{id}",
    operation_id = "deletePerson",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id"),
        ("delete_events" = Option<bool>, Query,
            description = "Also delete the events up to now, in the background"),
        ("delete_recordings" = Option<bool>, Query,
            description = "Also delete the recordings up to now, in the background")),
    responses((status = 202, description = "The person is gone"),
        (status = 400, body = ErrorBody), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn delete(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
    params: Result<Query<HashMap<String, String>>, QueryRejection>,
) -> Result<StatusCode, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let params = query(params)?;
    if is_set(&params, "keep_person") {
        return Err(unsupported("keep_person"));
    }
    let person = Selection::Keys(vec![Key::parse(&id)?]);
    let also = Also {
        events: is_set(&params, "delete_events"),
        recordings: is_set(&params, "delete_recordings"),
    };
    match edit::delete(&context, &access, person, also).await? {
        0 => Err(ApiError::NotFound),
        _ => Ok(StatusCode::ACCEPTED),
    }
}

/// Either `ids` or `distinct_ids`, at most 1,000.
#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct BulkDeletion {
    /// Uuids or ids of persons.
    #[schema(value_type = Option<Vec<String>>)]
    ids: Option<Vec<Value>>,
    distinct_ids: Option<Vec<String>>,
    /// Also delete the events up to now, in the background.
    #[serde(default)]
    delete_events: bool,
    /// Also delete the recordings up to now, in the background.
    #[serde(default)]
    delete_recordings: bool,
    #[serde(default)]
    #[schema(ignore)]
    keep_person: bool,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct BulkDeletionResult {
    pub persons_found: usize,
    pub persons_deleted: usize,
    pub events_queued_for_deletion: bool,
    pub recordings_queued_for_deletion: bool,
}

/// Deletes many persons at once. Unknown ones are ignored.
#[utoipa::path(post, path = "/api/projects/{team_id}/persons/bulk_delete",
    operation_id = "deletePersons", params(("team_id" = i64, Path)),
    request_body = BulkDeletion,
    responses((status = 202, body = BulkDeletionResult), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn bulk_delete(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    deletion: Result<Json<BulkDeletion>, JsonRejection>,
) -> Result<(StatusCode, Json<BulkDeletionResult>), ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let deletion = body(deletion)?;
    if deletion.keep_person {
        return Err(unsupported("keep_person"));
    }
    let selection = match (deletion.ids, deletion.distinct_ids) {
        (Some(ids), None) => {
            let keys = ids.iter().map(|id| {
                let id = id.as_str().map_or_else(|| id.to_string(), str::to_owned);
                Key::parse(&id).map_err(|_| ApiError::invalid("ids", "Must be uuids or ids."))
            });
            Selection::Keys(keys.collect::<Result<_, _>>()?)
        }
        (None, Some(ids)) => Selection::DistinctIds(ids),
        _ => return Err(unreadable("Give either `ids` or `distinct_ids`.")),
    };
    let count = match &selection {
        Selection::Keys(keys) => keys.len(),
        Selection::DistinctIds(ids) => ids.len(),
    };
    if !(1..=MAX_ITEMS).contains(&count) {
        return Err(unreadable("Give 1 to 1000 persons."));
    }
    let also = Also {
        events: deletion.delete_events,
        recordings: deletion.delete_recordings,
    };
    let deleted = edit::delete(&context, &access, selection, also).await?;
    let result = BulkDeletionResult {
        persons_found: deleted,
        persons_deleted: deleted,
        events_queued_for_deletion: also.events && deleted > 0,
        recordings_queued_for_deletion: also.recordings && deleted > 0,
    };
    Ok((StatusCode::ACCEPTED, Json(result)))
}

/// At most this many persons at once. PostHog too leaves out the others.
const MAX_BATCH: usize = 200;

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct DistinctIds {
    /// The first 200 count.
    #[serde(default)]
    distinct_ids: Vec<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct Uuids {
    /// The first 200 count.
    #[serde(default)]
    uuids: Vec<Uuid>,
}

/// Persons by what was asked for. Unknown ones are missing.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct PersonsByKey {
    results: HashMap<String, PersonBody>,
    /// These exist, but the answer would be too large with them. Ask for them alone.
    left_out: Vec<String>,
}

/// The persons of many distinct ids.
#[utoipa::path(post, path = "/api/projects/{team_id}/persons/batch_by_distinct_ids",
    operation_id = "getPersonsByDistinctIds", params(("team_id" = i64, Path)),
    request_body = DistinctIds,
    responses((status = 200, body = PersonsByKey), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn by_distinct_ids(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    wanted: Result<Json<DistinctIds>, JsonRejection>,
) -> Result<Json<PersonsByKey>, ApiError> {
    let team = team(&team_id)?;
    context.auth.team(&headers, team, READ).await?;
    let ids = body(wanted)?.distinct_ids;
    let ids: Vec<String> = ids.iter().take(MAX_BATCH).map(|id| clean(id)).collect();
    let owners: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT d.distinct_id, p.uuid FROM person_distinct_ids d
         JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id
         WHERE d.team_id = $1 AND d.distinct_id = ANY($2)",
    )
    .bind(team)
    .bind(ids)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(by_key(&context, team, owners).await?))
}

/// Many persons at once.
#[utoipa::path(post, path = "/api/projects/{team_id}/persons/batch_by_uuids",
    operation_id = "getPersonsByUuids", params(("team_id" = i64, Path)),
    request_body = Uuids,
    responses((status = 200, body = PersonsByKey), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn by_uuids(
    State(context): State<Context>,
    headers: HeaderMap,
    Path(team_id): Path<String>,
    wanted: Result<Json<Uuids>, JsonRejection>,
) -> Result<Json<PersonsByKey>, ApiError> {
    let team = team(&team_id)?;
    context.auth.team(&headers, team, READ).await?;
    let mut uuids = body(wanted)?.uuids;
    uuids.truncate(MAX_BATCH);
    let known: Vec<Uuid> =
        sqlx::query_scalar("SELECT uuid FROM persons WHERE team_id = $1 AND uuid = ANY($2)")
            .bind(team)
            .bind(uuids)
            .fetch_all(&context.postgres)
            .await?;
    let wanted = known.into_iter().map(|uuid| (uuid.to_string(), uuid));
    Ok(Json(by_key(&context, team, wanted.collect()).await?))
}

async fn by_key(
    context: &Context,
    team: TeamId,
    wanted: Vec<(String, Uuid)>,
) -> Result<PersonsByKey, ApiError> {
    // One for each key, because the answer repeats a person that has several of them.
    let uuids: Vec<_> = wanted.iter().map(|(_, uuid)| *uuid).collect();
    let rows = in_order(context, team, &uuids).await?;
    let positions: Vec<_> = rows.iter().map(|row| row.position).collect();
    let persons = with_ids(context, team, rows, FEW_IDS).await?;
    let mut persons: HashMap<_, _> = positions.into_iter().zip(persons).collect();
    let mut answer = PersonsByKey {
        results: HashMap::new(),
        left_out: vec![],
    };
    for (position, (key, _)) in (1..).zip(wanted) {
        match persons.remove(&position) {
            Some(person) => {
                answer.results.insert(key, person);
            }
            None => answer.left_out.push(key),
        }
    }
    Ok(answer)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeletionFilter {
    /// `pending`, `completed` or `all`, which is the default.
    status: Option<String>,
    /// Only of this person.
    person_uuid: Option<Uuid>,
    limit: Option<i64>,
    offset: Option<i64>,
}

/// A person whose events someone asked to delete.
#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
#[schema(as = PersonDeletion)]
pub(crate) struct Deletion {
    person_uuid: Uuid,
    created_at: DateTime<Utc>,
    /// `pending` or `completed`.
    status: String,
    /// When the events were gone.
    delete_verified_at: Option<DateTime<Utc>>,
}

/// How far the deletion of events is, newest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/persons/deletion_status",
    operation_id = "listPersonDeletions", params(("team_id" = i64, Path), DeletionFilter),
    responses((status = 200, body = Page<Deletion>), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody)))]
pub(crate) async fn deletions(
    State(context): State<Context>,
    headers: HeaderMap,
    uri: Uri,
    Path(team_id): Path<String>,
    filter: Result<Query<DeletionFilter>, QueryRejection>,
) -> Result<Json<Page<Deletion>>, ApiError> {
    let team = team(&team_id)?;
    context.auth.team(&headers, team, READ).await?;
    let filter = query(filter)?;
    let is_done = match filter.status.as_deref() {
        None | Some("" | "all") => None,
        Some("pending") => Some(false),
        Some("completed") => Some(true),
        Some(_) => {
            let detail = "Must be `pending`, `completed` or `all`.";
            return Err(ApiError::invalid("status", detail));
        }
    };
    let page = PageQuery::new(filter.limit, filter.offset)?;
    let count = sqlx::query_scalar(
        "SELECT count(*) FROM person_deletions WHERE team_id = $1 AND delete_events
             AND ($2::boolean IS NULL OR (events_deleted_at IS NOT NULL) = $2)
             AND ($3::uuid IS NULL OR person_uuid = $3)",
    );
    let count = count.bind(team).bind(is_done).bind(filter.person_uuid);
    let count = count.fetch_one(&context.postgres).await?;
    let rows = sqlx::query_as(
        "SELECT person_uuid, requested_at AS created_at, events_deleted_at AS delete_verified_at,
             CASE WHEN events_deleted_at IS NULL THEN 'pending' ELSE 'completed' END AS status
         FROM person_deletions WHERE team_id = $1 AND delete_events
             AND ($2::boolean IS NULL OR (events_deleted_at IS NOT NULL) = $2)
             AND ($3::uuid IS NULL OR person_uuid = $3)
         ORDER BY requested_at DESC, person_uuid LIMIT $4 OFFSET $5",
    );
    let rows = rows.bind(team).bind(is_done).bind(filter.person_uuid);
    let rows = rows.bind(page.limit).bind(page.offset);
    let rows = rows.fetch_all(&context.postgres).await?;
    Ok(Json(page.answer(&context, &uri, count, rows)))
}

/// Give one of the two, or none to keep only one distinct id.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub(crate) struct PersonSplit {
    /// Keeps this one, and gives all others persons of their own.
    main_distinct_id: Option<String>,
    /// Gives only these persons of their own. One call splits off at most 10,000.
    distinct_ids_to_split: Option<Vec<String>>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct Success {
    pub success: bool,
}

/// Undoes merges: distinct ids get persons of their own, without properties. Their
/// events move with them.
#[utoipa::path(post, path = "/api/projects/{team_id}/persons/{id}/split",
    operation_id = "splitPerson",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id")),
    request_body = PersonSplit,
    responses((status = 201, body = Success), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn split(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
    split: Result<Json<PersonSplit>, JsonRejection>,
) -> Result<(StatusCode, Json<Success>), ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let split = body(split)?;
    let main = split.main_distinct_id.filter(|id| !id.is_empty());
    let split = match (main, split.distinct_ids_to_split) {
        (Some(_), Some(_)) => return Err(unreadable("Give only one of the two.")),
        (_, Some(ids)) if ids.is_empty() => {
            return Err(ApiError::invalid(
                "distinct_ids_to_split",
                "Must not be empty.",
            ));
        }
        (_, Some(ids)) => Split::These(ids),
        (main, None) => Split::AllBut(main),
    };
    edit::split(&context, &access, Key::parse(&id)?, split).await?;
    Ok((StatusCode::CREATED, Json(Success { success: true })))
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct PersonMerge {
    /// Uuids of the persons that go into this one. At most 100.
    ids: Vec<Uuid>,
}

/// Merges other persons into this one. It gets their distinct ids and events, and those
/// of their properties that it does not have. `split` undoes it, but without the
/// properties.
#[utoipa::path(post, path = "/api/projects/{team_id}/persons/{id}/merge",
    operation_id = "mergePersons",
    params(("team_id" = i64, Path), ("id" = Uuid, Path)),
    request_body = PersonMerge,
    responses((status = 200, body = PersonBody), (status = 400, body = ErrorBody),
        (status = 401, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 503, description = "Try again", body = ErrorBody)))]
pub(crate) async fn merge(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
    merge: Result<Json<PersonMerge>, JsonRejection>,
) -> Result<Json<PersonBody>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, WRITE).await?;
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let mut ids = body(merge)?.ids;
    ids.sort();
    ids.dedup();
    if !(1..=edit::MAX_MERGE).contains(&ids.len()) || ids.contains(&id) {
        return Err(ApiError::invalid("ids", "Give 1 to 100 other persons."));
    }
    let id = edit::merge(&context, &access, id, &ids).await?;
    Ok(Json(one(&context, team, Key::Id(id)).await?))
}

#[derive(Debug, Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub(crate) struct PersonCohort {
    pub id: i64,
    pub name: String,
    pub is_static: bool,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct PersonCohorts {
    pub results: Vec<PersonCohort>,
}

/// The cohorts that a person is in, as of their last calculation.
#[utoipa::path(get, path = "/api/projects/{team_id}/persons/{id}/cohorts",
    operation_id = "listPersonCohorts",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id")),
    responses((status = 200, body = PersonCohorts), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(crate) async fn cohorts(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
) -> Result<Json<PersonCohorts>, ApiError> {
    let team = team(&team_id)?;
    let access = context.auth.team(&headers, team, READ).await?;
    let scope = Scope::read("cohort");
    context.auth.team(&headers, team, scope).await?;
    let person = one(&context, team, Key::parse(&id)?).await?;
    #[derive(Deserialize)]
    struct Member {
        cohort_id: i64,
        version: i64,
    }
    let members: Vec<Member> = context
        .clickhouse
        .statement(
            "SELECT cohort_id, toInt64(version) AS version FROM cohort_members
             WHERE team_id = {team:Int64} AND person_id = {person:UUID}
             ORDER BY version DESC LIMIT 10000",
        )
        .param("team", team)
        .param("person", person.uuid)
        .setting("output_format_json_quote_64bit_integers", 0)
        .rows()
        .await
        .map_err(ApiError::internal)?;
    let (ids, versions): (Vec<_>, Vec<_>) =
        members.iter().map(|m| (m.cohort_id, m.version)).unzip();
    let results = sqlx::query_as(
        "SELECT c.id, c.name, c.is_static FROM cohorts c
         WHERE c.project_id = $1 AND c.deleted_at IS NULL AND (
             c.is_static AND EXISTS (SELECT FROM static_cohort_members m
                 WHERE m.cohort_id = c.id AND m.team_id = $2 AND m.person_uuid = $3)
             OR NOT c.is_static AND EXISTS (SELECT FROM cohort_calculations k
                 JOIN unnest($4::bigint[], $5::bigint[]) AS m (id, version)
                     ON m.id = k.cohort_id AND m.version = k.version
                 WHERE k.cohort_id = c.id AND k.team_id = $2))
         ORDER BY lower(c.name), c.id",
    )
    .bind(access.team.project_id)
    .bind(team)
    .bind(person.uuid)
    .bind(ids)
    .bind(versions)
    .fetch_all(&context.postgres)
    .await?;
    Ok(Json(PersonCohorts { results }))
}

/// All persons, newest first, from the one before `cursor`. A page is as large as memory
/// allows, and `found` tells whether there are more.
pub(super) async fn page_of_all(
    context: &Context,
    team: TeamId,
    cursor: Option<Cursor>,
    limit: i64,
) -> Result<Vec<Row>, ApiError> {
    let filters = Filters {
        search: None,
        distinct_id: None,
        email: None,
        properties: None,
        order_by: None,
        limit: None,
        cursor,
    };
    let nothing = (&filters, &None, &None, &None);
    let mut rows = search(context, PATIENT, team, limit, nothing)
        .await
        .map_err(too_slow)?;
    rows.truncate(limit as usize);
    Ok(rows)
}

/// The query of [`filtered`] for all persons at once.
pub(super) async fn query_for_all(
    context: &Context,
    team: TeamId,
    properties: Option<&str>,
    term: Option<String>,
) -> Result<Value, ApiError> {
    let properties = properties.unwrap_or("[]");
    let mut query = filter_query(context, team, properties, &term).await?;
    query["query"] = format!("SELECT id FROM persons WHERE {MATCHES}").into();
    Ok(query)
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct PersonGroup {
    pub group_type_index: i16,
    pub group_key: String,
    /// The property `name`, or else the key.
    pub name: String,
    /// The last event of the person with this group.
    pub last_seen: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub(crate) struct PersonGroups {
    pub results: Vec<PersonGroup>,
}

/// Combinations of groups in the events of one person.
const MAX_COMBINATIONS: usize = 1_000;

/// The groups in the events of a person in the last 90 days, the latest first.
#[utoipa::path(get, path = "/api/projects/{team_id}/persons/{id}/groups",
    operation_id = "listPersonGroups",
    params(("team_id" = i64, Path), ("id" = String, Path, description = "Uuid or id")),
    responses((status = 200, body = PersonGroups), (status = 401, body = ErrorBody),
        (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(crate) async fn groups(
    State(context): State<Context>,
    headers: HeaderMap,
    Path((team_id, id)): Path<(String, String)>,
) -> Result<Json<PersonGroups>, ApiError> {
    let team = team(&team_id)?;
    context.auth.team(&headers, team, READ).await?;
    context
        .auth
        .team(&headers, team, Scope::read("group"))
        .await?;
    let person = one(&context, team, Key::parse(&id)?).await?;
    let columns = "$group_0, $group_1, $group_2, $group_3, $group_4";
    let query = format!(
        "SELECT {columns}, max(timestamp) AS seen FROM events
         WHERE person_id = {{person}} AND timestamp > now() - INTERVAL 90 DAY
             AND concat($group_0, $group_1, $group_2, $group_3, $group_4) != ''
         GROUP BY {columns} ORDER BY seen DESC LIMIT {MAX_COMBINATIONS}"
    );
    let request = QueryRequest {
        query: json!({"kind": "HogQLQuery", "query": query, "values": {"person": person.uuid}}),
        filters_override: None,
        variables_override: None,
        freshness: Freshness::Recalculate,
    };
    let answer = context.query.run(team, request).await?;
    let mut results: Vec<PersonGroup> = Vec::new();
    for row in answer.results.as_array().into_iter().flatten() {
        for index in 0..5_i16 {
            let key = row[index as usize].as_str().unwrap_or_default();
            let is_known =
                |group: &PersonGroup| group.group_type_index == index && group.group_key == key;
            if !key.is_empty() && !results.iter().any(is_known) {
                results.push(PersonGroup {
                    group_type_index: index,
                    group_key: key.to_owned(),
                    name: key.to_owned(),
                    last_seen: row[5].as_str().unwrap_or_default().to_owned(),
                });
            }
        }
    }
    let (types, keys): (Vec<i16>, Vec<String>) = { results.iter() }
        .map(|group| (group.group_type_index, group.group_key.clone()))
        .unzip();
    let names: Vec<(i16, String, String)> = sqlx::query_as(
        "SELECT type_index, group_key, properties->>'name'
         FROM unnest($2::smallint[], $3::text[]) AS wanted (type_index, group_key)
         JOIN groups USING (type_index, group_key)
         WHERE team_id = $1 AND properties->>'name' <> ''",
    )
    .bind(team)
    .bind(types)
    .bind(keys)
    .fetch_all(&context.postgres)
    .await?;
    let mut names: HashMap<(i16, String), String> = { names.into_iter() }
        .map(|(index, key, name)| ((index, key), name))
        .collect();
    for group in &mut results {
        let key = (group.group_type_index, group.group_key.clone());
        if let Some(name) = names.remove(&key) {
            group.name = name;
        }
    }
    Ok(Json(PersonGroups { results }))
}
