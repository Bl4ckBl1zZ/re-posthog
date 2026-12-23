//! `WebStatsTableQuery`: visitors, views and more by page, source, device and so on.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Built, Found, Pick, Results, Web, ask, columns, is_page, timestamp};
use crate::filters::wrong;
use crate::hogql::ast::{CompareOp, Expr, JoinKind, Query};
use crate::hogql::build::*;
use crate::hogql::parse_expr;
use crate::insights::Insight;

/// Which rows without a value are shown.
#[derive(Clone, Copy, PartialEq)]
enum Missing {
    /// As "(not set)", so that the sum is right.
    Shown,
    Hidden,
    /// Hidden if the first part is missing, such as the country of a city.
    FirstPart,
    /// Hidden if a part is missing or zero.
    AnyPart,
}

struct Breakdown {
    value: Expr,
    missing: Missing,
}

fn with_host(web: &Web, host: Expr, path: Expr) -> Expr {
    match web.node.include_host {
        Some(true) => call("nullIf", [call("concat", [host, path]), "".into()]),
        _ => path,
    }
}

/// The page where the session began.
fn entry_page(web: &Web) -> Expr {
    let path = web.clean(field(["session", "$entry_pathname"]));
    with_host(web, field(["session", "$entry_hostname"]), path)
}

fn breakdown(web: &Web) -> Built<Breakdown> {
    use Missing::{AnyPart, FirstPart, Hidden, Shown};
    let entry = |name: &str| {
        let name = format!("$entry_{name}");
        call("nullIf", [field(["session", &name]), "".into()])
    };
    let kind = web.node.breakdown_by.as_deref().unwrap_or_default();
    let (value, missing) = match kind {
        "Page" => {
            let path = web.clean(property("$pathname"));
            (with_host(web, property("$host"), path), Hidden)
        }
        "InitialPage" => (entry_page(web), Hidden),
        "ExitPage" => {
            let path = web.clean(field(["session", "$end_pathname"]));
            let host = field(["session", "$end_hostname"]);
            (with_host(web, host, path), Hidden)
        }
        "ExitClick" => (field(["session", "$last_external_click_url"]), Hidden),
        "PreviousPage" => {
            // Inside of an app, after a click to another page of the site, and from
            // another site.
            let value = expr_template(
                "multiIf(properties.$prev_pageview_pathname != NULL, {within},
                    domain(properties.$current_url) = domain(properties.$referrer), {page},
                    properties.$referrer)",
                &[
                    ("within", web.clean(property("$prev_pageview_pathname"))),
                    ("page", web.clean(call("path", [property("$referrer")]))),
                ],
            )?;
            (value, Hidden)
        }
        "ScreenName" => (property("$screen_name"), Hidden),
        "InitialChannelType" => (field(["session", "$channel_type"]), Hidden),
        "InitialReferringDomain" => (entry("referring_domain"), Shown),
        "InitialReferringURL" => {
            let referrer = property("$session_entry_referrer");
            (call("cutQueryStringAndFragment", [referrer]), Hidden)
        }
        "InitialUTMSource" => (entry("utm_source"), Shown),
        "InitialUTMCampaign" => (entry("utm_campaign"), Shown),
        "InitialUTMMedium" => (entry("utm_medium"), Shown),
        "InitialUTMTerm" => (entry("utm_term"), Shown),
        "InitialUTMContent" => (entry("utm_content"), Shown),
        "InitialUTMSourceMediumCampaign" => {
            let value = expr_template(
                "concat(coalesce({source}, if({domain} = NULL, NULL, concat('referrer:', {domain})), '(none)'), ' / ',
                    coalesce({medium}, '(none)'), ' / ', coalesce({campaign}, '(none)'))",
                &[
                    ("source", entry("utm_source")),
                    ("domain", entry("referring_domain")),
                    ("medium", entry("utm_medium")),
                    ("campaign", entry("utm_campaign")),
                ],
            )?;
            (value, Hidden)
        }
        "Browser" => (property("$browser"), Shown),
        "InAppBrowser" => (property("$webview_app"), Hidden),
        "OS" => (property("$os"), Shown),
        "Viewport" => {
            let size = |name| call("toInt", [property(name)]);
            let value = tuple([size("$viewport_width"), size("$viewport_height")]);
            (value, AnyPart)
        }
        "DeviceType" => (property("$device_type"), Shown),
        "Country" => (property("$geoip_country_code"), Shown),
        "Region" => {
            let value = tuple([
                property("$geoip_country_code"),
                property("$geoip_subdivision_1_code"),
                property("$geoip_subdivision_1_name"),
            ]);
            (value, FirstPart)
        }
        "City" => {
            let value = tuple([
                property("$geoip_country_code"),
                property("$geoip_city_name"),
            ]);
            (value, FirstPart)
        }
        "Language" => (property("$browser_language"), Shown),
        // Minutes that UTC is ahead, so the sign is turned.
        "Timezone" => (
            parse_expr("toFloat(properties.$timezone_offset) / -60")?,
            Shown,
        ),
        "FrustrationMetrics" => (web.clean(property("$pathname")), Hidden),
        "" => return Err(wrong("`breakdownBy` is missing.")),
        other => return Err(wrong(format!("A breakdown by `{other}` is not supported."))),
    };
    Ok(Breakdown { value, missing })
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Total,
    Share,
    Seconds,
}

