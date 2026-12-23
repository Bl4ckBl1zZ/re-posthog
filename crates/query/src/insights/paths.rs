//! `PathsQuery`: what people did after each other.

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

use super::breakdown::written;
use super::places::{Common, int};
use super::range::{Interval, Range};
use super::walks::FunnelPaths;
use super::{Insight, Made, bad, hogql, number, read, resolved};
use crate::filters::escape_regex;
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;

const PAGE: &str = "$pageview";
const SCREEN: &str = "$screen";
pub(super) const STEPS: u32 = 5;
const EDGES: u32 = 50;
/// So many edges are read by number. More only matter if the last of them are as frequent
/// as those that are left out, since equal ones are in the order of their names.
const EDGES_BY_NUMBER: u32 = 5000;
/// Stands for the middle of a path that is too long.
const LEFT_OUT: &str = "...";
/// A longer break begins a new path. In microseconds.
const BREAK: i64 = 30 * 60 * 1_000_000;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Filter {
    include_event_types: Option<Vec<String>>,
    exclude_events: Option<Vec<String>>,
    #[serde(rename = "pathsHogQLExpression")]
    expression: Option<String>,
    path_groupings: Option<Vec<String>>,
    path_replacements: Option<bool>,
    local_path_cleaning_filters: Option<Vec<Replacement>>,
    strip_query_string: Option<bool>,
    pub(super) start_point: Option<String>,
    pub(super) end_point: Option<String>,
    pub(super) step_limit: Option<u32>,
    edge_limit: Option<u32>,
    min_edge_weight: Option<i64>,
    max_edge_weight: Option<i64>,
    /// For the persons behind an edge.
    pub(super) path_start_key: Option<String>,
    pub(super) path_end_key: Option<String>,
    pub(super) path_dropoff_key: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Replacement {
    regex: Option<String>,
    alias: Option<String>,
}

pub(super) struct Paths {
    common: Common,
    pub(super) filter: Filter,
    /// Only for the people of a funnel.
    funnel: Option<FunnelPaths>,
}

impl Paths {
    fn read(node: &Value) -> Result<Self, ApiError> {
        let funnel = read(node.get("funnelPathsFilter").unwrap_or(&Value::Null))?;
        let filter: Option<Filter> = read(&node["pathsFilter"])?;
        let common = read(node)?;
        let filter = filter.unwrap_or_default();
        if filter
            .step_limit
            .is_some_and(|steps| !(1..=100).contains(&steps))
        {
            let message = "`stepLimit` must be between 1 and 100.";
            return Err(bad(message));
        }
        Ok(Self {
            common,
            filter,
            funnel,
        })
    }

    fn includes(&self) -> &[String] {
        self.filter.include_event_types.as_deref().unwrap_or(&[])
    }

    fn excludes(&self) -> &[String] {
        self.filter.exclude_events.as_deref().unwrap_or(&[])
    }

    /// Whether events of this kind are named by their page or screen.
    fn has(&self, kind: &str) -> bool {
        match self.includes() {
            [] => !self.excludes().iter().any(|name| name == kind),
            kinds => kinds.iter().any(|name| name == kind),
        }
    }

    /// The parameters go from the first `?` to the `#`.
    fn strip(&self, url: &str) -> String {
        let start = match self.filter.strip_query_string {
            Some(true) => url.find('?'),
            _ => None,
        };
        let Some(start) = start else {
            return url.to_owned();
        };
        let rest = url[start..].find('#').map_or("", |end| &url[start + end..]);
        format!("{}{rest}", &url[..start])
    }

    /// Points are written like the pages: without a slash at the end.
    pub(super) fn point(&self, url: Option<&String>) -> Option<String> {
        let url = self.strip(url.filter(|url| !url.is_empty())?);
        match url.strip_suffix('/') {
            Some(short) if !short.is_empty() => Some(short.to_owned()),
            _ => Some(url),
        }
    }

    /// What an event is called in the paths.
    fn item(&self, insight: &Insight<'_>) -> Result<Expr, Error> {
        let event = || field(["event"]);
        let mut item = event();
        if self.has("hogql")
            && let Some(text) = self
                .filter
                .expression
                .as_deref()
                .filter(|text| !text.is_empty())
        {
            item = written(text)?;
        }
        if self.has(PAGE) {
            let mut url = call("ifNull", [property("$current_url"), "".into()]);
            if self.filter.strip_query_string == Some(true) {
                url = call("cutQueryString", [url]);
            }
            let url = call("replaceRegexpAll", [url, "(.)/$".into(), "\\1".into()]);
            item = call("if", [eq(event(), PAGE), url, item]);
        }
        if self.has(SCREEN) {
            item = call("if", [eq(event(), SCREEN), property("$screen_name"), item]);
        }
        item = call("ifNull", [call("toString", [item]), "".into()]);

        let mut replacements = Vec::new();
        if self.filter.path_replacements == Some(true) {
            replacements.extend(insight.target.environment.path_cleaning.iter().cloned());
        }
        let own = self.filter.local_path_cleaning_filters.iter().flatten();
        replacements.extend(
            own.filter_map(|one| Some((one.regex.clone()?, one.alias.clone().unwrap_or_default()))),
        );
        for (pattern, name) in replacements {
            item = call("replaceRegexpAll", [item, pattern.into(), name.into()]);
        }
        Ok(item)
    }

    /// `/product/*` stands for all pages that match it.
    fn grouped(&self, item: &Expr) -> Expr {
        let groupings = self.filter.path_groupings.iter().flatten();
        let mut choices: Vec<Expr> = groupings
            .flat_map(|grouping| {
                let pattern = escape_regex(grouping).replace("\\*", ".*");
                [
                    call("match", [item.clone(), pattern.into()]),
                    grouping.as_str().into(),
                ]
            })
            .collect();
        match choices.is_empty() {
            true => item.clone(),
            false => {
                choices.push(item.clone());
                call("multiIf", choices)
            }
        }
    }

    /// The events that can be steps, with the time `at` and the name `item`.
    pub(super) fn events(
        &self,
        insight: &Insight<'_>,
        range: &Range,
        with_events: bool,
    ) -> Result<SelectBuilder, Error> {
        let event = || field(["event"]);
        let raw = field(["raw_item"]);
        let mut events = select([
            field(["person_id"]).named("person_id"),
            call("toUnixTimestamp64Micro", [field(["timestamp"])]).named("at"),
            self.item(insight)?.named("raw_item"),
            self.grouped(&raw).named("item"),
        ]);
        if with_events {
            events = events.column(seen_event().named("event_seen"));
        }
        let mut events = events
            .from("events")
            .filter(and(range.conditions(&field(["timestamp"]))))
            // Calls of feature flags are no steps.
            .filter(compare(CompareOp::NotEq, event(), "$feature_flag_called"));
        for condition in
            insight.shared_filters(&self.common.properties, self.common.filter_test_accounts)?
        {
            events = events.filter(condition);
        }
        if !self.includes().is_empty() {
            let kinds = self
                .includes()
                .iter()
                .filter_map(|kind| match kind.as_str() {
                    PAGE | SCREEN => Some(eq(event(), kind.as_str())),
                    "custom_event" => Some(not(call("startsWith", [event(), "$".into()]))),
                    _ => None,
                });
            let kinds: Vec<Expr> = kinds.collect();
            if !kinds.is_empty() {
                events = events.filter(or(kinds));
            }
            if !self.excludes().is_empty() {
                let names = self.excludes().iter().map(|name| self.strip(name).into());
                events = events.filter(compare(CompareOp::NotIn, field(["item"]), tuple(names)));
            }
        }
        Ok(events)
    }

    /// One row for each path, with its steps in the list `limited`: when, and where. With
    /// `with_events`, a step also has its event. With `by_number`, a step has the number of
    /// the name instead: see [`named_number`].
    fn limited(
        &self,
        insight: &Insight<'_>,
        range: &Range,
        with_events: bool,
        by_number: bool,
    ) -> Result<Query, Error> {
        // The third part of a step, for finding it in a recording.
        let third = |text: &'static str| if with_events { text } else { "" };
        let name = |text: Expr| match by_number {
            true => named_number(text),
            false => text,
        };
        let template = expr_template;
        let person = || field(["person_id"]).named("person_id");
        let events = self.events(insight, range, with_events)?;
        let of_person = select([
            person(),
            template(
                &format!(
                    "arraySort(groupArray((at, {{name}}{})))",
                    third(", event_seen")
                ),
                &[("name", name(field(["item"])))],
            )?
            .named("steps"),
        ])
        .from_query(events.build(), "events_of_paths")
        .group_by([field(["person_id"])])
        .build();
        let paths = select([
            person(),
            template(
                "arrayJoin(arraySplit((s, pause) -> pause >= {break}, steps, \
                 arrayDifference(arrayMap(s -> s.1, steps))))",
                &[("break", BREAK.into())],
            )?
            .named("path"),
        ])
        .from_query(of_person, "people")
        .build();
        // Of the same step several times in a row, the last one stays.
        let compact = select([
            person(),
            template(
                "arrayFilter((s, next) -> s.2 != next, path, \
                 arrayPopFront(arrayPushBack(arrayMap(s -> s.2, path), {nothing})))",
                &[("nothing", name("".into()))],
            )?
            .named("compact"),
        ])
        .from_query(paths, "paths")
        .build();

        let limit: Expr = self.filter.step_limit.unwrap_or(STEPS).into();
        let half: Expr = (self.filter.step_limit.unwrap_or(STEPS) / 2).into();
        let found = |list: &str, point: String| {
            let text = format!("indexOf(arrayMap(s -> s.2, {list}), {{point}})");
            template(&text, &[("point", name(point.into()))])
        };
        let start = self.point(self.filter.start_point.as_ref());
        let end = self.point(self.filter.end_point.as_ref());
        Ok(match (start, end) {
            (None, None) => select([
                person(),
                template("arraySlice(compact, 1, {limit})", &[("limit", limit)])?.named("limited"),
            ])
            .from_query(compact, "compacted")
            .build(),
            (Some(start), None) => select([
                person(),
                found("compact", start)?.named("place"),
                template("arraySlice(compact, place, {limit})", &[("limit", limit)])?
                    .named("limited"),
            ])
            .from_query(compact, "compacted")
            .filter(compare(CompareOp::Gt, field(["place"]), 0))
            .build(),
            (None, Some(end)) => select([
                person(),
                found("compact", end)?.named("place"),
                template(
                    "arraySlice(compact, greatest(place - {limit}, 0) + 1, least(place, {limit}))",
                    &[("limit", limit)],
                )?
                .named("limited"),
            ])
            .from_query(compact, "compacted")
            .filter(compare(CompareOp::Gt, field(["place"]), 0))
            .build(),
            // Of a path that is too long, the middle is left out.
            (Some(start), Some(end)) => {
                let started = select([
                    person(),
                    found("compact", start)?.named("place"),
                    template("arraySlice(compact, place)", &[])?.named("started"),
                ])
                .from_query(compact, "compacted")
                .filter(compare(CompareOp::Gt, field(["place"]), 0))
                .build();
                let ended = select([
                    person(),
                    found("started", end)?.named("last_place"),
                    template("arraySlice(started, 1, last_place)", &[])?.named("whole"),
                ])
                .from_query(started, "started_paths")
                .filter(compare(CompareOp::Gt, field(["last_place"]), 0))
                .build();
                let shorter = template(
                    &format!(
                        "if(length(whole) > {{limit}}, arrayConcat(arraySlice(whole, 1, {{half}}), \
                         [(whole[1 + {{half}}].1, {{left_out}}{})], \
                         arraySlice(whole, length(whole) - {{half}} + 1)), whole)",
                        third(", whole[1 + {half}].3")
                    ),
                    &[
                        ("limit", limit),
                        ("half", half),
                        ("left_out", name(LEFT_OUT.into())),
                    ],
                )?;
                select([person(), shorter.named("limited")])
                    .from_query(ended, "ended_paths")
                    .build()
            }
        })
    }

    /// One row for each step of a path: `source` and `target` with their places, such as
    /// `2_/pricing`, the microseconds between them, and the last step of the path. The
    /// first step has no source. With `with_events`, `event_seen` is the event of the step.
    fn steps(
        &self,
        insight: &Insight<'_>,
        range: &Range,
        with_events: bool,
    ) -> Result<Query, Error> {
        let third = |text: &'static str| if with_events { text } else { "" };
        let template = expr_template;
        let person = || field(["person_id"]).named("person_id");
        let limited = self.limited(insight, range, with_events, false)?;
        let step = select([
            person(),
            template(
                &format!(
                    "arrayJoin(arrayMap(i -> (
                    if(i = 1, '', concat(toString(i - 1), '_', limited[i - 1].2)),
                    concat(toString(i), '_', limited[i].2),
                    if(i = 1, 0, limited[i].1 - limited[i - 1].1),
                    concat(toString(length(limited)), '_', limited[-1].2){}
                ), arrayEnumerate(limited)))",
                    third(", limited[i].3")
                ),
                &[],
            )?
            .named("step"),
        ])
        .from_query(limited, "limited_paths")
        .build();
        let mut parts = select([
            person(),
            template("step.1", &[])?.named("source"),
            template("step.2", &[])?.named("target"),
            template("step.3", &[])?.named("duration"),
            template("step.4", &[])?.named("last_step"),
        ]);
        if with_events {
            parts = parts.column(template("step.5", &[])?.named("event_seen"));
        }
        Ok(parts.from_query(step, "steps_of_paths").build())
    }
}

