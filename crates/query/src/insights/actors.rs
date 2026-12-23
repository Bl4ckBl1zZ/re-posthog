//! The people, groups or sessions behind a data point, and lists of persons.
//!
//! An insight gives a query with one row for each actor. It has a column `actor_id`,
//! and can have more, such as `event_count`. This file sorts, searches and pages them, and adds
//! who they are.

use std::collections::{HashMap, HashSet};

use app_core::error::ApiError;
use app_core::query::{People, QueryResponse};
use app_core::teams::PERSON_NAMES;
use chrono::Duration;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::breakdown::{Breakdown, Kind, is_other};
use super::funnels::FunnelsQuery;
use super::range::{DateInput, Interval, Range};
use super::trends::{Job, TrendsQuery};
use super::{Insight, Made, bad, hogql, lifecycle, paths, read, retention, stickiness};
use crate::filters::{Scope, unplaced, wrong};
use crate::hogql::ast::{Body, CompareOp, Expr, ExprKind, JoinKind, Query};
use crate::hogql::build::*;
use crate::hogql::schema::View;
use crate::hogql::{Error, parse_expr, parse_order_by, qualify};

/// Columns that many insights give for their actors. Others have no value for them.
const COMMON: [&str; 4] = ["event_count", "event_distinct_ids", "last_seen", EVENTS];
/// Lists of the time, the uuid, the session and the window.
const EVENTS: &str = "matching_events";
/// Distinct ids of one person.
const MAX_IDS: i64 = 101;
const MAX_PAGE: u32 = 10_000;
/// Found by a search in a list that is not in the database.
const MAX_FOUND: u32 = 200_000;
const SESSION: [&str; 14] = [
    "session_id",
    "$start_timestamp",
    "$end_timestamp",
    "$session_duration",
    "$entry_pathname",
    "$entry_referring_domain",
    "$entry_utm_source",
    "$entry_utm_medium",
    "$entry_utm_campaign",
    "$entry_utm_term",
    "$entry_utm_content",
    "$num_uniq_urls",
    "$autocapture_count",
    "$pageview_count",
];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ActorsQuery {
    source: Value,
    select: Option<Vec<String>>,
    search: Option<String>,
    properties: Value,
    fixed_properties: Value,
    filter_test_accounts: Option<bool>,
    order_by: Option<Vec<String>>,
    limit: Option<u32>,
    offset: Option<u32>,
}

/// `InsightActorsQuery` and its relatives: which data point of which insight.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct DataPoint {
    pub source: Value,
    pub day: Value,
    pub series: Option<usize>,
    pub breakdown: Value,
    pub compare: Option<String>,
    pub include_recordings: Option<bool>,
    pub funnel_step: Option<i64>,
    pub funnel_step_breakdown: Value,
    pub funnel_trends_drop_off: Option<bool>,
    pub funnel_trends_entrance_period_start: Option<String>,
}

impl DataPoint {
    pub fn is_previous(&self) -> bool {
        self.compare.as_deref() == Some("previous")
    }

    pub fn has_recordings(&self) -> bool {
        self.include_recordings == Some(true)
    }
}

/// What was clicked in the insight.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Selection {
    pub interval: Option<i64>,
    day: Value,
    pub series: Option<usize>,
    pub status: Option<String>,
    pub breakdown: Value,
    pub compare: Option<String>,
    pub operator: Option<String>,
}

impl Selection {
    pub fn day(&self) -> Option<String> {
        match &self.day {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            other => Some(other.to_string()),
        }
    }
}

/// What the ids of the actors are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Who {
    Person,
    /// Teams that count these instead of persons.
    DistinctId,
    Group(u8),
    Session,
    Other,
}

pub(super) enum Actors {
    /// All persons.
    Everyone,
    Query(Box<Query>, Who),
    /// Sorted, and complete.
    List(Vec<String>, Who),
}

/// One wanted column.
enum Shape {
    Actor,
    Id,
    Delete,
    Name,
    /// A column of the insight.
    Own(String),
    /// One that this insight does not have.
    Missing,
    Recordings,
    /// Any other expression, about the person or group.
    Plain(Expr),
}

/// `count() -- Total` has a title after the dashes.
fn code(column: &str) -> &str {
    column.split("--").next().unwrap_or_default().trim()
}

/// `own` are the columns of the insight.
fn shape(column: &str, own: &[String]) -> Result<Shape, Error> {
    let code = code(column);
    if own.iter().any(|name| name == code) {
        return Ok(Shape::Own(code.to_owned()));
    }
    if COMMON.contains(&code) {
        return Ok(Shape::Missing);
    }
    Ok(match code {
        "person" | "actor" | "group" | "session" => Shape::Actor,
        "id" | "actor_id" | "person_id" | "group_key" => Shape::Id,
        "person.$delete" => Shape::Delete,
        "person_display_name" => Shape::Name,
        "matched_recordings" => Shape::Recordings,
        code => {
            let expr = parse_expr(code)
                .map_err(|error| wrong(format!("In `select`, `{code}`: {}", error.message)))?;
            Shape::Plain(unplaced(expr)?)
        }
    })
}

/// The names of the columns, without the id.
fn own_columns(query: &Query) -> Vec<String> {
    let Body::Select(select) = &query.body else {
        return vec![];
    };
    let names = select
        .columns
        .iter()
        .filter_map(|column| column.alias.clone());
    names.filter(|name| name != "actor_id").collect()
}

fn display_name(names: &[String], id: &Expr) -> Expr {
    let name = |name: &String| call("nullIf", [call("toString", [property(name)]), "".into()]);
    let mut names: Vec<Expr> = names.iter().map(name).collect();
    names.push(call("toString", [id.clone()]));
    call("coalesce", names)
}

/// Where the rows come from, and what is known about the actors.
struct Table {
    view: Option<View>,
    /// The name of the table with their properties, and its id.
    name: &'static str,
    id: &'static str,
}

impl Who {
    fn table(self) -> Table {
        let (view, name, id) = match self {
            Self::Person => (Some(View::Persons), "persons", "id"),
            Self::Group(_) => (Some(View::Groups(None)), "groups", "key"),
            _ => (None, "", ""),
        };
        Table { view, name, id }
    }
}