/// A column of the result.
struct Metric {
    name: &'static str,
    /// In `orderBy`.
    order: &'static str,
    kind: Kind,
}

const fn metric(name: &'static str, order: &'static str, kind: Kind) -> Metric {
    Metric { name, order, kind }
}

const VISITORS: Metric = metric("visitors", "Visitors", Kind::Total);
const VIEWS: Metric = metric("views", "Views", Kind::Total);
const BOUNCES: Metric = metric("bounce_rate", "BounceRate", Kind::Share);
const TIME: Metric = metric("avg_time_on_page", "AvgTimeOnPage", Kind::Seconds);

/// What a row of the result is made of.
struct Shape {
    metrics: Vec<Metric>,
    is_language: bool,
    /// Whether rows have the share of the column that they are sorted by.
    has_fill: bool,
    limit: u32,
}

/// The numbers of a value, with the columns `value`, `m0` and `p0` (the period before),
/// `m1` and so on.
struct Table {
    query: Query,
    metrics: Vec<Metric>,
}

impl Web {
    /// Each number now and before, as columns.
    fn pairs(&self, time: &Expr, numbers: &[&str], always: bool) -> Built<Vec<(Expr, String)>> {
        let mut out = vec![];
        for (index, number) in numbers.iter().enumerate() {
            // Without a comparison, sessions from before the range count too.
            let now = match self.previous.is_some() || always {
                true => self.now(time),
                false => true.into(),
            };
            let now = expr_template(number, &[("when", now)])?;
            let before = match self.previous {
                Some(_) => expr_template(number, &[("when", self.before(time))])?,
                None => null(),
            };
            out.push((now, format!("m{index}")));
            out.push((before, format!("p{index}")));
        }
        Ok(out)
    }
}