/// As in PostHog, paths begin with the first day, also if the range begins later on it.
fn whole_days(range: &Range) -> Range {
    Range {
        from: range.align(range.from),
        ..range.clone()
    }
}

impl Paths {
    /// The most frequent edges. The names of the steps are long texts, and those of millions
    /// of events need much memory and time, so they are counted by number, and only the
    /// names that are shown are looked up. `None` if that cannot tell which ones to show.
    async fn edges_by_number(
        &self,
        insight: &Insight<'_>,
        range: &Range,
        limit: u32,
        (least, most): (Option<i64>, Option<i64>),
    ) -> Result<Option<(Vec<Edge>, Made)>, ApiError> {
        let count = || field(["value"]);
        let limited = self.limited(insight, range, false, true).map_err(hogql)?;
        // The first step has no source.
        let step = expr_template(
            "arrayJoin(arrayMap((s, before, place) -> (place, before.2, s.2, s.1 - before.1), \
             arrayPopFront(limited), arrayPopBack(limited), \
             arrayPopBack(arrayEnumerate(limited))))",
            &[],
        );
        let step = step.map_err(hogql)?.named("step");
        let steps = select([step]).from_query(limited, "limited_paths").build();
        let part = |text: &str| expr_template(text, &[]).map_err(hogql);
        let mut query = select([
            part("step.1")?.named("place"),
            part("step.2")?.named("source"),
            part("step.3")?.named("target"),
            call("count", []).named("value"),
            part("avg(step.4)")?.named("duration_average"),
        ])
        .from_query(steps, "steps")
        .group_by([field(["place"]), field(["source"]), field(["target"])])
        .order_by(count(), Order::Desc)
        .limit(EDGES_BY_NUMBER.max(limit) + 1);
        if let Some(least) = least {
            query = query.having(compare(CompareOp::GtEq, count(), least));
        }
        if let Some(most) = most {
            query = query.having(compare(CompareOp::LtEq, count(), most));
        }
        let answer = insight.run(&query.build(), insight.age(range)).await?;
        let mut rows: Vec<[i64; 4]> = Vec::new();
        let mut times = Vec::new();
        for row in &answer.rows.rows {
            rows.push([int(&row[0]), int(&row[1]), int(&row[2]), int(&row[3])]);
            times.push(number(row.get(4)));
        }
        // All that are as frequent as the last one that is shown must be there, since the
        // names decide between them.
        let shown = (limit as usize).min(rows.len());
        let last = shown.checked_sub(1).map_or(0, |last| rows[last][3]);
        let is_cut = rows.len() > EDGES_BY_NUMBER.max(limit) as usize;
        if is_cut && rows.last().is_some_and(|row| row[3] == last) {
            return Ok(None);
        }
        let wanted = rows.iter().take_while(|row| row[3] >= last).count();
        rows.truncate(wanted);
        if rows.is_empty() {
            return Ok(Some((vec![], Made::of(&answer))));
        }
        let numbers: HashSet<i64> = rows.iter().flat_map(|row| [row[1], row[2]]).collect();
        let mut numbers: Vec<i64> = numbers.into_iter().collect();
        // The same query for the same names, for the kept results.
        numbers.sort_unstable();
        let events = self.events(insight, range, false).map_err(hogql)?;
        let left_out = select([
            named_number(LEFT_OUT.into()).named("number"),
            Expr::from(LEFT_OUT).named("name"),
        ]);
        let names = select([
            named_number(field(["item"])).named("number"),
            call("any", [field(["item"])]).named("name"),
        ])
        .from_query(events.build(), "events_of_paths")
        .filter(is_in(
            field(["number"]),
            numbers.into_iter().map(Expr::from),
        ))
        .group_by([field(["number"])])
        .build();
        let names = union_all([names, left_out.build()]);
        let names = insight.run(&names, insight.age(range)).await?;
        let names: HashMap<i64, &str> = names
            .rows
            .rows
            .iter()
            .filter_map(|row| Some((int(&row[0]), row[1].as_str()?)))
            .collect();
        let name = |place: i64, number: i64| {
            let name = names.get(&number).copied().unwrap_or_default();
            format!("{place}_{name}")
        };
        let mut edges: Vec<Edge> = rows
            .iter()
            .zip(times)
            .map(|([place, source, target, value], microseconds)| Edge {
                source: name(*place, *source),
                target: name(place + 1, *target),
                value: *value,
                microseconds,
            })
            .collect();
        sort(&mut edges);
        edges.truncate(limit as usize);
        Ok(Some((edges, Made::of(&answer))))
    }