/// Only persons can be in cohorts.
fn whole(ids: Vec<String>, who: Who) -> Result<People, ApiError> {
    match who {
        Who::Person | Who::DistinctId => Ok(People {
            ids,
            are_distinct_ids: who == Who::DistinctId,
        }),
        _ => Err(bad("The query has groups or sessions, and not persons.")),
    }
}

impl Insight<'_> {
    /// `ActorsQuery`.
    pub async fn actors(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        let is_list = node["kind"].as_str() == Some("ActorsQuery");
        let query: ActorsQuery = match is_list {
            true => read(node)?,
            // The source alone: the ids and what the insight knows.
            false => ActorsQuery {
                source: node.clone(),
                limit: Some(MAX_PAGE),
                ..ActorsQuery::default()
            },
        };
        let (actors, point) = match &query.source {
            Value::Null => (Actors::Everyone, DataPoint::default()),
            source => {
                let point: DataPoint = read(source)?;
                (self.actors_of(source, &point).await?, point)
            }
        };
        let who = match &actors {
            Actors::Everyone => Who::Person,
            Actors::Query(_, who) | Actors::List(_, who) => *who,
        };
        let own = match &actors {
            Actors::Query(query, _) => own_columns(query),
            Actors::List(..) if point.has_recordings() => vec![EVENTS.to_owned()],
            _ => vec![],
        };
        let columns = query.select.clone().filter(|columns| !columns.is_empty());
        let mut columns = columns.unwrap_or_else(|| {
            let names = match who {
                _ if !is_list => &["actor_id"][..],
                Who::Person | Who::DistinctId => &["person", "id", "person.$delete"],
                Who::Group(_) => &["group"],
                _ => &["actor"],
            };
            let names = names.iter().map(|name| (*name).to_owned());
            names
                .chain(own.iter().filter(|_| !is_list).cloned())
                .collect()
        });
        let shapes = columns.iter().map(|column| shape(column, &own));
        let shapes: Vec<Shape> = shapes.collect::<Result<_, _>>().map_err(hogql)?;
        if who == Who::Session && is_list {
            // Who had the session.
            columns.push("person".to_owned());
        }
        let limit = query.limit.unwrap_or(100).clamp(1, MAX_PAGE);
        let offset = query.offset.unwrap_or(0);
        let is_grouped = shapes.iter().any(|shape| match shape {
            Shape::Plain(expr) => crate::events_query::has_aggregate(expr),
            _ => false,
        });
        let page = match actors {
            Actors::List(ids, _) => {
                self.listed_actors(&query, &shapes, ids, who, (limit, offset))
                    .await?
            }
            Actors::Query(source, _) => {
                let sql = self.actors_query(&query, &shapes, Some(*source), who, is_grouped);
                self.actors_page(sql.map_err(hogql)?, (limit, offset), is_grouped)
                    .await?
            }
            Actors::Everyone => {
                let sql = self.actors_query(&query, &shapes, None, who, is_grouped);
                self.actors_page(sql.map_err(hogql)?, (limit, offset), is_grouped)
                    .await?
            }
        };
        let Page {
            mut rows,
            has_more,
            made,
        } = page;
        let ids: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        let wants = |wanted: fn(&Shape) -> bool| shapes.iter().any(wanted);
        let known = match wants(|shape| matches!(shape, Shape::Actor)) {
            true => self.known_actors(who, &ids).await?,
            false => HashMap::new(),
        };
        let missing = match known.is_empty() {
            true if !wants(|shape| matches!(shape, Shape::Actor)) => 0,
            _ => ids.iter().filter(|id| !known.contains_key(*id)).count(),
        };
        let mut recordings = HashMap::new();
        if point.has_recordings() && wants(|shape| matches!(shape, Shape::Recordings)) {
            if let Some(events) = self.funnel_recordings(&point, &ids).await? {
                for row in &mut rows {
                    row.own.insert(
                        EVENTS.to_owned(),
                        events.get(&row.id).cloned().unwrap_or_else(|| json!([])),
                    );
                }
            }
            recordings = self.recordings_of(&rows).await?;
        }
        let results = rows.into_iter().map(|row| {
            let mut plain = row.plain.into_iter();
            let mut values: Vec<Value> = shapes
                .iter()
                .map(|shape| match shape {
                    Shape::Actor => known.get(&row.id).cloned().unwrap_or_else(|| {
                        unknown_actor(who, &row.id, row.own.get("event_distinct_ids"))
                    }),
                    Shape::Id => row.id.clone().into(),
                    Shape::Delete => 1.into(),
                    Shape::Own(name) => row.own.get(name).cloned().unwrap_or_default(),
                    Shape::Missing => Value::Null,
                    Shape::Recordings => match recordings.is_empty() {
                        true => json!([]),
                        false => matched(row.own.get(EVENTS), &recordings),
                    },
                    Shape::Name => {
                        json!({"display_name": plain.next(), "id": row.id})
                    }
                    Shape::Plain(_) => plain.next().unwrap_or_default(),
                })
                .collect();
            if who == Who::Session && is_list {
                let person = known.get(&row.id).map(|session| session["person"].clone());
                values.push(
                    person
                        .filter(|person| !person.is_null())
                        .unwrap_or(json!({})),
                );
            }
            Value::Array(values)
        });
        let mut response = made.response(results.collect());
        response.columns = Some(columns);
        response.has_more = has_more;
        response.more.insert("limit".into(), limit.into());
        response.more.insert("offset".into(), offset.into());
        response
            .more
            .insert("missing_actors_count".into(), missing.into());
        Ok(response)
    }

    /// The ids of all persons of an `ActorsQuery`, without pages.
    pub async fn people(&self, node: &Value) -> Result<People, ApiError> {
        let query: ActorsQuery = read(node)?;
        let query = ActorsQuery {
            select: None,
            order_by: Some(vec![]),
            limit: None,
            offset: None,
            ..query
        };
        let actors = match &query.source {
            Value::Null => Actors::Everyone,
            source => self.actors_of(source, &read(source)?).await?,
        };
        let (source, who) = match actors {
            Actors::Everyone => (None, Who::Person),
            Actors::Query(source, who) => (Some(*source), who),
            Actors::List(ids, who) => {
                // These are complete, and only need the filters.
                let page = (u32::MAX, 0);
                let page = self.listed_actors(&query, &[Shape::Id], ids, who, page);
                let ids = page.await?.rows.into_iter().map(|row| row.id).collect();
                return whole(ids, who);
            }
        };
        whole(vec![], who)?;
        let found = self.actors_query(&query, &[Shape::Id], source, who, false);
        let found = found.map_err(hogql)?.build();
        let ids = select([field(["found", "actor"]).named("id")]);
        let ids = ids.distinct().from_query(found, "found").build();
        let options = crate::hogql::Options {
            now: self.target.clock.now,
            ..Default::default()
        };
        whole(self.engine.all_ids(self.target, &ids, options).await?, who)
    }

    /// The actors of one data point. Insights add their own here.
    async fn actors_of(&self, node: &Value, point: &DataPoint) -> Result<Actors, ApiError> {
        match point.source["kind"].as_str() {
            Some("TrendsQuery") => self.trends_actors(point).await,
            Some("FunnelsQuery") => self.funnel_actors(point).await,
            Some(
                kind @ ("RetentionQuery" | "LifecycleQuery" | "StickinessQuery" | "PathsQuery"),
            ) => {
                let chosen: Selection = read(node)?;
                let source = &point.source;
                if kind == "PathsQuery"
                    && let Some(ids) = paths::funnel_actors(self, source).await?
                {
                    return Ok(Actors::List(ids, self.who(None)));
                }
                let (query, group) = match kind {
                    "RetentionQuery" => retention::actors(self, source, &chosen).await?,
                    "LifecycleQuery" => lifecycle::actors(self, source, &chosen).await?,
                    "StickinessQuery" => stickiness::actors(self, source, &chosen).await?,
                    _ => (
                        paths::actors(self, source, point.has_recordings()).await?,
                        None,
                    ),
                };
                Ok(Actors::Query(query.into(), self.who(group)))
            }
            kind => {
                let kind = kind.unwrap_or_default();
                Err(bad(format!("The persons of a `{kind}` are not supported.")))
            }
        }
    }

    fn person(&self) -> Who {
        match self.setting("aggregate_users_by_distinct_id") == &Value::Bool(true) {
            true => Who::DistinctId,
            false => Who::Person,
        }
    }

    pub(super) fn who(&self, group: Option<u8>) -> Who {
        group.map_or_else(|| self.person(), Who::Group)
    }

    /// The conditions on persons or groups: filters and the search.
    fn actors_filters(&self, query: &ActorsQuery, who: Who) -> Result<Vec<Expr>, Error> {
        let mut all = vec![];
        let table = who.table();
        if let Who::Group(index) = who {
            all.push(eq(field(["index"]), i64::from(index)));
        }
        if who == Who::Person {
            for filter in [&query.properties, &query.fixed_properties] {
                if !crate::filters::is_empty(filter) {
                    all.push(self.target.filter(table.name, Scope::Person, filter)?);
                }
            }
            if query.filter_test_accounts == Some(true) {
                // Filters on events say nothing about a person.
                let filters = self.target.team.test_account_filters.as_array();
                let filters = filters.into_iter().flatten().filter(|filter| {
                    ["person", "cohort"].contains(&filter["type"].as_str().unwrap_or_default())
                });
                let filters: Vec<_> = filters.cloned().collect();
                if !filters.is_empty() {
                    let filters = Value::Array(filters);
                    all.push(self.target.filter(table.name, Scope::Person, &filters)?);
                }
            }
        }
        let search = query.search.as_deref().unwrap_or_default().trim();
        if !search.is_empty() {
            let mut pattern = String::from("%");
            for c in search.chars() {
                if ['%', '_', '\\'].contains(&c) {
                    pattern.push('\\');
                }
                pattern.push(c);
            }
            pattern.push('%');
            let like = |value: Expr| {
                compare(
                    CompareOp::ILike,
                    call("toString", [value]),
                    pattern.as_str(),
                )
            };
            let names: &[&str] = match who {
                Who::Person => &["email", "Email", "name"],
                _ => &["name"],
            };
            let mut any: Vec<Expr> = names.iter().map(|name| like(property(name))).collect();
            any.push(like(field([table.id])));
            if who == Who::Person {
                let ids = select([field(["person_id"])])
                    .from("events")
                    .filter(like(field(["distinct_id"])))
                    .group_by([field(["person_id"])]);
                any.push(compare(CompareOp::In, field([table.id]), ids.build()));
            }
            all.push(or(any));
        }
        Ok(all)
    }

    /// One row for each actor: their id, the columns of the insight and the plain ones.
    fn actors_query(
        &self,
        query: &ActorsQuery,
        shapes: &[Shape],
        source: Option<Query>,
        who: Who,
        is_grouped: bool,
    ) -> Result<SelectBuilder, Error> {
        let table = who.table();
        let own = source.as_ref().map(own_columns).unwrap_or_default();
        let id = match &source {
            Some(_) => field(["source", "actor_id"]),
            None => field([table.name, table.id]),
        };
        let mut needs_table = source.is_none();
        let mut about = |mut expr: Expr| -> Result<Expr, Error> {
            // First the columns of the insight, then those of the person.
            expr.qualify("source", &|name| own.iter().any(|own| own == name));
            let before = expr.to_string();
            if let Some(view) = table.view {
                qualify(&mut expr, view, table.name, &self.target.environment);
            }
            needs_table |= expr.to_string() != before;
            Ok(expr)
        };
        let names = match who {
            Who::Group(_) => &PERSON_NAMES.map(str::to_owned)[..],
            _ => &self.target.environment.person_names,
        };
        let mut plain = vec![];
        let mut order = vec![];
        for shape in shapes {
            match shape {
                Shape::Name => plain.push(about(display_name(names, &field([table.id])))?),
                Shape::Plain(expr) => plain.push(about(expr.clone())?),
                _ => {}
            }
        }
        let texts = query.order_by.iter().flatten();
        for text in texts {
            // The direction comes after the title.
            let descending = text.trim_end().to_ascii_uppercase().ends_with(" DESC");
            let name = code(text);
            let name = name.split(' ').next().unwrap_or_default();
            if COMMON.contains(&name) && !own.iter().any(|own| own == name) {
                continue;
            }
            let expr = match name {
                "person" | "actor" | "group" if table.view.is_some() => {
                    let name = if who == Who::Person { "email" } else { "name" };
                    about(property(name))?
                }
                "person" | "actor" | "group" | "session" | "id" | "actor_id" | "person_id"
                | "group_key" => id.clone(),
                "person_display_name" => about(display_name(names, &field([table.id])))?,
                _ => {
                    let made = match text.contains("--") {
                        true => format!("{} {}", code(text), if descending { "DESC" } else { "" }),
                        false => text.clone(),
                    };
                    let made = parse_order_by(&made)
                        .map_err(|error| wrong(format!("In `orderBy`: {}", error.message)))?;
                    about(unplaced(made.expr)?)?
                }
            };
            order.push((expr, descending));
        }
        let is_aggregate = crate::events_query::has_aggregate;
        if query.order_by.is_none() {
            let names: Vec<&str> = query
                .select
                .iter()
                .flatten()
                .map(|name| code(name))
                .collect();
            if let Some(first) = plain.iter().find(|expr| is_aggregate(expr)) {
                order.push((first.clone(), true));
            } else if names.contains(&"created_at") && table.view.is_some() {
                order.push((about(field(["created_at"]))?, true));
            }
        }
        let filters = self.actors_filters(query, who)?;
        let mut columns = vec![];
        if !is_grouped {
            columns.push(call("toString", [id.clone()]).named("actor"));
            let own = own.iter().map(|name| field(["source", name]).named(name));
            columns.extend(own);
        }
        let named = plain.iter().cloned().enumerate();
        columns.extend(named.map(|(n, expr)| expr.named(format!("value_{n}"))));
        let joins = needs_table && source.is_some();
        let mut made = select(columns);
        made = match source {
            Some(source) => made.from_query(source, "source"),
            None => made.from(table.name),
        };
        // Their filters are about the table itself.
        let is_filtered = match who {
            Who::Group(_) => filters.len() > 1,
            _ => !filters.is_empty(),
        };
        if joins {
            let mut inner =
                select([Expr::from(ExprKind::Asterisk { table: None })]).from(table.name);
            if let (Who::Group(_), Some(index)) = (who, filters.first()) {
                inner = inner.filter(index.clone());
            }
            let on = eq(field([table.name, table.id]), id.clone());
            made = made.join_query(JoinKind::Inner, inner.build(), table.name, on);
        }
        if is_filtered {
            match (table.view, needs_table && !joins) {
                (Some(_), true) => made = made.filter(and(filters)),
                (Some(_), false) => {
                    let ids = select([field([table.id])])
                        .from(table.name)
                        .filter(and(filters));
                    made = made.filter(compare(CompareOp::In, id.clone(), ids.build()));
                }
                (None, _) => {}
            }
        }
        let search = query.search.as_deref().unwrap_or_default().trim();
        if table.view.is_none() && !search.is_empty() {
            let found = call(
                "positionCaseInsensitive",
                [call("toString", [id.clone()]), search.into()],
            );
            made = made.filter(compare(CompareOp::Gt, found, 0i64));
        }
        if is_grouped {
            let keys = plain.iter().filter(|expr| !is_aggregate(expr));
            made = made.group_by(keys.cloned());
        }
        for (expr, descending) in order {
            made = made.order_by(expr, if descending { Order::Desc } else { Order::Asc });
        }
        if !is_grouped {
            // Rows must not change places between pages.
            made = made.order_by(id, Order::Asc);
        }
        Ok(made)
    }

    async fn actors_page(
        &self,
        query: SelectBuilder,
        (limit, offset): (u32, u32),
        is_grouped: bool,
    ) -> Result<Page, ApiError> {
        let query = query.limit(limit + 1).offset(offset).build();
        let answer = self.run(&query, self.short_age()).await?;
        let made = Made::of(&answer);
        let names = answer.rows.columns;
        let mut rows = answer.rows.rows;
        let has_more = rows.len() > limit as usize;
        rows.truncate(limit as usize);
        let rows = rows.into_iter().map(|mut row| {
            if is_grouped {
                return Row {
                    plain: row,
                    ..Row::default()
                };
            }
            let first = names.iter().position(|name| name.starts_with("value_"));
            let plain = row.split_off(first.unwrap_or(row.len()));
            let mut row = row.into_iter().zip(&names);
            let id = row.next().map(|(id, _)| id).unwrap_or_default();
            let own = row.map(|(value, name)| (name.clone(), value)).collect();
            Row {
                id: id.as_str().unwrap_or_default().to_owned(),
                own,
                plain,
            }
        });
        Ok(Page {
            rows: rows.collect(),
            has_more,
            made,
        })
    }

    fn short_age(&self) -> std::time::Duration {
        self.max_age.unwrap_or(std::time::Duration::from_secs(60))
    }

    /// A page of a list that is already here.
    async fn listed_actors(
        &self,
        query: &ActorsQuery,
        shapes: &[Shape],
        mut ids: Vec<String>,
        who: Who,
        (limit, offset): (u32, u32),
    ) -> Result<Page, ApiError> {
        let table = who.table();
        let filters = self.actors_filters(query, who).map_err(hogql)?;
        let is_filtered = match who {
            Who::Group(_) => filters.len() > 1,
            _ => !filters.is_empty(),
        };
        if table.view.is_some() && is_filtered {
            let found = select([call("toString", [field([table.id])]).named("id")])
                .from(table.name)
                .filter(and(filters))
                .limit(MAX_FOUND);
            let answer = self.run(&found.build(), self.short_age()).await?;
            let found = answer.rows.rows.iter();
            let found: HashSet<&str> = found.filter_map(|row| row.first()?.as_str()).collect();
            ids.retain(|id| found.contains(id.as_str()));
        } else if table.view.is_none() {
            let search = query.search.as_deref().unwrap_or_default();
            let search = search.trim().to_lowercase();
            ids.retain(|id| id.to_lowercase().contains(&search));
        }
        let counts = shapes.iter().any(|shape| match shape {
            Shape::Plain(expr) => crate::events_query::has_aggregate(expr),
            _ => false,
        });
        let made = Made::all([]);
        if counts {
            let is_count = |shape: &Shape| matches!(shape, Shape::Plain(expr) if expr.to_string() == "count()");
            if !shapes.iter().all(is_count) {
                return Err(bad(
                    "People of a funnel can only be counted with `count()`.",
                ));
            }
            let row = Row {
                plain: vec![ids.len().into(); shapes.len()],
                ..Row::default()
            };
            return Ok(Page {
                rows: vec![row],
                has_more: false,
                made,
            });
        }
        let is_descending = query.order_by.iter().flatten().next().is_some_and(|text| {
            ["id", "actor_id"].contains(&text.split(' ').next().unwrap_or_default())
                && text.to_ascii_uppercase().ends_with(" DESC")
        });
        if is_descending {
            ids.reverse();
        }
        let has_more = ids.len() > offset as usize + limit as usize;
        let ids: Vec<String> = ids
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect();
        // Other columns of these persons.
        let wants = |shape: &Shape| matches!(shape, Shape::Plain(_) | Shape::Name);
        let mut plain: HashMap<String, Vec<Value>> = HashMap::new();
        if shapes.iter().any(wants) && table.view.is_some() {
            for part in ids.chunks(500) {
                let only = ActorsQuery {
                    order_by: Some(vec![]),
                    ..ActorsQuery::default()
                };
                let made = self.actors_query(&only, shapes, None, who, false);
                let list = part.iter().map(|id| Expr::from(id.as_str()));
                let id = call("toString", [field([table.name, table.id])]);
                let mut made = made.map_err(hogql)?.filter(is_in(id, list));
                if let Who::Group(index) = who {
                    made = made.filter(eq(field([table.name, "index"]), i64::from(index)));
                }
                let page = self
                    .actors_page(made, (part.len() as u32, 0), false)
                    .await?;
                plain.extend(page.rows.into_iter().map(|row| (row.id, row.plain)));
            }
        }
        let rows = ids.into_iter().map(|id| Row {
            plain: plain.remove(&id).unwrap_or_default(),
            id,
            ..Row::default()
        });
        Ok(Page {
            rows: rows.collect(),
            has_more,
            made,
        })
    }

    /// Everything about these actors that lists show, by their id.
    async fn known_actors(
        &self,
        who: Who,
        ids: &[String],
    ) -> Result<HashMap<String, Value>, ApiError> {
        let team = self.target.team.id.0;
        let postgres = &self.engine.postgres;
        match who {
            Who::Person => persons(self, ids).await,
            Who::DistinctId => {
                let own = sqlx::query_as::<_, (String, Uuid)>(
                    "SELECT d.distinct_id, p.uuid FROM person_distinct_ids d \
                     JOIN persons p ON p.team_id = d.team_id AND p.id = d.person_id \
                     WHERE d.team_id = $1 AND d.distinct_id = ANY($2)",
                );
                let own = own.bind(team).bind(ids).fetch_all(postgres).await?;
                let uuids: Vec<String> = own.iter().map(|(_, id)| id.to_string()).collect();
                let known = persons(self, &uuids).await?;
                let own = own.into_iter().filter_map(|(distinct_id, uuid)| {
                    Some((distinct_id, known.get(&uuid.to_string())?.clone()))
                });
                Ok(own.collect())
            }
            Who::Group(index) => groups(self, index, ids).await,
            Who::Session => {
                let mut known = HashMap::new();
                for part in ids.chunks(500) {
                    let names = SESSION.iter().chain(&["distinct_id"]);
                    let list = part.iter().map(|id| Expr::from(id.as_str()));
                    let sessions = select(names.clone().map(|name| field([*name]).named(*name)))
                        .from("sessions")
                        .filter(is_in(field(["session_id"]), list));
                    let answer = self.run(&sessions.build(), self.short_age()).await?;
                    let rows = &answer.rows.rows;
                    let owner = |row: &Vec<Value>| Some(row.last()?.as_str()?.to_owned());
                    let owners: Vec<String> = rows.iter().filter_map(owner).collect();
                    let owners = Box::pin(self.known_actors(Who::DistinctId, &owners)).await?;
                    for row in rows {
                        let pairs = SESSION.iter().zip(row);
                        let pairs = pairs.map(|(name, value)| ((*name).to_owned(), value.clone()));
                        let mut session = Value::Object(pairs.collect());
                        session["person"] = json!(owner(row).and_then(|id| owners.get(&id)));
                        let id = session["session_id"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned();
                        session["id"] = id.as_str().into();
                        known.insert(id, session);
                    }
                }
                Ok(known)
            }
            Who::Other => Ok(HashMap::new()),
        }
    }

    /// Which sessions of these events have a recording.
    async fn recordings_of(&self, rows: &[Row]) -> Result<HashMap<String, ()>, ApiError> {
        let events = rows
            .iter()
            .filter_map(|row| row.own.get(EVENTS)?.as_array())
            .flatten();
        let ids = events.filter_map(|event| event[2].as_str());
        let ids: HashSet<&str> = ids.filter(|id| !id.is_empty()).collect();
        let mut ids: Vec<&str> = ids.into_iter().collect();
        ids.sort_unstable();
        let mut known = HashMap::new();
        for part in ids.chunks(500) {
            let list = part.iter().map(|id| Expr::from(*id));
            let found = select([field(["session_id"]).named("id")])
                .distinct()
                .from("session_replay_events")
                .filter(is_in(field(["session_id"]), list));
            let answer = self.run(&found.build(), self.short_age()).await?;
            let found = answer.rows.rows.iter();
            let found = found.filter_map(|row| Some((row.first()?.as_str()?.to_owned(), ())));
            known.extend(found);
        }
        Ok(known)
    }

    /// The actors of a point of a chart of trends.
    async fn trends_actors(&self, point: &DataPoint) -> Result<Actors, ApiError> {
        let query = TrendsQuery::read(&point.source)?;
        let place = point.series.unwrap_or(0);
        let node = query.series.get(place);
        let node = node.ok_or_else(|| bad("The insight has no such series."))?;
        let (current, previous) = self.trends_ranges(&query).await?;
        let whole = if point.is_previous() {
            &previous
        } else {
            &current
        };
        let mut range = whole.clone();
        let is_total = query.is_total();
        let mut active_until = range.to;
        if !is_total {
            let start = self.point_start(&point.day, &current)?;
            let start = match point.is_previous() {
                false => start,
                // The point at the same place of the other line.
                true => {
                    let buckets = |range: &Range| range.buckets().map_err(bad);
                    let place = buckets(&current)?.iter().position(|b| b.start == start);
                    let own =
                        place.and_then(|place| Some(buckets(&previous).ok()?.get(place)?.start));
                    own.unwrap_or(start)
                }
            };
            active_until = start;
            range.from = start.max(whole.first());
            range.to = (whole.interval.shift(start, 1) - Duration::microseconds(1)).min(whole.to);
            range.is_widened = false;
        }
        let days = match node.math() {
            "weekly_active" => 7,
            "monthly_active" => 30,
            _ => 0,
        };
        if days > 0 {
            range.from = match is_total || whole.interval >= Interval::Day {
                true => {
                    let end = if is_total { range.to } else { range.from };
                    end.date().and_time(Default::default()) - Duration::days(days - 1)
                }
                // As in the chart: so many hours, and the last one is whole.
                false => {
                    let end = whole.interval.shift(active_until, 1);
                    range.to = end - Duration::microseconds(1);
                    end - Duration::days(days)
                }
            };
            range.is_widened = false;
        }
        let job = Job {
            node,
            order: place,
            range,
            is_previous: point.is_previous(),
            cohort: None,
        };
        let shown = match is_other(&point.breakdown) {
            true => self.shown_values(&query, point, place).await?,
            false => vec![],
        };
        let query = self.trends_actors_query(&query, &job, point, &shown);
        let who = match super::trends::is_group_math(node) {
            true => self.who(node.math_group_type_index),
            false => self.person(),
        };
        Ok(Actors::Query(query.map_err(hogql)?.into(), who))
    }

    /// The values with a line of their own. Everyone else is behind "Other".
    async fn shown_values(
        &self,
        query: &TrendsQuery,
        point: &DataPoint,
        place: usize,
    ) -> Result<Vec<Value>, ApiError> {
        let mut answer = self.trends(&point.source).await?;
        let lines = answer.results.as_array_mut().into_iter().flatten();
        let lines = lines.filter(|line| {
            let is_previous = line["compare_label"] == "previous";
            // Formulas have the same values in all series.
            let is_same = query.has_formulas() || line["order"] == place;
            is_same && is_previous == point.is_previous() && !is_other(&line["breakdown_value"])
        });
        Ok(lines.map(|line| line["breakdown_value"].take()).collect())
    }

    fn trends_actors_query(
        &self,
        query: &TrendsQuery,
        job: &Job<'_>,
        point: &DataPoint,
        shown: &[Value],
    ) -> Result<Query, Error> {
        let mut by = vec![];
        if !point.breakdown.is_null() {
            let filter = query.breakdown_filter.as_ref();
            if let Some(breakdown) = Breakdown::new(filter, self.target, None)? {
                by = breakdown.matches(&point.breakdown)?;
                for value in shown {
                    by.push(not(and(breakdown.matches(value)?)));
                }
            }
        }
        let actor = self.trends_actor(job.node);
        let event = |time: Expr| {
            let session = ["$session_id", "$window_id"].map(|name| field([name]));
            let [session, window] = session;
            tuple([time, field(["uuid"]), session, window])
        };
        let is_matching = job.node.math().starts_with("first_matching");
        if job.node.math().starts_with("first_") {
            let mut which: Vec<Expr> = job.node.which(self.target)?.into_iter().collect();
            let mut good = self.narrowing(query, job)?;
            if is_matching {
                which.append(&mut good);
            }
            good.extend(by);
            let columns = [
                actor.clone().named("actor"),
                field(["distinct_id"]).named("own_id"),
                event(field(["timestamp"])).named("first_event"),
            ];
            let firsts = self.first_events(&job.range, which, good, actor, columns);
            let mut columns = vec![
                field(["actor"]).named("actor_id"),
                call("toInt", [1i64.into()]).named("event_count"),
                array([field(["own_id"])]).named("event_distinct_ids"),
                field(["first"]).named("last_seen"),
            ];
            if point.has_recordings() {
                columns.push(array([field(["first_event"])]).named("matching_events"));
            }
            return Ok(select(columns).from_query(firsts, "firsts").build());
        }
        let mut all = self.trends_conditions(query, job)?;
        all.extend(by);
        all.extend(job.range.conditions(&field(["timestamp"])));
        let some = |value: Expr| call_with("groupUniqArray", [100i64.into()], [value]);
        let mut columns = vec![
            actor.clone().named("actor_id"),
            call("count", []).named("event_count"),
            some(field(["distinct_id"])).named("event_distinct_ids"),
            call("max", [field(["timestamp"])]).named("last_seen"),
        ];
        if point.has_recordings() {
            columns.push(some(event(field(["timestamp"]))).named("matching_events"));
        }
        Ok(select(columns)
            .from("events")
            .filter(and(all))
            .group_by([actor])
            .build())
    }

    /// The start of the interval that a point is about: `2024-01-31`, also with a time.
    pub(super) fn point_start(
        &self,
        day: &Value,
        range: &Range,
    ) -> Result<chrono::NaiveDateTime, ApiError> {
        let text = day.as_str().filter(|text| !text.is_empty());
        let text = text.ok_or_else(|| bad("Choose the day of the data point."))?;
        let input = DateInput {
            date_from: Some(text.to_owned()),
            explicit_date: Some(true),
            ..DateInput::default()
        };
        let own = Range::new(range.clock, &input, Interval::Second, None).map_err(bad)?;
        Ok(range.align(own.from))
    }

    async fn funnel_actors(&self, point: &DataPoint) -> Result<Actors, ApiError> {
        let query: FunnelsQuery = read(&point.source)?;
        let people = self.funnel_people(&query, point, None).await?;
        let ids = people.into_iter().map(|one| one.id).collect();
        let who = match query.aggregate_by() {
            Some("properties.$session_id") => Who::Session,
            Some(_) => Who::Other,
            None => self.who(query.group),
        };
        Ok(Actors::List(ids, who))
    }

    /// The events of the step for these actors. `None` for other insights.
    async fn funnel_recordings(
        &self,
        point: &DataPoint,
        ids: &[String],
    ) -> Result<Option<HashMap<String, Value>>, ApiError> {
        if point.source["kind"].as_str() != Some("FunnelsQuery") {
            return Ok(None);
        }
        let query: FunnelsQuery = read(&point.source)?;
        let mut all = HashMap::new();
        for part in ids.chunks(500) {
            let people = self.funnel_people(&query, point, Some(part)).await?;
            let people = people.into_iter().filter_map(|one| {
                let time = chrono::DateTime::from_timestamp_micros(one.time?)?;
                let zone = self.target.clock.timezone;
                let time = crate::execute::write_time(time, zone);
                let [uuid, session, window] = <[String; 3]>::try_from(one.event).ok()?;
                Some((one.id, json!([[time, uuid, session, window]])))
            });
            all.extend(people);
        }
        Ok(Some(all))
    }

    /// `InsightActorsQueryOptions`: which data points there are.
    pub async fn actors_options(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        let point: DataPoint = read(&node["source"])?;
        let source = &point.source;
        let compares = source["compareFilter"]["compare"].as_bool() == Some(true);
        let compare = compares.then(|| {
            json!([{"label": "Current", "value": "current"}, {"label": "Previous", "value": "previous"}])
        });
        let values = |list: &[Value]| {
            let mut values: Vec<Value> = vec![];
            for one in list {
                let own = one
                    .get("breakdown_value")
                    .or_else(|| one.get(0)?.get("breakdown_value"));
                if let Some(own) = own.filter(|own| !values.contains(own)) {
                    values.push(own.clone());
                }
            }
            values
        };
        let mut response = Made::all([]).response(Value::Null);
        let more = &mut response.more;
        for name in [
            "day",
            "status",
            "interval",
            "breakdown",
            "breakdowns",
            "series",
            "compare",
        ] {
            more.insert(name.into(), Value::Null);
        }
        match source["kind"].as_str() {
            Some("TrendsQuery") => {
                let query = TrendsQuery::read(source)?;
                let (range, _) = self.trends_ranges(&query).await?;
                if !query.is_total() {
                    let buckets = range.buckets().map_err(bad)?;
                    let days = buckets.iter().map(|bucket| {
                        let moment = range.moment(bucket.start);
                        let value = crate::execute::write_time(moment, range.clock.timezone);
                        json!({"label": range.label(bucket), "value": value})
                    });
                    more.insert("day".into(), days.collect());
                }
                let series = query.series.iter().enumerate().map(|(place, node)| {
                    let name = node.event_name(self.target);
                    json!({"label": name.unwrap_or_else(|| "All events".into()), "value": place})
                });
                more.insert("series".into(), series.collect());
                more.insert("compare".into(), json!(compare));
                let filter = query.breakdown_filter.as_ref();
                let breakdown = Breakdown::new(filter, self.target, None).map_err(hogql)?;
                if let Some(breakdown) = breakdown {
                    let lines = Box::pin(self.trends(source)).await?.results;
                    let values = values(lines.as_array().map_or(&[], Vec::as_slice));
                    let item = |value: &Value| {
                        let own = value
                            .as_str()
                            .map_or_else(|| value.to_string(), str::to_owned);
                        let label = match (&breakdown.kind, own.as_str()) {
                            (Kind::Cohorts(_), "all") => "all users".to_owned(),
                            (Kind::Cohorts(_), id) => {
                                breakdown.label(&[id.to_owned()], self.target)
                            }
                            _ => for_people(&own),
                        };
                        json!({"label": label, "value": value})
                    };
                    if breakdown.is_multiple {
                        let parts = (0..breakdown.parts().len()).map(|part| {
                            let mut own: Vec<Value> = vec![];
                            for value in &values {
                                if !own.contains(&value[part]) {
                                    own.push(value[part].clone());
                                }
                            }
                            json!({"values": own.iter().map(item).collect::<Vec<_>>()})
                        });
                        more.insert("breakdowns".into(), parts.collect());
                    } else {
                        more.insert("breakdown".into(), values.iter().map(item).collect());
                    }
                }
            }
            Some("FunnelsQuery") => {
                let query: FunnelsQuery = read(source)?;
                if query.show() != super::funnels::Show::Trend {
                    more.insert("compare".into(), json!(compare));
                }
                if self.funnel_breakdown(&query)?.is_some() {
                    let lines = Box::pin(self.funnels(source)).await?.results;
                    let values = values(lines.as_array().map_or(&[], Vec::as_slice));
                    let mut items = vec![json!({
                        "label": "Baseline", "value": "$$_posthog_breakdown_baseline_$$",
                    })];
                    items.extend(values.iter().map(|value| {
                        let parts = value.as_array().cloned().unwrap_or(vec![value.clone()]);
                        let labels = parts.iter().map(|part| match part.as_str() {
                            Some("") => "None (i.e. no value)".to_owned(),
                            Some(text) => for_people(text),
                            None => self.cohort_name(part),
                        });
                        let labels: Vec<_> = labels.collect();
                        let value = match (value, parts.as_slice()) {
                            (Value::Array(_), [one]) => one.clone(),
                            (Value::Array(_), _) => value.to_string().into(),
                            _ => value.clone(),
                        };
                        json!({"label": labels.join(", "), "value": value})
                    }));
                    if items.len() > 1 {
                        more.insert("breakdown".into(), items.into());
                    }
                }
            }
            _ => {}
        }
        Ok(response)
    }

    fn cohort_name(&self, id: &Value) -> String {
        let mut cohorts = self.target.environment.cohorts.iter();
        match cohorts.find(|cohort| Some(cohort.id) == id.as_i64()) {
            Some(cohort) => cohort.name.clone(),
            None if id.as_i64() == Some(0) => "all users".to_owned(),
            None => "Not in cohort".to_owned(),
        }
    }
}