/// One scan of the events, by session and value.
fn simple(web: &Web, breakdown: &Breakdown) -> Built<Table> {
    let goal = web.goal()?;
    let with_bounces = web.node.include_bounce_rate == Some(true) && goal.is_none();
    let is_shown = match &goal {
        Some(goal) => or([is_page(), goal.clone()]),
        None => is_page(),
    };
    let mut inner = select([
        parse_expr("any(person_id)")?.named("w_person"),
        call("count", []).named("w_views"),
        breakdown.value.clone().named("w_value"),
        field(["$session_id"]).named("w_session"),
    ]);
    if web.previous.is_some() {
        inner = inner.column(parse_expr("min(session.$start_timestamp)")?.named("w_start"));
    }
    let mut metrics = vec![VISITORS];
    let mut numbers = vec!["uniqIf(w_person, {when})"];
    if let Some(goal) = goal {
        let goal = || goal.clone();
        let buyer = call("if", [goal(), field(["person_id"]), null()]);
        inner = inner
            .column(call("countIf", [goal()]).named("w_goals"))
            .column(call("any", [buyer]).named("w_buyer"));
        metrics.extend([
            metric("total_conversions", "TotalConversions", Kind::Total),
            metric("unique_conversions", "UniqueConversions", Kind::Total),
            metric("conversion_rate", "ConversionRate", Kind::Share),
        ]);
        numbers.extend([
            "sumIf(w_goals, {when})",
            "uniqIf(w_buyer, {when})",
            // Filled in below.
            "countIf({when})",
        ]);
    } else {
        metrics.push(VIEWS);
        numbers.push("sumIf(w_views, {when})");
    }
    if with_bounces {
        inner = inner.column(parse_expr("any(session.$is_bounce)")?.named("w_bounce"));
        metrics.push(BOUNCES);
        numbers.push("avgIf(w_bounce, {when})");
    }
    let inner = inner
        .from("events")
        .filter(web.during(&timestamp()))
        .filter(is_shown)
        .filter(web.event_filters(Pick::All)?)
        .group_by([field(["w_session"]), field(["w_value"])]);

    let is_language = web.node.breakdown_by.as_deref() == Some("Language");
    let value = match is_language {
        true => {
            parse_expr("if(w_value = NULL, NULL, splitByChar('-', assumeNotNull(w_value))[1])")?
        }
        false => field(["w_value"]),
    };
    let mut outer = select([value.named("value")]);
    let mut pairs = web.pairs(&field(["w_start"]), &numbers, false)?;
    if let Some(rate) = metrics.iter().position(|m| m.name == "conversion_rate") {
        let share = |all: &str| {
            let text = "if({all} = 0, NULL, {some} / {all})";
            let find = |name: String| {
                let found = pairs.iter().find(|(_, other)| *other == name);
                found.map_or_else(null, |(expr, _)| expr.clone())
            };
            expr_template(
                text,
                &[
                    ("all", find(format!("{all}0"))),
                    ("some", find(format!("{all}2"))),
                ],
            )
        };
        let (now, before) = (share("m")?, share("p")?);
        pairs[2 * rate].0 = now;
        if web.previous.is_some() {
            pairs[2 * rate + 1].0 = before;
        }
    }
    for (column, name) in pairs {
        outer = outer.column(column.named(name));
    }
    if is_language {
        let region = "topKIf(1)(splitByChar('-', assumeNotNull(w_value))[2], w_value != NULL)[1]";
        outer = outer.column(parse_expr(region)?.named("region"));
    }
    let query = outer
        .from_query(inner.build(), "w")
        .group_by([field(["value"])])
        .build();
    Ok(Table { query, metrics })
}

