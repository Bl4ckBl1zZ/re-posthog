//! `StickinessQuery`: how many people did something in one interval, in two, and so on.

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use serde::Deserialize;
use serde_json::{Value, json};

use super::actors::Selection;
use super::breakdown::written;
use super::nodes::Node;
use super::places::{
    Common, MAX_BITS, bits, check_group, count_operator, group_key, has_group, int,
};
use super::range::{DateInput, Range};
use super::{Insight, Made, bad, hogql, read, resolved};
use crate::filters::wrong;
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Settings {
    series: Vec<Node>,
    interval_count: Option<i64>,
    stickiness_filter: Option<Filter>,
    compare_filter: Option<CompareInput>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CompareInput {
    compare: Option<bool>,
    compare_to: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Filter {
    computed_as: Option<String>,
    stickiness_criteria: Option<Criteria>,
}

#[derive(Debug, Deserialize)]
struct Criteria {
    operator: Option<String>,
    value: i64,
}

struct Stickiness {
    common: Common,
    settings: Settings,
}

impl Stickiness {
    fn read(node: &Value) -> Result<Self, ApiError> {
        let settings: Settings = read(node)?;
        if settings.series.is_empty() {
            return Err(bad("The insight needs a series."));
        }
        if settings
            .interval_count
            .is_some_and(|count| !(1..=1000).contains(&count))
        {
            let message = "`intervalCount` must be between 1 and 1000.";
            return Err(bad(message));
        }
        let common = read(node)?;
        Ok(Self { common, settings })
    }

    fn is_cumulative(&self) -> bool {
        let filter = self.settings.stickiness_filter.as_ref();
        filter.and_then(|filter| filter.computed_as.as_deref()) == Some("cumulative")
    }

    /// The current period, and the one to compare with.
    fn periods(
        &self,
        insight: &Insight<'_>,
        dates: &DateInput,
        range: Range,
    ) -> Result<Vec<(Range, bool)>, ApiError> {
        let compared = self.settings.compare_filter.as_ref();
        let compared = compared.filter(|filter| filter.compare == Some(true));
        let mut all = vec![(range.clone(), false)];
        if let Some(filter) = compared {
            let friendly =
                insight.setting("human_friendly_comparison_periods") == &Value::Bool(true);
            let previous = range.compared(dates, filter.compare_to.as_deref(), friendly, false);
            all.push((previous.map_err(bad)?, true));
        }
        Ok(all)
    }

    /// `actor_id` and `active`, the number of intervals in which they did it.
    /// `current` is `range`, or for the period before, the one that it is compared with.
    fn actors(
        &self,
        insight: &Insight<'_>,
        series: &Node,
        range: &Range,
        current: &Range,
    ) -> Result<Query, Error> {
        let target = insight.target;
        let time = || field(["timestamp"]);
        let group = match (series.math.as_deref(), series.math_group_type_index) {
            (Some("unique_group"), group) => check_group(group)?,
            _ => None,
        };
        let actor = match (group, series.math.as_deref(), &series.math_hogql) {
            (Some(group), ..) => group_key(group),
            (_, Some("hogql"), Some(text)) => written(text)?,
            _ => field(["person_id"]),
        };
        let interval: Expr = match self.settings.interval_count {
            None => range.place(range.align(range.from), time())?,
            // Counted back from the end, so that the last one is whole. As in PostHog, also
            // the period before is counted from the end of the current one.
            Some(count) => {
                let zone: Expr = range.clock.timezone.name().into();
                let local = |time: Expr| call("toTimeZone", [time, zone.clone()]);
                let unit = range.unit().into();
                let age = call("age", [unit, local(time()), local(current.end().into())]);
                call("intDiv", [age, count.into()])
            }
        };
        let criteria = self.settings.stickiness_filter.as_ref();
        let criteria = criteria.and_then(|filter| filter.stickiness_criteria.as_ref());
        let last = match self.settings.interval_count {
            None => range.to,
            Some(_) => range.to.max(current.to),
        };
        let places = Range {
            days_of_week: None,
            to: last,
            ..range.clone()
        };
        let places = places.buckets().map_err(wrong)?.len();
        // Without a criterion it does not matter how often they did it in an interval.
        let has_bits = criteria.is_none() && places <= MAX_BITS;
        let columns = match has_bits {
            true => {
                let active = call("bitCount", [bits(interval, None)?]);
                [actor.named("actor_id"), active.named("active")]
            }
            false => [actor.named("actor_id"), interval.named("place")],
        };
        let mut query = select(columns)
            .from("events")
            .filter(and(range.conditions(&time())))
            .filter(series.condition(target)?)
            .group_by([field(["actor_id"])]);
        if !has_bits {
            query = query.group_by([field(["place"])]);
        }
        for condition in
            insight.shared_filters(&self.common.properties, self.common.filter_test_accounts)?
        {
            query = query.filter(condition);
        }
        if let Some(condition) = has_group(group) {
            query = query.filter(condition);
        }
        if let Some(criteria) = criteria {
            let op = count_operator(criteria.operator.as_deref())?;
            query = query.having(compare(op, call("count", []), criteria.value));
        }
        if has_bits {
            return Ok(query.build());
        }
        Ok(select([
            field(["actor_id"]).named("actor_id"),
            call("count", []).named("active"),
        ])
        .from_query(query.build(), "places")
        .group_by([field(["actor_id"])])
        .build())
    }
}

pub(super) async fn run(insight: &Insight<'_>, node: &Value) -> Result<QueryResponse, ApiError> {
    let stickiness = Stickiness::read(node)?;
    let dates = stickiness.common.dates();
    let interval = stickiness.common.interval();
    let range = insight
        .range(&dates, interval, &stickiness.settings.series)
        .await?;
    let periods = stickiness.periods(insight, &dates, range.clone())?;
    let unit = range.unit();
    let mut made = Vec::new();
    let size = stickiness.settings.interval_count.unwrap_or(1) as usize;
    let mut results = Vec::new();
    for (order, series) in stickiness.settings.series.iter().enumerate() {
        // As in PostHog, without the series whose action is gone.
        if !series.exists(insight.target) {
            continue;
        }
        let label = series.event_name(insight.target);
        let label = label.unwrap_or_else(|| "All events".to_owned());
        for (period, is_previous) in &periods {
            let query = select([
                field(["active"]).named("active"),
                call("count", []).named("people"),
            ])
            .from_query(
                stickiness
                    .actors(insight, series, period, &periods[0].0)
                    .map_err(hogql)?,
                "actors",
            )
            .group_by([field(["active"])])
            .build();
            let answer = insight.run(&query, insight.age(period)).await?;
            made.push(Made::of(&answer));
            // The days that are left out are still possible numbers of days.
            let all = Range {
                days_of_week: None,
                ..period.clone()
            };
            let mut data = vec![0; all.buckets().map_err(bad)?.len().div_ceil(size)];
            for row in &answer.rows.rows {
                let active = usize::try_from(int(&row[0])).unwrap_or(0).max(1);
                if data.len() < active {
                    data.resize(active, 0);
                }
                data[active - 1] = int(&row[1]);
            }
            let count: i64 = data.iter().sum();
            let or_more = stickiness.is_cumulative();
            if or_more {
                let mut sum = 0;
                for value in data.iter_mut().rev() {
                    sum += *value;
                    *value = sum;
                }
            }
            let days: Vec<usize> = (1..=data.len()).collect();
            let labels = days.iter().map(|day| {
                let plural = if *day == 1 { "" } else { "s" };
                let more = if or_more { " or more" } else { "" };
                format!("{day} {unit}{plural}{more}")
            });
            let mut result = json!({
                "count": count, "data": data, "days": days, "order": order,
                "custom_name": series.custom_name, "label": label,
                "labels": labels.collect::<Vec<_>>(),
            });
            if periods.len() > 1 {
                result["compare"] = true.into();
                result["compare_label"] = if *is_previous { "previous" } else { "current" }.into();
            }
            results.push(result);
        }
    }
    let mut response = Made::all(made).response(results.into());
    let resolved = resolved(&range);
    response
        .more
        .insert("resolved_date_range".to_owned(), resolved);
    Ok(response)
}

/// Who was active in as many intervals as `day` says.
pub(super) async fn actors(
    insight: &Insight<'_>,
    node: &Value,
    chosen: &Selection,
) -> Result<(Query, Option<u8>), ApiError> {
    let stickiness = Stickiness::read(node)?;
    let dates = stickiness.common.dates();
    let interval = stickiness.common.interval();
    let range = insight
        .range(&dates, interval, &stickiness.settings.series)
        .await?;
    let series = chosen.series.unwrap_or(0);
    let series = stickiness.settings.series.get(series);
    let series = series.ok_or_else(|| bad("There is no such series."))?;
    let periods = stickiness.periods(insight, &dates, range)?;
    let is_previous = chosen.compare.as_deref() == Some("previous");
    let period = periods
        .iter()
        .find(|(_, previous)| *previous == is_previous);
    let (period, _) = period.ok_or_else(|| bad("The insight does not compare periods."))?;
    let mut query = select([field(["actor_id"]).named("actor_id")]).from_query(
        stickiness
            .actors(insight, series, period, &periods[0].0)
            .map_err(hogql)?,
        "actors",
    );
    if let Some(day) = chosen.day() {
        let day = day.trim().parse::<i64>();
        let day = day.map_err(|_| bad("`day` must be a number."))?;
        let op = match stickiness.is_cumulative() {
            true => CompareOp::GtEq,
            false => count_operator(chosen.operator.as_deref()).map_err(hogql)?,
        };
        query = query.filter(compare(op, field(["active"]), day));
    }
    let group = match series.math.as_deref() {
        Some("unique_group") => series.math_group_type_index,
        _ => None,
    };
    Ok((query.build(), group))
}
