//! Sessions from one scan of the events. The table `sessions` can do the same, but only
//! joined to the events, which reads them twice.

use chrono::Duration;
use serde_json::Value;

use super::{Built, Pick, Web, picked, timestamp};
use crate::filters::Scope;
use crate::hogql::ast::{CompareOp, Expr, Query};
use crate::hogql::build::*;
use crate::hogql::parse_expr;

/// Sessions that begin or end longer than this outside of the range are cut off there,
/// as in the table `sessions`.
const LONGEST: Duration = Duration::days(3);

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

/// A property of the first page view, also if it has none and a later event does.
fn of_first_page(name: &str) -> Built<Expr> {
    let value = call("toString", [property(name)]);
    expr_template(
        "tupleElement(argMinIf(tuple({value}), timestamp,
            event IN ('$pageview', '$screen')), 1)",
        &[("value", value)],
    )
}

/// A column of the table `sessions` as an aggregate of the events, or with `$page_` a
/// property of the first page view. `None` if only that table has it.
fn column(name: &str) -> Built<Option<Expr>> {
    let edge = |function: &str, name: &str| {
        // As text, also if the values are known to be numbers.
        let value = call("toString", [property(name)]);
        call(function, [value, timestamp()])
    };
    let first = |name: &str| edge("argMin", name);
    let last = |name: &str| edge("argMax", name);
    let of_url = |function: &str, url: Expr| call(function, [url]);
    Ok(Some(match name {
        "$start_timestamp" => parse_expr("min(timestamp)")?,
        "$end_timestamp" => parse_expr("max(timestamp)")?,
        "$session_duration" => parse_expr("dateDiff('second', min(timestamp), max(timestamp))")?,
        "$is_bounce" => parse_expr(
            "if(countIf(event IN ('$pageview', '$screen')) = 0, NULL,
                countIf(event IN ('$pageview', '$screen')) < 2
                AND countIf(event = '$autocapture') = 0
                AND dateDiff('second', min(timestamp), max(timestamp)) < 10)",
        )?,
        "$channel_type" => call("channelType", ORIGIN.map(first)),
        "$page_channel_type" => {
            let values = ORIGIN.iter().map(|name| of_first_page(name));
            call("channelType", values.collect::<Built<Vec<_>>>()?)
        }
        "$page_referring_domain" => of_first_page("$referring_domain")?,
        "$page_utm_source" | "$page_utm_medium" | "$page_utm_campaign" | "$page_utm_term"
        | "$page_utm_content" => of_first_page(&name["$page_".len()..])?,
        "$entry_current_url" => first("$current_url"),
        "$entry_pathname" => of_url("path", first("$current_url")),
        "$entry_hostname" => of_url("domain", first("$current_url")),
        "$entry_referring_domain" => first("$referring_domain"),
        "$entry_utm_source"
        | "$entry_utm_medium"
        | "$entry_utm_campaign"
        | "$entry_utm_term"
        | "$entry_utm_content"
        | "$entry_gclid"
        | "$entry_fbclid"
        | "$entry_gad_source" => first(&name["$entry_".len()..]),
        "$end_current_url" => last("$current_url"),
        "$end_pathname" => of_url("path", last("$current_url")),
        "$end_hostname" => of_url("domain", last("$current_url")),
        "$last_external_click_url" => last("$external_click_url"),
        _ => return Ok(None),
    }))
}

/// Takes the filters on sessions out of the others, if [`column`] knows what they are
/// about. Those in groups stay, and are joined.
fn split(filters: Value) -> Built<(Value, Vec<Value>)> {
    let Value::Array(list) = filters else {
        return Ok((filters, vec![]));
    };
    let (mut events, mut sessions) = (vec![], vec![]);
    for filter in list {
        let text = |name| filter.get(name).and_then(Value::as_str);
        let is_known = match (text("type"), text("key")) {
            (Some("session"), Some(key)) => column(key)?.is_some(),
            _ => false,
        };
        if is_known {
            sessions.push(filter);
        } else {
            events.push(filter);
        }
    }
    Ok((events.into(), sessions))
}

impl Web {
    /// `time` is near enough to a period for the events of its sessions.
    fn around(&self, time: &Expr) -> Expr {
        let mut ranges: Vec<_> = [Some(&self.current), self.previous.as_ref()]
            .into_iter()
            .flatten()
            .map(|range| {
                let first = range.moment(range.first());
                (first - LONGEST, range.end() + LONGEST)
            })
            .collect();
        ranges.sort_unstable();
        let within = |(from, to)| {
            and([
                compare(CompareOp::GtEq, time.clone(), from),
                compare(CompareOp::LtEq, time.clone(), to),
            ])
        };
        let all = (
            ranges
                .first()
                .map_or_else(Default::default, |range| range.0),
            ranges.iter().map(|range| range.1).max().unwrap_or_default(),
        );
        and([within(all), or(ranges.into_iter().map(within))])
    }

    /// Sessions with an event that `is_shown` and meets the filters: `w_person`,
    /// `w_start`, `w_views` with the number of these events, and the columns `wanted` of
    /// the table `sessions`. `more` has aggregates in which `{shown}` is such an event.
    pub(super) fn sessions(
        &self,
        is_shown: Expr,
        pick: Pick,
        wanted: &[&str],
        more: Vec<(&str, Expr)>,
    ) -> Built<Query> {
        let (events, sessions) = split(picked(&self.node.properties, pick))?;
        let shown = and([
            self.during(&timestamp()),
            is_shown,
            self.filters_on_events(&events)?,
        ]);
        let mut names: Vec<&str> = wanted.to_vec();
        names.extend(sessions.iter().filter_map(|filter| filter["key"].as_str()));
        names.sort_unstable();
        names.dedup();

        let mut inner = select([
            call("anyIf", [field(["person_id"]), shown.clone()]).named("w_person"),
            parse_expr("min(timestamp)")?.named("w_start"),
            call("countIf", [shown.clone()]).named("w_views"),
        ]);
        let mut outer = ["w_person", "w_start", "w_views"]
            .map(String::from)
            .to_vec();
        for (name, mut value) in more {
            value.visit_mut(&mut |expr| {
                if matches!(&expr.kind, crate::hogql::ast::ExprKind::Placeholder(_)) {
                    *expr = shown.clone();
                }
                Ok(())
            })?;
            inner = inner.column(value.named(name));
            outer.push(name.to_owned());
        }
        for name in names {
            if let Some(value) = column(name)? {
                inner = inner.column(value.named(name));
            }
        }
        outer.extend(wanted.iter().map(|name| (*name).to_owned()));
        let inner = inner
            .from("events")
            .filter(self.around(&timestamp()))
            .filter(super::in_session())
            // Numbers need much less memory than the texts.
            .group_by([parse_expr("cityHash64($session_id)")?])
            .having(parse_expr("w_views > 0")?)
            .build();
        if sessions.is_empty() {
            return Ok(inner);
        }
        let filter = self
            .target
            .filter("s", Scope::Session, &Value::Array(sessions))?;
        let outer = outer.into_iter().map(|name| field([name]));
        Ok(select(outer).from_query(inner, "s").filter(filter).build())
    }
}