    /// The same with the names in the query, for the case that thousands of edges are as
    /// frequent as the last one that is shown. Then only the names tell which ones to show.
    async fn edges_by_name(
        &self,
        insight: &Insight<'_>,
        range: &Range,
        limit: u32,
        (least, most): (Option<i64>, Option<i64>),
    ) -> Result<(Vec<Edge>, Made), ApiError> {
        let count = || field(["value"]);
        let mut query = select([
            field(["source"]).named("source"),
            field(["target"]).named("target"),
            call("count", []).named("value"),
            call("avg", [field(["duration"])]).named("duration_average"),
        ])
        .from_query(self.steps(insight, range, false).map_err(hogql)?, "steps")
        .filter(compare(CompareOp::NotEq, field(["source"]), ""))
        .group_by([field(["source"]), field(["target"])])
        .order_by(count(), Order::Desc)
        .order_by(field(["source"]), Order::Asc)
        .order_by(field(["target"]), Order::Asc)
        .limit(limit);
        if let Some(least) = least {
            query = query.having(compare(CompareOp::GtEq, count(), least));
        }
        if let Some(most) = most {
            query = query.having(compare(CompareOp::LtEq, count(), most));
        }
        let answer = insight.run(&query.build(), insight.age(range)).await?;
        let edges: Vec<Edge> = answer
            .rows
            .rows
            .iter()
            .map(|row| Edge {
                source: row[0].as_str().unwrap_or_default().to_owned(),
                target: row[1].as_str().unwrap_or_default().to_owned(),
                value: int(&row[2]),
                microseconds: number(row.get(3)),
            })
            .collect();
        Ok((edges, Made::of(&answer)))
    }
}