fn for_people(value: &str) -> String {
    value
        .replace(super::breakdown::OTHER, "Other (i.e. all remaining values)")
        .replace(super::breakdown::NONE, "None (i.e. no value)")
}

struct Page {
    rows: Vec<Row>,
    has_more: bool,
    made: Made,
}

#[derive(Default)]
struct Row {
    id: String,
    /// The columns of the insight.
    own: HashMap<String, Value>,
    plain: Vec<Value>,
}

/// Merged or deleted, or never made, as for events without a person.
fn unknown_actor(who: Who, id: &str, distinct_ids: Option<&Value>) -> Value {
    match who {
        Who::Group(index) => json!({"id": id, "group_type_index": index}),
        Who::Session => json!({"id": id, "session_id": id}),
        _ => {
            let mut person = json!({"id": id, "is_unresolved": true});
            if let Some(ids) = distinct_ids {
                person["distinct_ids"] = ids.clone();
            }
            person
        }
    }
}

/// The events of an actor by session, for sessions with a recording.
fn matched(events: Option<&Value>, recordings: &HashMap<String, ()>) -> Value {
    let mut sessions: Vec<(String, Vec<Value>)> = vec![];
    for event in events.and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = event[2].as_str().filter(|id| recordings.contains_key(*id)) else {
            continue;
        };
        let event = json!({"timestamp": event[0], "uuid": event[1], "window_id": event[3]});
        match sessions.iter_mut().find(|(other, _)| other == id) {
            Some((_, events)) => events.push(event),
            None => sessions.push((id.to_owned(), vec![event])),
        }
    }
    let sessions = sessions.into_iter();
    sessions
        .map(|(id, events)| json!({"session_id": id, "events": events}))
        .collect()
}