/// Pages with the bounce rate of the sessions that began there, and the time that
/// people stayed.
fn pages(web: &Web, breakdown: &Breakdown) -> Built<Table> {
    let time = timestamp();
    let start = || parse_expr("min(session.$start_timestamp)").map(|start| start.named("w_start"));
    let by = |value: &Expr, pick| -> Built<SelectBuilder> {
        let query = select([value.clone().named("w_value"), start()?])
            .from("events")
            .filter(web.during(&time))
            .filter(is_page())
            .filter(web.event_filters(pick)?);
        Ok(query.group_by([field(["$session_id"]), field(["w_value"])]))
    };
    let numbers = |inner: Query, numbers: &[&str], time: &Expr| -> Built<Query> {
        let mut query = select([field(["w_value"]).named("value")]);
        for (column, name) in web.pairs(time, numbers, true)? {
            query = query.column(column.named(name));
        }
        let query = query.from_query(inner, "w");
        Ok(query.group_by([field(["value"])]).build())
    };
    let start = field(["w_start"]);
    let counts = by(&breakdown.value, Pick::All)?
        .column(parse_expr("any(person_id)")?.named("w_person"))
        .column(call("count", []).named("w_views"));
    let counts = numbers(
        counts.build(),
        &["uniqIf(w_person, {when})", "sumIf(w_views, {when})"],
        &start,
    )?;
    let bounces = by(&entry_page(web), Pick::NoPath)?
        .column(parse_expr("any(session.$is_bounce)")?.named("w_bounce"));
    let bounces = numbers(bounces.build(), &["avgIf(w_bounce, {when})"], &start)?;

    let from = |table: &str, name: &str| field([table, name]);
    let on = |table: &str| eq(from("counts", "value"), from(table, "value"));
    let mut tables = vec![("counts", 0), ("counts", 1)];
    let mut metrics = vec![VISITORS, VIEWS];
    let mut query = select([from("counts", "value").named("value")])
        .from_query(counts, "counts")
        .join_query(JoinKind::Left, bounces, "bounces", on("bounces"));
    if web.node.include_avg_time_on_page == Some(true) {
        // The page after knows how long this one was open.
        let path = web.clean(property("$prev_pageview_pathname"));
        let spent = query_template(
            "SELECT {page} AS w_value, timestamp AS w_time,
                least(toFloat(properties.$prev_pageview_duration), 86400) AS w_seconds
             FROM events WHERE {time} AND event IN ('$pageview', '$pageleave', '$screen')
                AND properties.$prev_pageview_duration != NULL AND {filters}",
            &[
                ("page", with_host(web, property("$host"), path)),
                ("time", web.during(&time)),
                ("filters", web.event_filters(Pick::PreviousPath)?),
            ],
        )?;
        let spent = numbers(
            spent,
            &["quantileIf(0.9)(w_seconds, {when})"],
            &field(["w_time"]),
        )?;
        query = query.join_query(JoinKind::Left, spent, "spent", on("spent"));
        tables.push(("spent", 0));
        metrics.push(TIME);
    }
    tables.push(("bounces", 0));
    metrics.push(BOUNCES);
    for (index, (table, at)) in tables.into_iter().enumerate() {
        let now = from(table, &format!("m{at}"));
        let before = from(table, &format!("p{at}"));
        query = query
            .column(now.named(format!("m{index}")))
            .column(before.named(format!("p{index}")));
    }
    let query = query.build();
    Ok(Table { query, metrics })
}

fn frustration(web: &Web, breakdown: &Breakdown) -> Built<Table> {
    let inner = query_template(
        "SELECT {value} AS w_value, min(session.$start_timestamp) AS w_start,
            countIf(event = '$rageclick') AS w_rage, countIf(event = '$dead_click') AS w_dead,
            countIf(event = '$exception') AS w_errors
         FROM events WHERE {time} AND {filters}
            AND event IN ('$rageclick', '$dead_click', '$exception')
         GROUP BY $session_id, w_value",
        &[
            ("value", breakdown.value.clone()),
            ("time", web.during(&timestamp())),
            ("filters", web.event_filters(Pick::All)?),
        ],
    )?;
    let numbers = [
        "sumIf(w_rage, {when})",
        "sumIf(w_dead, {when})",
        "sumIf(w_errors, {when})",
    ];
    let mut query = select([field(["w_value"]).named("value")]);
    for (column, name) in web.pairs(&field(["w_start"]), &numbers, false)? {
        query = query.column(column.named(name));
    }
    let query = query
        .from_query(inner, "w")
        .group_by([field(["value"])])
        .build();
    Ok(Table {
        query,
        metrics: vec![
            metric("rage_clicks", "RageClicks", Kind::Total),
            metric("dead_clicks", "DeadClicks", Kind::Total),
            metric("errors", "Errors", Kind::Total),
        ],
    })
}