/// The most frequent first, and equal ones by name.
fn sort(edges: &mut [Edge]) {
    edges.sort_by(|a, b| {
        let names = |edge: &Edge| (edge.source.clone(), edge.target.clone());
        b.value.cmp(&a.value).then_with(|| names(a).cmp(&names(b)))
    });
}

pub(super) async fn run(insight: &Insight<'_>, node: &Value) -> Result<QueryResponse, ApiError> {
    let paths = Paths::read(node)?;
    let range = insight
        .range(&paths.common.dates(), Interval::Day, &[])
        .await?;
    let limit = paths.filter.edge_limit.filter(|limit| *limit > 0);
    let limit = limit.unwrap_or(EDGES).min(10_000);
    let least = paths.filter.min_edge_weight.filter(|weight| *weight > 0);
    let most = paths.filter.max_edge_weight.filter(|weight| *weight > 0);
    let (edges, made) = if let Some(of) = &paths.funnel {
        let (mut edges, made) = paths.funnel_edges(insight, of, &whole_days(&range)).await?;
        edges.retain(|edge| {
            least.is_none_or(|least| edge.value >= least)
                && most.is_none_or(|most| edge.value <= most)
        });
        sort(&mut edges);
        edges.truncate(limit as usize);
        (edges, made)
    } else {
        let (days, weights) = (whole_days(&range), (least, most));
        match paths
            .edges_by_number(insight, &days, limit, weights)
            .await?
        {
            Some(found) => found,
            None => paths.edges_by_name(insight, &days, limit, weights).await?,
        }
    };
    let results = connected(edges).into_iter().map(|edge| {
        json!({
            "source": edge.source, "target": edge.target, "value": edge.value,
            "average_conversion_time": edge.microseconds / 1000.0,
        })
    });
    let mut response = made.response(results.collect::<Value>());
    let resolved = resolved(&range);
    response
        .more
        .insert("resolved_date_range".to_owned(), resolved);
    Ok(response)
}

