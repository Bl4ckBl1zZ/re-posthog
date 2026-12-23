//! Sessions for the numbers of web analytics.

use chrono::{DateTime, Duration, Utc};

use super::{Built, Pick, Web, in_session, is_page, session_start, timestamp};
use crate::filters::is_empty;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;
use crate::hogql::parse_expr;

/// What a channel depends on, in the order of the function.
const ORIGIN: [&str; 8] = [
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "$referring_domain",
    "$current_url",
    "gclid",
    "fbclid",
    "gad_source",
];

/// A property of the first page view, also if it has none and a later one does.
fn of_first_page(name: &str) -> Built<Expr> {
    // As text, also if the values are known to be numbers.
    let value = call("toString", [property(name)]);
    expr_template(
        "tupleElement(argMinIf(tuple({value}), timestamp,
            event IN ('$pageview', '$screen')), 1)",
        &[("value", value)],
    )
}

/// A column of the table `sessions`, or with `$page_` a property of the first page view.
fn column(name: &str) -> Built<Expr> {
    Ok(match name.strip_prefix("$page_") {
        Some("channel_type") => {
            let values = ORIGIN.iter().map(|name| of_first_page(name));
            call("channelType", values.collect::<Built<Vec<_>>>()?)
        }
        Some("referring_domain") => of_first_page("$referring_domain")?,
        Some(name) => of_first_page(name)?,
        None => call("any", [field(["session", name])]),
    })
}

impl Web {
    /// Whether the number in `$pages` is of a time in one of the periods. `None` if some
    /// days of them do not count.
    fn page_during(&self) -> Option<Expr> {
        // The microseconds, then twelve bits: see `0013_sessions.sql`.
        let place = |time: DateTime<Utc>| time.timestamp_micros().max(0).saturating_mul(4096);
        let page = || field(["page"]);
        let ranges = [Some(&self.current), self.previous.as_ref()];
        let ranges = ranges.into_iter().flatten().map(|range| {
            if range.days_of_week.is_some() || range.only_ends {
                return None;
            }
            let after = range.end() + Duration::microseconds(1);
            Some(and([
                compare(CompareOp::GtEq, page(), place(range.moment(range.first()))),
                compare(CompareOp::Lt, page(), place(after)),
            ]))
        });
        ranges.collect::<Option<Vec<_>>>().map(or)
    }

    /// Sessions with page views in the periods, or events that reach the `goal`, which meet
    /// the filters: `w_person`, `w_start`, `w_views` with the number of these events, and
    /// the columns `wanted`, which are those of the table `sessions`. `more` has aggregates
    /// of these events.
    pub(super) fn sessions(
        &self,
        goal: Option<&Expr>,
        pick: Pick,
        wanted: &[&str],
        more: Vec<(&str, Expr)>,
    ) -> Built<Query> {
        let filters = self.event_filters(pick)?;
        let is_simple = goal.is_none()
            && more.is_empty()
            && is_empty(&super::picked(&self.node.properties, pick))
            && self.node.filter_test_accounts != Some(true)
            && !wanted.iter().any(|name| name.starts_with("$page_"));
        if let (true, Some(during)) = (is_simple, self.page_during()) {
            let views = call("arrayCount", [lambda(["page"], during), field(["$pages"])]);
            let mut query = select([
                field(["$person_id"]).named("w_person"),
                field(["$start_timestamp"]).named("w_start"),
                views.named("w_views"),
            ]);
            for name in wanted {
                query = query.column(field([*name]).named(*name));
            }
            // Those with a page in the period do both, so this only limits what is read.
            let (from, to) = self.limits_of_periods();
            let query = query
                .from("sessions")
                .filter(compare(CompareOp::GtEq, field(["$end_timestamp"]), from))
                .filter(compare(CompareOp::LtEq, field(["$start_timestamp"]), to))
                .filter(parse_expr("w_views > 0")?);
            return Ok(query.build());
        }
        let mut query = select([
            // Always the same one, if there are several.
            parse_expr("argMin(person_id, tuple(timestamp, cityHash64(distinct_id)))")?
                .named("w_person"),
            call("any", [session_start()]).named("w_start"),
            parse_expr("count()")?.named("w_views"),
        ]);
        for (name, value) in more {
            query = query.column(value.named(name));
        }
        for name in wanted {
            query = query.column(column(name)?.named(*name));
        }
        let is_shown = or([is_page()].into_iter().chain(goal.cloned()));
        let query = query
            .from("events")
            .filter(self.during(&timestamp()))
            .filter(in_session())
            .filter(is_shown)
            .filter(filters)
            .group_by([parse_expr("cityHash64($session_id)")?]);
        Ok(query.build())
    }
}
