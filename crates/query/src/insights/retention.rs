//! `RetentionQuery`: who comes back after the interval in which they began.
//!
//! The base query gives a row for each person, each interval in which they began, and each
//! distance in intervals at which they came back. Counting and listing persons both use it.

use std::collections::{BTreeMap, HashMap, HashSet};

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use chrono::Duration;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::actors::Selection;
use super::breakdown::{OTHER, written};
use super::nodes::{Node, id};
use super::places::{Common, MAX_BITS, bits, check_group, has_group, int, listed};
use super::range::{Bucket, Interval, Range};
use super::{Insight, Made, bad, hogql, number, read};
use crate::execute::write_time;
use crate::filters::{is_empty, wrong};
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;

const INTERVALS: i64 = 7;
const MAX_INTERVALS: i64 = 100;
const MAX_CELLS: i64 = 100_000;
const BREAKDOWN_LIMIT: i64 = 25;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Filter {
    period: Option<String>,
    total_intervals: Option<i64>,
    retention_type: Option<String>,
    target_entity: Option<Entity>,
    returning_entity: Option<Entity>,
    cumulative: Option<bool>,
    minimum_occurrences: Option<i64>,
    retention_custom_brackets: Option<Vec<f64>>,
    /// `24_hour_windows` counts from the moment of the first event.
    time_window_mode: Option<String>,
    aggregation_type: Option<String>,
    aggregation_property: Option<String>,
    aggregation_property_type: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Begin {
    /// In every interval with the event.
    Recurring,
    /// With the first event that matches the filters.
    FirstMatching,
    /// With the first event of the name, if it matches the filters.
    FirstEver,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sum {
    Total,
    Average,
}

struct Retention {
    common: Common,
    filter: Filter,
    breakdown: Option<Breakdown>,
    breakdown_limit: i64,
    begin: Begin,
    sum: Option<Sum>,
    /// Whole intervals.
    range: Range,
    /// The intervals that people can begin in.
    beginnings: Vec<Bucket>,
    /// How many intervals ahead are looked at.
    ahead: i64,
}

/// An event or action, as retention writes it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Entity {
    id: Value,
    r#type: Option<String>,
    properties: Value,
}

impl Entity {
    fn node(entity: Option<&Self>) -> Node {
        let Some(entity) = entity else {
            return Node {
                kind: "EventsNode".to_owned(),
                event: Some("$pageview".to_owned()),
                ..Node::default()
            };
        };
        let kind = match entity.r#type.as_deref() {
            None | Some("events") => "EventsNode",
            Some("actions") => "ActionsNode",
            Some("data_warehouse") => "DataWarehouseNode",
            Some(other) => other,
        };
        Node {
            kind: kind.to_owned(),
            // Without a name, all events.
            event: entity.id.as_str().map(str::to_owned),
            id: entity.id.clone(),
            properties: entity.properties.clone(),
            ..Node::default()
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct BreakdownInput {
    breakdown: Value,
    breakdown_type: Option<String>,
    breakdown_group_type_index: Option<u8>,
    breakdowns: Option<Vec<OneBreakdown>>,
    breakdown_limit: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct OneBreakdown {
    r#type: Option<String>,
    property: Value,
    group_type_index: Option<u8>,
}

#[derive(Debug, Clone)]
enum Breakdown {
    /// Text; empty if the event has no value.
    Value(Expr),
    /// 0 is everyone.
    Cohorts(Vec<i64>),
}

impl BreakdownInput {
    /// As in PostHog, only the first breakdown counts, except for cohorts.
    fn read(&self) -> Result<Option<Breakdown>, Error> {
        let list = match &self.breakdowns {
            Some(list) if !list.is_empty() => list.clone(),
            _ if self.breakdown.is_null() => return Ok(None),
            _ => {
                let cohorts = self.breakdown_type.as_deref() == Some("cohort");
                let values = match &self.breakdown {
                    Value::Array(values) if cohorts => values.clone(),
                    value => vec![value.clone()],
                };
                let one = |property| OneBreakdown {
                    r#type: self.breakdown_type.clone(),
                    property,
                    group_type_index: self.breakdown_group_type_index,
                };
                values.into_iter().map(one).collect()
            }
        };
        let is_cohort = |one: &&OneBreakdown| one.r#type.as_deref() == Some("cohort");
        let cohorts: Vec<&OneBreakdown> = list.iter().filter(is_cohort).collect();
        if !cohorts.is_empty() {
            let ids = cohorts.iter().map(|one| match &one.property {
                Value::String(text) if text == "all" => Some(0),
                other => id(other),
            });
            let ids = ids.collect::<Option<Vec<i64>>>();
            let ids = ids.ok_or_else(|| wrong("A cohort breakdown needs the ids of cohorts."))?;
            return Ok(Some(Breakdown::Cohorts(ids)));
        }
        let Some(first) = list.first() else {
            return Ok(None);
        };
        let name = match &first.property {
            Value::String(name) => name.as_str(),
            Value::Array(names) => match names.as_slice() {
                [Value::String(name)] => name.as_str(),
                _ => return Err(wrong("Only one property can be broken down at a time.")),
            },
            _ => return Err(wrong("A breakdown needs the name of a property.")),
        };
        let value = match first.r#type.as_deref().unwrap_or("event") {
            "event" => property(name),
            "event_metadata" => field([name]),
            "person" => person_property(name),
            "session" => field(["session", name]),
            "group" => {
                let group = check_group(first.group_type_index)?;
                let group = group.ok_or_else(|| wrong("A group breakdown needs a group type."))?;
                field([&format!("group_{group}"), "properties", name])
            }
            "hogql" => written(name)?,
            kind => {
                return Err(wrong(format!(
                    "Breakdowns by `{kind}` are not supported here."
                )));
            }
        };
        let text = call("ifNull", [call("toString", [value]), "".into()]);
        Ok(Some(Breakdown::Value(text)))
    }
}

/// The same events, whatever they are called.
fn is_same(one: &Node, other: &Node) -> bool {
    let no_filters = is_empty(&one.properties) && is_empty(&other.properties);
    (&one.kind, &one.id, &one.event) == (&other.kind, &other.id, &other.event)
        && (no_filters || one.properties == other.properties)
}

fn template(text: &str, values: &[(&str, Expr)]) -> Result<Expr, Error> {
    expr_template(text, values)
}

impl Retention {
    async fn read(insight: &Insight<'_>, node: &Value) -> Result<Self, ApiError> {
        let filter: Option<Filter> = read(&node["retentionFilter"])?;
        let filter = filter.unwrap_or_default();
        let common: Common = read(node)?;
        let interval = match filter.period.as_deref().unwrap_or("Day") {
            "Hour" | "hour" => Interval::Hour,
            "Day" | "day" => Interval::Day,
            "Week" | "week" => Interval::Week,
            "Month" | "month" => Interval::Month,
            _ => return Err(bad("`period` must be Hour, Day, Week or Month.")),
        };
        let total = filter.total_intervals.filter(|total| *total != 0);
        let total = total.unwrap_or(INTERVALS);
        if !(1..=MAX_INTERVALS).contains(&total) {
            return Err(bad("`totalIntervals` must be between 1 and 100."));
        }
        let begin = match filter.retention_type.as_deref() {
            None | Some("retention_recurring") => Begin::Recurring,
            Some("retention_first_time") => Begin::FirstMatching,
            Some("retention_first_ever_occurrence") => Begin::FirstEver,
            Some(_) => return Err(bad("There is no such `retentionType`.")),
        };
        let has_property = filter
            .aggregation_property
            .as_deref()
            .is_some_and(|name| !name.is_empty());
        let sum = match filter.aggregation_type.as_deref() {
            Some("sum") if has_property => Some(Sum::Total),
            Some("avg") if has_property => Some(Sum::Average),
            _ => None,
        };
        let rolling = filter.time_window_mode.as_deref() == Some("24_hour_windows");
        let cumulative = filter.cumulative == Some(true);
        if rolling && cumulative {
            return Err(bad(
                "Cumulative retention does not work with 24 hour windows.",
            ));
        }
        if sum.is_some() && (rolling || cumulative) {
            return Err(bad(
                "A sum or average of a property works neither with 24 hour windows nor with \
                 cumulative retention.",
            ));
        }

        let mut dates = common.dates();
        // Also a start in the middle of an interval counts as the whole one, and windows
        // end in the middle of a day, so only the end can be cut off.
        let whole_only = dates.exclude_incomplete_periods == Some(true) && !rolling;
        dates.exclude_incomplete_periods = None;
        dates.days_of_week = None;
        let given = insight.range(&dates, interval, &[]).await?;
        let micro = Duration::microseconds(1);
        let has_start = dates
            .date_from
            .as_deref()
            .is_some_and(|text| !text.is_empty());
        let mut end = given.to;
        if whole_only {
            let now = given.clock.now.with_timezone(&given.clock.timezone);
            let current = given.align(now.naive_local());
            if end >= current && (!has_start || current - micro >= given.from) {
                end = current - micro;
            }
        }
        let end = given.align(interval.shift(end, 1));
        let from = match has_start {
            true => given.from,
            // Old insights have no start.
            false => interval.shift(end, -(total as i32)),
        };
        let range = Range {
            from: given.align(from),
            to: end - micro,
            is_widened: true,
            ..given
        };
        let beginnings = match range.to > range.from {
            true => range.buckets().map_err(bad)?,
            false => vec![],
        };
        let brackets = filter.retention_custom_brackets.iter().flatten();
        let mut size = 0;
        for bracket in brackets {
            if !(1.0..=10_000.0).contains(bracket) {
                return Err(bad("Brackets must be whole numbers, from 1."));
            }
            size += *bracket as i64;
        }
        let ahead = if size > 0 { size } else { total };
        let divided: Option<BreakdownInput> = read(&node["breakdownFilter"])?;
        let divided = divided.unwrap_or_default();
        let breakdown = divided.read().map_err(hogql)?;
        let retention = Self {
            common,
            filter,
            breakdown,
            breakdown_limit: divided.breakdown_limit.unwrap_or(BREAKDOWN_LIMIT),
            begin,
            sum,
            range,
            beginnings,
            ahead,
        };
        if retention.beginnings.len() as i64 * retention.columns() > MAX_CELLS {
            return Err(bad(
                "The date range has too many intervals. Choose a longer period.",
            ));
        }
        Ok(retention)
    }

    fn brackets(&self) -> &[f64] {
        self.filter
            .retention_custom_brackets
            .as_deref()
            .unwrap_or(&[])
    }

    fn is_rolling(&self) -> bool {
        self.filter.time_window_mode.as_deref() == Some("24_hour_windows")
    }

    /// How many distances are shown, with 0.
    fn columns(&self) -> i64 {
        match self.brackets().len() {
            0 => self.ahead,
            brackets => brackets as i64 + 1,
        }
    }

    fn labels(&self) -> Vec<String> {
        let unit = self.range.interval.name();
        if self.brackets().is_empty() {
            return (0..self.ahead)
                .map(|index| format!("{unit} {index}"))
                .collect();
        }
        let mut labels = vec![format!("{unit} 0")];
        let mut first = 1;
        for size in self.brackets() {
            let last = first + *size as i64 - 1;
            labels.push(match first == last {
                true => format!("{unit} {first}"),
                false => format!("{unit} {first}-{last}"),
            });
            first = last + 1;
        }
        labels
    }

    fn series(&self) -> (Node, Node) {
        let filter = &self.filter;
        (
            Entity::node(filter.target_entity.as_ref()),
            Entity::node(filter.returning_entity.as_ref()),
        )
    }

    fn in_range(&self) -> Expr {
        and(self.range.conditions(&field(["timestamp"])))
    }

    /// The conditions for events that the base query reads.
    fn events(&self, insight: &Insight<'_>, cohort: Option<i64>) -> Result<Vec<Expr>, Error> {
        let (starts, returns) = self.series();
        let returns = returns.condition(insight.target)?;
        let mut conditions =
            insight.shared_filters(&self.common.properties, self.common.filter_test_accounts)?;
        match self.begin {
            Begin::Recurring => {
                conditions.push(self.in_range());
                conditions.push(or([starts.condition(insight.target)?, returns]));
            }
            // The first event can be older than the range, but nobody returns before it.
            begin => {
                let starts = match begin {
                    Begin::FirstEver => {
                        starts.which(insight.target)?.unwrap_or_else(|| true.into())
                    }
                    _ => starts.condition(insight.target)?,
                };
                let recent = compare(CompareOp::GtEq, field(["timestamp"]), self.range.start());
                if !self.is_rolling() {
                    conditions.push(compare(
                        CompareOp::LtEq,
                        field(["timestamp"]),
                        self.range.end(),
                    ));
                }
                conditions.push(or([starts, and([returns, recent])]));
            }
        }
        conditions.extend(has_group(self.common.group()?));
        if let Some(id) = cohort.filter(|id| *id != 0) {
            conditions.push(compare(CompareOp::InCohort, field(["person_id"]), id));
        }
        Ok(conditions)
    }

    /// The time of the event that someone begins with, if that is only one. Far in the past
    /// if there is none. Second, what must be true for it to count.
    fn anchor(&self, insight: &Insight<'_>) -> Result<(Expr, Expr), Error> {
        let (starts, _) = self.series();
        let first = |condition| call("minIf", [field(["timestamp"]), condition]);
        let matching = first(starts.condition(insight.target)?);
        let counts = match self.begin {
            Begin::FirstEver => eq(
                first(starts.which(insight.target)?.unwrap_or_else(|| true.into())),
                matching.clone(),
            ),
            _ => true.into(),
        };
        let counts = and([
            compare(CompareOp::GtEq, matching.clone(), self.range.start()),
            compare(CompareOp::LtEq, matching.clone(), self.range.end()),
            counts,
        ]);
        Ok((matching, counts))
    }

    /// `actor_id`, `place` (the interval in which they began), `distance`, and if wanted
    /// `value` and `breakdown_value`.
    fn base(&self, insight: &Insight<'_>) -> Result<Query, Error> {
        let query = match &self.breakdown {
            Some(Breakdown::Cohorts(ids)) => {
                let each = ids.iter().map(|id| {
                    let name = Expr::from(id.to_string());
                    self.one_base(insight, Some(name), Some(*id))
                });
                union_all(each.collect::<Result<Vec<_>, _>>()?)
            }
            Some(Breakdown::Value(value)) => self.one_base(insight, Some(value.clone()), None)?,
            None => self.one_base(insight, None, None)?,
        };
        if self.filter.cumulative != Some(true) {
            return Ok(query);
        }
        // Who came back later counts for everything before.
        let mut last = select([
            field(["actor_id"]).named("actor_id"),
            field(["place"]).named("place"),
            call("max", [field(["distance"])]).named("last_distance"),
        ])
        .from_query(query, "distances")
        .group_by([field(["actor_id"]), field(["place"])]);
        let mut all = select([
            field(["actor_id"]).named("actor_id"),
            field(["place"]).named("place"),
            template("arrayJoin(range(0, last_distance + 1))", &[])?.named("distance"),
        ]);
        if self.breakdown.is_some() {
            let value = || field(["breakdown_value"]);
            last = last
                .column(value().named("breakdown_value"))
                .group_by([value()]);
            all = all.column(value().named("breakdown_value"));
        }
        Ok(all.from_query(last.build(), "last_distances").build())
    }

    fn one_base(
        &self,
        insight: &Insight<'_>,
        breakdown: Option<Expr>,
        cohort: Option<i64>,
    ) -> Result<Query, Error> {
        match self.is_rolling() {
            true => self.rolling(insight, breakdown, cohort),
            false => self.fixed(insight, breakdown, cohort),
        }
    }

    /// Intervals of the calendar.
    fn fixed(
        &self,
        insight: &Insight<'_>,
        breakdown: Option<Expr>,
        cohort: Option<i64>,
    ) -> Result<Query, Error> {
        let (starts, returns) = self.series();
        let is_same = is_same(&starts, &returns);
        let time = || field(["timestamp"]);
        let starting = and([starts.condition(insight.target)?, self.in_range()]);
        let returning = and([returns.condition(insight.target)?, self.in_range()]);
        let place = self.range.place(self.range.from, time())?;
        let place = || place.clone();
        let minimum = self.filter.minimum_occurrences.unwrap_or(1);
        let places = self.beginnings.len();
        let has_bits = places <= MAX_BITS;
        let (anchor, counts) = self.anchor(insight)?;
        let start_places = match self.begin {
            Begin::Recurring if has_bits => listed(bits(place(), Some(starting.clone()))?, places)?,
            Begin::Recurring => call("groupUniqArrayIf", [place(), starting.clone()]),
            _ => {
                let one = array([self.range.place(self.range.from, anchor)?]);
                call("if", [counts, one, array([])])
            }
        };
        // Every return, if they are counted.
        let return_places = match minimum > 1 && self.sum.is_none() {
            true => call("groupArrayIf", [place(), returning.clone()]),
            false if has_bits => listed(bits(place(), Some(returning.clone()))?, places)?,
            false => call("groupUniqArrayIf", [place(), returning.clone()]),
        };
        let mut people = select([
            self.common.actor()?.named("actor_id"),
            call("arraySort", [start_places]).named("starts"),
            return_places.named("returns"),
        ])
        .from("events")
        .group_by([field(["actor_id"])]);
        if self.sum.is_some() {
            let name = self
                .filter
                .aggregation_property
                .as_deref()
                .unwrap_or_default();
            let value = match self.filter.aggregation_property_type.as_deref() {
                Some("person") => person_property(name),
                None | Some("event") => property(name),
                Some(_) => return Err(wrong("Only event and person properties can be added up.")),
            };
            let value = call("ifNull", [call("toFloat", [value]), 0.0.into()]);
            let all = |value: Expr, condition: Expr| {
                call("groupArrayIf", [tuple([place(), value, time()]), condition])
            };
            let start_values = match is_same {
                true => all(value.clone(), starting),
                // Only when they began in each interval matters, and there can be thousands
                // of events for each person.
                false => {
                    let first = [array([place()]), array([time()]), starting];
                    let first = call("minMappedArraysIf", first);
                    template(
                        "arrayMap((p, t) -> (p, 0., t), tupleElement({first}, 1), tupleElement({first}, 2))",
                        &[("first", first)],
                    )?
                }
            };
            // The property is read only for the events that count, since that is slow.
            let value = call("if", [returning.clone(), value, 0.0.into()]);
            people = people
                .column(start_values.named("start_values"))
                .column(all(value, returning).named("return_values"));
        }
        for condition in self.events(insight, cohort)? {
            people = people.filter(condition);
        }
        if let Some(value) = &breakdown {
            people = match (self.begin, cohort) {
                // Everyone has one value: that of their first event. Otherwise they
                // could be there for the first time with each value.
                (Begin::FirstEver, None) => {
                    let first = call(
                        "argMinIf",
                        [
                            value.clone(),
                            time(),
                            starts.which(insight.target)?.unwrap_or_else(|| true.into()),
                        ],
                    );
                    people.column(first.named("breakdown_value"))
                }
                (_, None) => people
                    .column(value.clone().named("breakdown_value"))
                    .group_by([field(["breakdown_value"])]),
                _ => people,
            };
        }

        let own = |name: &str| field([name]).named(name);
        let mut each = select([
            own("actor_id"),
            own("starts"),
            call("arrayJoin", [field(["starts"])]).named("place"),
        ]);
        each = match self.sum {
            Some(_) => each
                .column(own("start_values"))
                .column(own("return_values")),
            None if minimum > 1 => each.column(
                template(
                    "arrayFilter(x -> countEqual(returns, x) >= {minimum}, arrayDistinct(returns))",
                    &[("minimum", minimum.into())],
                )?
                .named("enough_returns"),
            ),
            None => each.column(field(["returns"]).named("enough_returns")),
        };
        // The name of a cohort is the same for all its rows.
        let value = match cohort {
            Some(_) => breakdown,
            None => breakdown.map(|_| field(["breakdown_value"])),
        };
        if let Some(value) = value {
            each = each.column(value.named("breakdown_value"));
        }
        let each = each.from_query(people.build(), "people").build();

        let ahead = || ("ahead", Expr::from(self.ahead));
        let distances = match (self.sum, self.brackets()) {
            // Someone who begins and returns with the same event has the value of their
            // interval 0 once.
            (Some(_), _) if is_same => template(
                "arrayConcat(
                    arrayMap(e -> (e.1 - place, e.2), arrayFilter(e -> e.1 = place, start_values)),
                    arrayMap(e -> (e.1 - place, e.2),
                        arrayFilter(e -> e.1 > place AND e.1 - place < {ahead}, return_values))
                )",
                &[ahead()],
            )?,
            // Otherwise beginning is worth nothing, and what comes after it counts, also
            // in the same interval.
            (Some(_), _) => template(
                "arrayConcat(
                    arrayMap(e -> (e.1 - place, 0.), arrayFilter(e -> e.1 = place, start_values)),
                    arrayMap(e -> (e.1 - place, e.2), arrayFilter(e ->
                        e.1 - place < {ahead} AND (e.1 > place OR (e.1 = place AND e.3 > arrayMin(
                            arrayMap(s -> s.3, arrayFilter(s -> s.1 = place, start_values))))),
                        return_values))
                )",
                &[ahead()],
            )?,
            (None, []) => template(
                "arrayConcat([0], arrayFilter(d -> d > 0 AND d < {ahead},
                    arrayMap(r -> r - place, enough_returns)))",
                &[ahead()],
            )?,
            (None, brackets) => {
                // As in PostHog, counted from the first interval in which someone began, also
                // if they began again in a later one.
                let distance = || template("r - starts[1]", &[]);
                let mut choices = vec![compare(CompareOp::LtEq, distance()?, 0), Expr::from(-1)];
                let mut last = 0;
                for (index, size) in brackets.iter().enumerate() {
                    last += *size as i64;
                    choices.push(compare(CompareOp::LtEq, distance()?, last));
                    choices.push((index as i64 + 1).into());
                }
                choices.push((-1).into());
                let bracket = lambda(["r"], call("multiIf", choices));
                let brackets = call("arrayMap", [bracket, field(["enough_returns"])]);
                template(
                    "arrayConcat([0], arrayDistinct(arrayFilter(b -> b > 0, {brackets})))",
                    &[("brackets", brackets)],
                )?
            }
        };
        let mut rows = select([own("actor_id"), own("place")]);
        if self.breakdown.is_some() {
            rows = rows.column(own("breakdown_value"));
        }
        let distances = call("arrayJoin", [distances]);
        if self.sum.is_none() {
            let rows = rows.column(distances.named("distance"));
            return Ok(rows.from_query(each, "beginnings").build());
        }
        let rows = rows.column(distances.named("entry"));
        let rows = rows.from_query(each, "beginnings").build();
        let mut parts = select([
            own("actor_id"),
            own("place"),
            template("entry.1", &[])?.named("distance"),
            template("entry.2", &[])?.named("value"),
        ]);
        if self.breakdown.is_some() {
            parts = parts.column(own("breakdown_value"));
        }
        Ok(parts.from_query(rows, "entries").build())
    }

    /// Windows that begin with the first event of each person. As in PostHog, everyone
    /// begins only once, and a day is the 24th change of the hour after that.
    fn rolling(
        &self,
        insight: &Insight<'_>,
        breakdown: Option<Expr>,
        cohort: Option<i64>,
    ) -> Result<Query, Error> {
        let (starts, returns) = self.series();
        let (unit, size) = match self.range.interval {
            Interval::Hour => ("hour", 1),
            Interval::Week => ("day", 7),
            Interval::Month => ("day", 30),
            _ => ("hour", 24),
        };
        let time = || field(["timestamp"]);
        let value = match (&breakdown, cohort) {
            (Some(value), None) => value.clone(),
            _ => "".into(),
        };
        let (anchor, counts) = self.anchor(insight)?;
        let entry = tuple([time(), returns.condition(insight.target)?, value.clone()]);
        let mut people = select([
            self.common.actor()?.named("actor_id"),
            anchor.named("began"),
            call("groupArray", [entry]).named("entries"),
        ])
        .from("events")
        .group_by([field(["actor_id"])])
        .having(counts);
        if self.begin == Begin::FirstEver {
            let first = call(
                "argMinIf",
                [
                    value,
                    time(),
                    starts.which(insight.target)?.unwrap_or_else(|| true.into()),
                ],
            );
            people = people.column(first.named("first_value"));
        }
        for condition in self.events(insight, cohort)? {
            people = people.filter(condition);
        }
        let own = |name: &str| field([name]).named(name);
        let mut entries = select([
            own("actor_id"),
            own("began"),
            template("arrayJoin(arrayFilter(e -> e.1 >= began, entries))", &[])?.named("entry"),
        ]);
        if self.begin == Begin::FirstEver {
            entries = entries.column(own("first_value"));
        }
        let entries = entries.from_query(people.build(), "people").build();
        let window = |from: Expr, to: Expr| {
            let units = self.range.difference(unit, from, to);
            call("intDiv", [units, size.into()])
        };
        let at = template("entry.1", &[])?;
        let distance = call(
            "if",
            [
                template("entry.2", &[])?,
                window(field(["began"]), at),
                0.into(),
            ],
        );
        let mut rows = select([
            own("actor_id"),
            window(self.range.start().into(), field(["began"])).named("place"),
            // Someone who began is there at 0, also without a return.
            call(
                "arrayJoin",
                [call("arrayDistinct", [array([0.into(), distance])])],
            )
            .named("distance"),
        ]);
        if let Some(name) = breakdown {
            let value = match (cohort, self.begin) {
                (Some(_), _) => name,
                (None, Begin::FirstEver) => field(["first_value"]),
                (None, _) => template("entry.3", &[])?,
            };
            rows = rows.column(value.named("breakdown_value"));
        }
        Ok(rows.from_query(entries, "entries").build())
    }
}

