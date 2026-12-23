//! `LifecycleQuery`: who is new, returning, resurrecting or dormant in each interval.

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use serde_json::{Value, json};

use super::actors::Selection;
use super::nodes::Node;
use super::places::{Common, MAX_BITS, bits, has_group, int, listed};
use super::range::Range;
use super::{Insight, Made, bad, hogql, number, read, resolved};
use crate::filters::wrong;
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Query};
use crate::hogql::build::*;

const STATUSES: [&str; 4] = ["new", "returning", "resurrecting", "dormant"];

struct Lifecycle {
    common: Common,
    series: Vec<Node>,
}

impl Lifecycle {
    fn read(node: &Value) -> Result<Self, ApiError> {
        let series: Option<Vec<Node>> = read(&node["series"])?;
        let series = series.unwrap_or_default();
        if series.is_empty() {
            return Err(bad("The insight needs a series."));
        }
        let common = read(node)?;
        Ok(Self { common, series })
    }

    /// All weekdays count, since who is dormant depends on the day before.
    async fn range(&self, insight: &Insight<'_>) -> Result<Range, ApiError> {
        let (dates, interval) = (self.common.dates(), self.common.interval());
        let range = insight.range(&dates, interval, &self.series).await?;
        Ok(Range {
            days_of_week: None,
            ..range
        })
    }

    /// A row for each interval in which someone has a status. Intervals are numbered from
    /// the first one of the period.
    ///
    /// Someone is new in the interval in which their person was created, returning if they
    /// were also there in the interval before, and otherwise resurrecting. In the first
    /// interval that they miss, they are dormant.
    fn statuses(&self, insight: &Insight<'_>, range: &Range) -> Result<Query, Error> {
        let target = insight.target;
        let base = range.align(range.from);
        let end = range.moved(range.align(range.to), 1);
        let time = || field(["timestamp"]);
        let created = match self.common.group()? {
            Some(group) => field([format!("group_{group}"), "created_at".to_owned()]),
            None => field(["person", "created_at"]),
        };
        let count = range.buckets().map_err(wrong)?.len() + 1;
        let place = range.place(base, time())?;
        // The interval before the first one is -1.
        let active = match count <= MAX_BITS {
            true => {
                let shifted = expr_template("{place} + 1", &[("place", place)])?;
                let list = listed(bits(shifted, None)?, count)?;
                expr_template("arrayMap(i -> i - 1, {list})", &[("list", list)])?
            }
            false => call("arraySort", [call("groupUniqArray", [place])]),
        };
        let mut query = select([
            self.common.actor()?.named("actor_id"),
            range.place(base, call("min", [created]))?.named("created"),
            active.named("active"),
        ])
        .from("events")
        // The interval before the first one says who returned.
        .filter(compare(CompareOp::GtEq, time(), range.moved(base, -1)))
        .filter(compare(CompareOp::Lt, time(), end))
        // Without a person there is no life to speak of. The mode is `full` unless the
        // event said `$process_person_profile: false`.
        .filter(eq(field(["person_mode"]), "full"))
        .group_by([field(["actor_id"])]);
        // As in PostHog, only the first series is shown, but the events must fit all.
        for series in &self.series {
            query = query.filter(series.condition(target)?);
        }
        for condition in
            insight.shared_filters(&self.common.properties, self.common.filter_test_accounts)?
        {
            query = query.filter(condition);
        }
        if let Some(condition) = has_group(self.common.group()?) {
            query = query.filter(condition);
        }
        let pairs = expr_template(
            "arrayJoin(arrayConcat(
                arrayMap((x, i) -> (x, multiIf(
                    i = 1 AND x = created, 'new',
                    i > 1 AND active[i - 1] = x - 1, 'returning',
                    'resurrecting')), active, arrayEnumerate(active)),
                arrayMap(x -> (x + 1, 'dormant'), arrayFilter(x -> NOT has(active, x + 1), active))
            ))",
            &[],
        );
        let pairs = select([field(["actor_id"]).named("actor_id"), pairs?.named("pair")])
            .from_query(query.build(), "actors")
            .build();
        let part = |text: &str| expr_template(text, &[]);
        Ok(select([
            field(["actor_id"]).named("actor_id"),
            part("pair.1")?.named("place"),
            part("pair.2")?.named("status"),
        ])
        .from_query(pairs, "pairs")
        .build())
    }
}