fn parsed(value: &Value) -> Value {
    let parsed = value
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok());
    parsed.unwrap_or_else(|| Value::Object(Map::new()))
}

async fn persons(
    insight: &Insight<'_>,
    ids: &[String],
) -> Result<HashMap<String, Value>, ApiError> {
    let ids: Vec<uuid::Uuid> = ids.iter().filter_map(|id| id.parse().ok()).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let columns = ["id", "properties", "is_identified", "created_at"];
    let query = select(columns.map(|name| field([name])))
        .from("persons")
        .filter(is_in(field(["id"]), ids.iter().map(|id| (*id).into())))
        .build();
    let rows = insight
        .run(&query, std::time::Duration::ZERO)
        .await?
        .rows
        .rows;
    let mut distinct = insight
        .engine
        .distinct_ids(insight.target, &ids, MAX_IDS)
        .await?;
    let mut seen = last_seen(insight, &ids).await?;
    let persons = rows.into_iter().filter_map(|row| {
        let id = row[0].as_str()?.to_owned();
        let known = distinct.remove(&id).unwrap_or_default();
        let identified = row[2] == true || row[2] == 1;
        let person = json!({
            "id": id, "properties": parsed(&row[1]), "is_identified": identified,
            "created_at": row[3], "last_seen_at": seen.remove(row[0].as_str()?), "distinct_ids": known,
        });
        Some((id, person))
    });
    Ok(persons.collect())
}