/// Counts and sums by the place and the distance.
type Cells = HashMap<(i64, i64), (i64, f64)>;

fn add(cells: &mut Cells, key: (i64, i64), count: i64, value: f64) {
    let cell = cells.entry(key).or_default();
    cell.0 += count;
    cell.1 += value;
}

pub(super) async fn run(insight: &Insight<'_>, node: &Value) -> Result<QueryResponse, ApiError> {
    let retention = Retention::read(insight, node).await?;
    let own = |name: &str| field([name]).named(name);
    // Everyone has a distance only once, except for a sum and in windows of 24 hours.
    let people = match retention.sum.is_some() || retention.is_rolling() {
        true => call("uniqExact", [field(["actor_id"])]),
        false => call("count", []),
    };
    let mut query = select([own("place"), own("distance"), people.named("people")])
        .group_by([field(["place"]), field(["distance"])])
        .filter(compare(
            CompareOp::Lt,
            field(["distance"]),
            retention.columns(),
        ));
    query = query.column(match retention.sum {
        Some(_) => call("sum", [field(["value"])]).named("total"),
        None => Expr::from(0).named("total"),
    });
    if retention.breakdown.is_some() {
        query = query
            .column(own("breakdown_value"))
            .group_by([field(["breakdown_value"])]);
    }
    let query = query
        .from_query(retention.base(insight).map_err(hogql)?, "activity")
        .build();
    let answer = insight.run(&query, insight.age(&retention.range)).await?;
    let rows = &answer.rows.rows;

    let mut by_value: BTreeMap<String, Cells> = BTreeMap::new();
    for row in rows {
        let key = (int(&row[0]), int(&row[1]));
        let count = int(&row[2]);
        let value = match retention.sum {
            Some(Sum::Average) => number(row.get(3)) / count.max(1) as f64,
            _ => number(row.get(3)),
        };
        let name = row.get(4).and_then(Value::as_str).unwrap_or_default();
        add(
            by_value.entry(name.to_owned()).or_default(),
            key,
            count,
            value,
        );
    }
    let mut results: Vec<Value> = Vec::new();
    if retention.breakdown.is_none() {
        let cells = by_value.remove("").unwrap_or_default();
        table(&retention, &cells, &Value::Null, &mut results);
    } else {
        // The largest first, and what is over the limit together.
        let size = |cells: &Cells| -> i64 {
            let first = cells.iter().filter(|((_, distance), _)| *distance == 0);
            first.map(|(_, (count, _))| count).sum()
        };
        let mut order: Vec<(i64, String)> = by_value
            .iter()
            .map(|(name, cells)| (-size(cells), name.clone()))
            .collect();
        order.sort();
        let limit = usize::try_from(retention.breakdown_limit).unwrap_or(0);
        let kept: Vec<String> = order
            .iter()
            .take(limit)
            .map(|(_, name)| name.clone())
            .collect();
        let cells =
            retention.beginnings.len() as i64 * retention.columns() * (kept.len() as i64 + 1);
        if cells > 10 * MAX_CELLS {
            return Err(bad(
                "The insight has too many results. Choose a shorter date range or fewer breakdowns.",
            ));
        }
        let names: HashSet<&String> = kept.iter().collect();
        let mut others = Cells::new();
        for (name, cells) in &by_value {
            if !names.contains(name) {
                for (key, (count, value)) in cells {
                    add(&mut others, *key, *count, *value);
                }
            }
        }
        for name in &kept {
            table(
                &retention,
                &by_value[name],
                &name.as_str().into(),
                &mut results,
            );
        }
        if by_value.len() > kept.len() {
            table(&retention, &others, &OTHER.into(), &mut results);
        }
    }
    let iso = |time| write_time(time, retention.range.clock.timezone);
    let end = retention.range.end() + Duration::microseconds(1);
    let range = json!({"date_from": iso(retention.range.start()), "date_to": iso(end)});
    let mut response = Made::of(&answer).response(results.into());
    response
        .more
        .insert("resolved_date_range".to_owned(), range);
    Ok(response)
}