pub(super) async fn run(insight: &Insight<'_>, node: &Value) -> Result<QueryResponse, ApiError> {
    let lifecycle = Lifecycle::read(node)?;
    let first = &lifecycle.series[0];
    let label = first.event_name(insight.target);
    let label = label.unwrap_or_else(|| "All events".to_owned());
    let range = lifecycle.range(insight).await?;
    let exact = lifecycle.common.dates().explicit_date == Some(true);
    // With exact dates, an interval that begins before the range is left out.
    let starts = range.buckets().map_err(bad)?;
    let starts: Vec<_> = starts
        .into_iter()
        .enumerate()
        .filter(|(_, start)| !exact || start.start >= range.from)
        .collect();
    let place = || field(["place"]);
    let last = starts.last().map_or(-1, |(index, _)| *index as i64);
    let query = select([
        place().named("place"),
        field(["status"]).named("status"),
        // Everyone has a status in an interval only once.
        call("count", []).named("people"),
    ])
    .from_query(
        lifecycle.statuses(insight, &range).map_err(hogql)?,
        "statuses",
    )
    .filter(compare(CompareOp::GtEq, place(), 0))
    .filter(compare(CompareOp::LtEq, place(), last))
    .group_by([place(), field(["status"])])
    .build();
    let answer = insight.run(&query, insight.age(&range)).await?;
    let rows = &answer.rows.rows;

    let labels: Vec<String> = starts.iter().map(|(_, start)| range.label(start)).collect();
    let days: Vec<String> = starts.iter().map(|(_, start)| range.day(start)).collect();
    // Without an interval there is nothing to show, as in PostHog.
    let statuses = STATUSES.iter().filter(|_| !starts.is_empty());
    let results = statuses.map(|status| {
        let mut all = vec![0.0; starts.last().map_or(0, |(index, _)| index + 1)];
        for row in rows.iter().filter(|row| row[1] == *status) {
            let place = usize::try_from(int(&row[0])).unwrap_or(usize::MAX);
            if let Some(value) = all.get_mut(place) {
                *value = match *status {
                    "dormant" => -number(row.get(2)),
                    _ => number(row.get(2)),
                };
            }
        }
        let data: Vec<f64> = starts.iter().map(|(index, _)| all[*index]).collect();
        json!({
            "data": data, "count": data.iter().sum::<f64>(), "labels": labels, "days": days,
            "order": 0, "custom_name": first.custom_name,
            "label": format!("{label} - {status}"), "status": status,
        })
    });
    let mut response = Made::of(&answer).response(results.collect::<Value>());
    let resolved = resolved(&range);
    response
        .more
        .insert("resolved_date_range".to_owned(), resolved);
    Ok(response)
}

/// Who has `status` in the interval of `day`.
pub(super) async fn actors(
    insight: &Insight<'_>,
    node: &Value,
    chosen: &Selection,
) -> Result<(Query, Option<u8>), ApiError> {
    let lifecycle = Lifecycle::read(node)?;
    let range = lifecycle.range(insight).await?;
    let statuses = lifecycle.statuses(insight, &range).map_err(hogql)?;
    let mut query = select([field(["actor_id"]).named("actor_id")])
        .distinct()
        .from_query(statuses, "statuses");
    if let Some(day) = chosen.day() {
        let time = range.clock.parse(&day);
        let (time, _) = time.ok_or_else(|| bad("`day` is not a date."))?;
        let time = time.with_timezone(&range.clock.timezone).naive_local();
        // The place is a number, so the day is counted in the same way.
        let starts = range.buckets().map_err(bad)?;
        let day = range.align(time);
        let place = starts.iter().position(|bucket| bucket.start == day);
        let place = place.map_or(i64::from(i32::MAX), |place| place as i64);
        query = query.filter(eq(field(["place"]), place));
    }
    if let Some(status) = &chosen.status {
        if !STATUSES.contains(&status.as_str()) {
            return Err(bad("There is no such status."));
        }
        query = query.filter(eq(field(["status"]), status.as_str()));
    }
    Ok((query.build(), lifecycle.common.group().map_err(hogql)?))
}