/// A number for the name of a step, of 63 bits, since that is what whole numbers have in
/// HogQL. Two of a million names have the same one with a chance of 1 to 18 million.
fn named_number(name: Expr) -> Expr {
    let number = call("cityHash64", [name]);
    call("bitAnd", [number, Expr::from(i64::MAX)])
}

/// What is needed to find an event in a recording.
fn seen_event() -> Expr {
    tuple([
        field(["timestamp"]),
        field(["uuid"]),
        field(["$session_id"]),
        call("ifNull", [property("$window_id"), "".into()]),
    ])
}

pub(super) struct Edge {
    pub source: String,
    pub target: String,
    pub value: i64,
    pub microseconds: f64,
}

/// Only what can be reached from a first step. The limit can cut off the way there.
fn connected(edges: Vec<Edge>) -> Vec<Edge> {
    let mut targets: HashMap<&str, Vec<&str>> = HashMap::new();
    for edge in &edges {
        targets.entry(&edge.source).or_default().push(&edge.target);
    }
    let mut open: Vec<&str> = targets
        .keys()
        .copied()
        .filter(|source| source.starts_with("1_"))
        .collect();
    let mut seen = HashSet::new();
    while let Some(step) = open.pop() {
        if seen.insert(step.to_owned()) {
            open.extend(targets.get(step).into_iter().flatten());
        }
    }
    edges
        .into_iter()
        .filter(|edge| seen.contains(&edge.source))
        .collect()
}