fn table(retention: &Retention, cells: &Cells, breakdown: &Value, results: &mut Vec<Value>) {
    let labels = retention.labels();
    for (place, start) in (0..).zip(&retention.beginnings) {
        let values = labels.iter().zip(0..).map(|(label, distance)| {
            let (count, value) = cells.get(&(place, distance)).copied().unwrap_or_default();
            let mut cell = Map::new();
            cell.insert("count".to_owned(), count.into());
            if retention.sum.is_some() {
                cell.insert("aggregation_value".to_owned(), value.into());
            }
            cell.insert("label".to_owned(), label.as_str().into());
            Value::Object(cell)
        });
        results.push(json!({
            "values": values.collect::<Vec<_>>(),
            "label": format!("{} {place}", retention.range.interval.name()),
            "date": write_time(retention.range.started(start), retention.range.clock.timezone),
            "breakdown_value": breakdown,
        }));
    }
}

/// Who began in the interval, with the distances at which they were there: `appearances`,
/// and `day_0`, `day_1` and so on.
pub(super) async fn actors(
    insight: &Insight<'_>,
    node: &Value,
    chosen: &Selection,
) -> Result<(Query, Option<u8>), ApiError> {
    let mut retention = Retention::read(insight, node).await?;
    let value = match &chosen.breakdown {
        Value::Array(parts) => {
            let parts = parts.iter().map(|part| match part {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            });
            Some(parts.collect::<Vec<_>>().join("::"))
        }
        Value::String(text) => Some(text.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    };
    if let (Some(Breakdown::Cohorts(ids)), Some(value)) = (&mut retention.breakdown, &value) {
        let id = if value == "all" {
            Some(0)
        } else {
            value.parse().ok()
        };
        ids.retain(|known| Some(*known) == id);
        if ids.is_empty() {
            return Err(bad("The insight has no such cohort."));
        }
    }
    let columns = retention.columns();
    let mut people = select([
        field(["actor_id"]).named("actor_id"),
        template("arraySort(groupUniqArray(distance))", &[])
            .map_err(hogql)?
            .named("appearances"),
    ])
    .from_query(retention.base(insight).map_err(hogql)?, "activity")
    .filter(compare(CompareOp::Lt, field(["distance"]), columns))
    .filter(compare(CompareOp::GtEq, field(["place"]), 0))
    .filter(compare(
        CompareOp::Lt,
        field(["place"]),
        retention.beginnings.len() as i64,
    ))
    .group_by([field(["actor_id"])]);
    if let Some(interval) = chosen.interval {
        people = people.filter(eq(field(["place"]), interval));
    }
    if retention.breakdown.is_some()
        && let Some(value) = value
    {
        let value = if value == "all" {
            "0".to_owned()
        } else {
            value
        };
        people = people.filter(eq(field(["breakdown_value"]), value));
    }
    let name = retention.range.unit();
    let mut query = select([
        field(["actor_id"]).named("actor_id"),
        field(["appearances"]).named("appearances"),
    ])
    .from_query(people.build(), "people");
    for distance in 0..columns {
        let there = call("has", [field(["appearances"]), distance.into()]);
        query = query.column(there.named(format!("{name}_{distance}")));
    }
    Ok((query.build(), retention.common.group().map_err(hogql)?))
}