async fn groups(
    insight: &Insight<'_>,
    group: u8,
    keys: &[String],
) -> Result<HashMap<String, Value>, ApiError> {
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let query = select(["key", "properties", "created_at"].map(|name| field([name])))
        .from("groups")
        .filter(eq(field(["index"]), i64::from(group)))
        .filter(is_in(
            field(["key"]),
            keys.iter().map(|key| key.as_str().into()),
        ))
        .build();
    let rows = insight
        .run(&query, std::time::Duration::ZERO)
        .await?
        .rows
        .rows;
    let groups = rows.into_iter().filter_map(|row| {
        let key = row[0].as_str()?.to_owned();
        let properties = parsed(&row[1]);
        let actor = json!({
            "id": key, "type": "group", "properties": properties, "group_key": key,
            "group_type_index": group, "created_at": row[2], "group_properties": properties,
        });
        Some((key, actor))
    });
    Ok(groups.collect())
}

/// The times of the last events. Most people were there in the last month, and it is
/// much faster to look at that first.
async fn last_seen(
    insight: &Insight<'_>,
    ids: &[uuid::Uuid],
) -> Result<HashMap<String, Value>, ApiError> {
    let recent = insight.target.clock.now - chrono::Duration::days(30);
    let mut open: Vec<uuid::Uuid> = ids.to_vec();
    let mut seen = HashMap::new();
    for op in [CompareOp::GtEq, CompareOp::Lt] {
        if open.is_empty() {
            break;
        }
        let query = select([
            field(["person_id"]).named("person"),
            call("max", [field(["timestamp"])]).named("last"),
        ])
        .from("events")
        .filter(compare(op, field(["timestamp"]), recent))
        .filter(is_in(
            field(["person_id"]),
            open.iter().map(|id| (*id).into()),
        ))
        .group_by([field(["person_id"])])
        .build();
        for row in insight
            .run(&query, std::time::Duration::from_secs(60))
            .await?
            .rows
            .rows
        {
            if let [Value::String(id), last] = row.as_slice() {
                open.retain(|other| other.to_string() != *id);
                seen.insert(id.clone(), last.clone());
            }
        }
    }
    Ok(seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_by_session() {
        let events = json!([
            ["t1", "u1", "s1", "w"],
            ["t2", "u2", "", ""],
            ["t3", "u3", "s2", "w"],
            ["t4", "u4", "s1", "w"]
        ]);
        let known = HashMap::from([("s1".to_owned(), ())]);
        assert_eq!(
            matched(Some(&events), &known),
            json!([{"session_id": "s1", "events": [
                {"timestamp": "t1", "uuid": "u1", "window_id": "w"},
                {"timestamp": "t4", "uuid": "u4", "window_id": "w"}]}])
        );
    }
}