/// The same for the people of a funnel. `None` if the paths are those of everyone.
pub(super) async fn funnel_actors(
    insight: &Insight<'_>,
    node: &Value,
) -> Result<Option<Vec<String>>, ApiError> {
    let paths = Paths::read(node)?;
    let Some(of) = &paths.funnel else {
        return Ok(None);
    };
    let range = insight
        .range(&paths.common.dates(), Interval::Day, &[])
        .await?;
    Ok(Some(
        paths
            .funnel_persons(insight, of, &whole_days(&range))
            .await?,
    ))
}

/// Who went from `pathStartKey` to `pathEndKey`, or stopped at `pathDropoffKey`. With
/// `with_events`, `matching_events` has up to a hundred steps of each person, as
/// (time, uuid, session, window).
pub(super) async fn actors(
    insight: &Insight<'_>,
    node: &Value,
    with_events: bool,
) -> Result<Query, ApiError> {
    let paths = Paths::read(node)?;
    let range = insight
        .range(&paths.common.dates(), Interval::Day, &[])
        .await?;
    let mut query = select([
        field(["person_id"]).named("actor_id"),
        call("count", []).named("event_count"),
    ])
    .from_query(
        paths
            .steps(insight, &whole_days(&range), with_events)
            .map_err(hogql)?,
        "steps",
    )
    .group_by([field(["person_id"])]);
    if with_events {
        query = query.column(
            call_with("groupUniqArray", [100.into()], [field(["event_seen"])])
                .named("matching_events"),
        );
    }
    let filter = &paths.filter;
    if let Some(key) = &filter.path_dropoff_key {
        query = query
            .filter(eq(field(["last_step"]), key.as_str()))
            .filter(eq(field(["target"]), key.as_str()));
    } else {
        for (name, key) in [
            ("source", &filter.path_start_key),
            ("target", &filter.path_end_key),
        ] {
            if let Some(key) = key {
                query = query.filter(eq(field([name]), key.as_str()));
            }
        }
    }
    Ok(query.build())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_are_like_pages() {
        let paths = |strip| Paths {
            funnel: None,
            common: Common::default(),
            filter: Filter {
                strip_query_string: Some(strip),
                ..Filter::default()
            },
        };
        for (strip, url, expected) in [
            (false, "/", "/"),
            (false, "/a/", "/a"),
            (false, "/a/?b=1", "/a/?b=1"),
            (true, "/a/?b=1", "/a"),
            (true, "/a?b=1#c?d", "/a#c?d"),
        ] {
            let found = paths(strip).point(Some(&url.to_owned()));
            assert_eq!(found.as_deref(), Some(expected), "{url}");
        }
    }

    #[test]
    fn steps_without_a_beginning_are_left_out() {
        let edge = |source: &str, target: &str| Edge {
            source: source.to_owned(),
            target: target.to_owned(),
            value: 1,
            microseconds: 0.0,
        };
        let kept = connected(vec![
            edge("1_a", "2_b"),
            edge("2_b", "3_c"),
            edge("2_x", "3_y"),
        ]);
        let kept: Vec<&str> = kept.iter().map(|edge| edge.source.as_str()).collect();
        assert_eq!(kept, ["1_a", "2_b"]);
    }
}