fn build(web: &Web) -> Built<(Query, Shape)> {
    let kind = web.node.breakdown_by.as_deref().unwrap_or_default();
    let breakdown = breakdown(web)?;
    let wants = |flag: Option<bool>| flag == Some(true);
    let by_entry = wants(web.node.include_bounce_rate) || wants(web.node.include_avg_time_on_page);
    let is_frustration = kind == "FrustrationMetrics";
    let table = match kind {
        "FrustrationMetrics" => frustration(web, &breakdown)?,
        "Page" if by_entry && web.node.conversion_goal.is_none() => pages(web, &breakdown)?,
        _ => simple(web, &breakdown)?,
    };
    let Table { query, metrics } = table;

    let (wanted, descending) = web.order();
    let wanted = metrics.iter().position(|m| Some(m.order) == wanted);
    // Then by these, the largest first.
    let then = match is_frustration {
        true => ["errors", "rage_clicks", "dead_clicks", ""],
        false => [
            "unique_conversions",
            "total_conversions",
            "visitors",
            "views",
        ],
    };
    let then = then
        .iter()
        .filter_map(|name| metrics.iter().position(|m| m.name == *name));
    let mut order: Vec<(usize, bool)> = wanted
        .map(|index| (index, descending))
        .into_iter()
        .collect();
    order.extend(
        then.filter(|index| Some(*index) != wanted)
            .map(|index| (index, true)),
    );

    let mut outer = select([field(["value"])]);
    for index in 0..metrics.len() {
        outer = outer
            .column(field([format!("m{index}")]))
            .column(field([format!("p{index}")]));
    }
    let is_language = kind == "Language";
    if is_language {
        outer = outer.column(field(["region"]));
    }
    let sorted = order.first().map_or(0, |(index, _)| *index);
    let fill = match metrics[sorted].kind {
        Kind::Total => format!("m{sorted} / sum(m{sorted}) OVER ()"),
        Kind::Share => format!("m{sorted}"),
        Kind::Seconds => "m0 / sum(m0) OVER ()".to_owned(),
    };
    outer = outer.column(parse_expr(&fill)?.named("fill"));
    outer = outer.from_query(query, "t");
    let part = |index: i64| call("tupleElement", [field(["value"]), index.into()]);
    let is_known = |value| compare(CompareOp::NotEq, value, null());
    outer = match breakdown.missing {
        Missing::Shown => outer,
        Missing::Hidden => outer.filter(is_known(field(["value"]))).filter(compare(
            CompareOp::NotEq,
            field(["value"]),
            "",
        )),
        Missing::FirstPart => outer.filter(is_known(part(1))),
        Missing::AnyPart => outer
            .filter(compare(CompareOp::Gt, part(1), 0))
            .filter(compare(CompareOp::Gt, part(2), 0)),
    };
    // Values that are only in neither period.
    let any = (0..metrics.len()).filter(|index| metrics[*index].kind == Kind::Total);
    let any = any.map(|index| {
        let text = format!("m{index} > 0 OR ifNull(p{index}, 0) > 0");
        parse_expr(&text)
    });
    outer = outer.filter(or(any.collect::<Built<Vec<_>>>()?));
    for (index, descending) in order {
        let way = if descending { Order::Desc } else { Order::Asc };
        outer = outer
            .order_by(field([format!("m{index}")]), way)
            .order_by(field([format!("p{index}")]), way);
    }
    let (limit, offset) = web.limits();
    let query = outer
        .order_by(field(["value"]), Order::Asc)
        .limit(limit + 1)
        .offset(offset)
        .build();
    let shape = Shape {
        metrics,
        is_language,
        has_fill: !is_frustration,
        limit,
    };
    Ok((query, shape))
}

pub(super) async fn run(insight: &Insight<'_>, web: &Arc<Web>) -> Found {
    let (mut answer, shape) = ask(insight, web, build).await?;
    let mut rows = std::mem::take(&mut answer.rows.rows);
    let has_more = rows.len() > shape.limit as usize;
    rows.truncate(shape.limit as usize);
    let rows = rows.into_iter().map(|row| {
        let mut row = row.into_iter();
        let mut next = || row.next().unwrap_or(Value::Null);
        let value = next();
        let numbers: Vec<Value> = shape
            .metrics
            .iter()
            .map(|_| json!([next(), next()]))
            .collect();
        let value = match (shape.is_language, &value) {
            (true, Value::String(language)) => match next().as_str() {
                Some(region) if !region.is_empty() => json!(format!("{language}-{region}")),
                _ => value,
            },
            (true, _) => {
                next();
                value
            }
            _ => value,
        };
        let mut out = vec![value];
        out.extend(numbers);
        if shape.has_fill {
            out.push(next());
        }
        Value::Array(out)
    });
    let results = Value::Array(rows.collect());
    let mut names = columns(["breakdown_value"]);
    names.extend(
        shape
            .metrics
            .iter()
            .map(|m| format!("context.columns.{}", m.name)),
    );
    if shape.has_fill {
        names.extend(columns(["ui_fill_fraction"]));
    }
    let results = Results {
        columns: Some(names),
        results,
        has_more,
    };
    Ok((answer, results))
}
