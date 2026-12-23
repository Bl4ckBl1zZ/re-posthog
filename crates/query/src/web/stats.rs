//! `WebStatsTableQuery`: visitors, views and more by page, source, device and so on.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Built, Found, Pick, Results, Web, ask, columns, is_page, session_start, timestamp};
use crate::filters::wrong;
use crate::hogql::ast::{CompareOp, Expr, ExprKind, JoinKind, Query};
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
    /// The columns of a session that the value is made of. Empty for values of events.
    of_session: Vec<&'static str>,
    missing: Missing,
}

fn with_host(web: &Web, host: Expr, path: Expr) -> Expr {
    match web.node.include_host {
        Some(true) => call("nullIf", [call("concat", [host, path]), "".into()]),
        _ => path,
    }
}

/// The page where the session began, and the columns for it.
fn entry_page(web: &Web) -> (Expr, Vec<&'static str>) {
    let path = web.clean(field(["$entry_pathname"]));
    let value = with_host(web, field(["$entry_hostname"]), path);
    (value, vec!["$entry_pathname", "$entry_hostname"])
}

fn breakdown(web: &Web) -> Built<Breakdown> {
    use Missing::{AnyPart, FirstPart, Hidden, Shown};
    let mut of_session = vec![];
    let mut entry = |name: &'static str| {
        of_session.push(name);
        call("nullIf", [field([name]), "".into()])
    };
    let kind = web.node.breakdown_by.as_deref().unwrap_or_default();
    let (value, missing) = match kind {
        "Page" => {
            let path = web.clean(property("$pathname"));
            (with_host(web, property("$host"), path), Hidden)
        }
        "InitialPage" => {
            let (value, names) = entry_page(web);
            of_session = names;
            (value, Hidden)
        }
        "ExitPage" => {
            let path = web.clean(field(["$end_pathname"]));
            let host = field(["$end_hostname"]);
            of_session = vec!["$end_pathname", "$end_hostname"];
            (with_host(web, host, path), Hidden)
        }
        "ExitClick" => (entry("$last_external_click_url"), Hidden),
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
        "InitialChannelType" => (entry("$channel_type"), Hidden),
        "InitialReferringDomain" => (entry("$entry_referring_domain"), Shown),
        "InitialReferringURL" => {
            let referrer = property("$session_entry_referrer");
            (call("cutQueryStringAndFragment", [referrer]), Hidden)
        }
        "InitialUTMSource" => (entry("$entry_utm_source"), Shown),
        "InitialUTMCampaign" => (entry("$entry_utm_campaign"), Shown),
        "InitialUTMMedium" => (entry("$entry_utm_medium"), Shown),
        "InitialUTMTerm" => (entry("$entry_utm_term"), Shown),
        "InitialUTMContent" => (entry("$entry_utm_content"), Shown),
        // As the first page view has them. PostHog shows these for `Initial...` to some.
        "FirstPageviewChannelType" => (entry("$page_channel_type"), Hidden),
        "FirstPageviewReferringDomain" => (entry("$page_referring_domain"), Shown),
        "FirstPageviewUTMSource" => (entry("$page_utm_source"), Shown),
        "FirstPageviewUTMCampaign" => (entry("$page_utm_campaign"), Shown),
        "FirstPageviewUTMMedium" => (entry("$page_utm_medium"), Shown),
        "FirstPageviewUTMTerm" => (entry("$page_utm_term"), Shown),
        "FirstPageviewUTMContent" => (entry("$page_utm_content"), Shown),
        "InitialUTMSourceMediumCampaign" | "FirstPageviewUTMSourceMediumCampaign" => {
            let [source, domain, medium, campaign] = match kind.starts_with("First") {
                true => [
                    "$page_utm_source",
                    "$page_referring_domain",
                    "$page_utm_medium",
                    "$page_utm_campaign",
                ],
                false => [
                    "$entry_utm_source",
                    "$entry_referring_domain",
                    "$entry_utm_medium",
                    "$entry_utm_campaign",
                ],
            };
            let value = expr_template(
                "concat(coalesce({source}, if({domain} = NULL, NULL, concat('referrer:', {domain})), '(none)'), ' / ',
                    coalesce({medium}, '(none)'), ' / ', coalesce({campaign}, '(none)'))",
                &[
                    ("source", entry(source)),
                    ("domain", entry(domain)),
                    ("medium", entry(medium)),
                    ("campaign", entry(campaign)),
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
    Ok(Breakdown {
        value,
        of_session,
        missing,
    })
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
    /// Each number now and before, as columns. Without a comparison there is nothing before,
    /// which some tables of PostHog show as 0: `always`.
    fn pairs(&self, time: &Expr, numbers: &[&str], always: bool) -> Built<Vec<(Expr, String)>> {
        let mut out = vec![];
        for (index, number) in numbers.iter().enumerate() {
            let of = |when| expr_template(number, &[("when", when)]);
            // Without a comparison, sessions from before the range count too.
            let now = match self.previous.is_some() || always {
                true => of(self.now(time))?,
                false => of(true.into())?,
            };
            let before = match self.previous.is_some() || always {
                true => of(self.before(time))?,
                false => null(),
            };
            out.push((now, format!("m{index}")));
            out.push((before, format!("p{index}")));
        }
        Ok(out)
    }
}

/// The numbers of each value for a kind of row, with `{when}` for the period.
struct Counting {
    metrics: Vec<Metric>,
    numbers: Vec<String>,
}

impl Counting {
    /// With a goal, the share of visitors who reached it is added by [`Self::pairs`].
    fn new(has_goal: bool, visitors: &str, views: &str, goals: &str, buyers: &str) -> Self {
        let mut metrics = vec![VISITORS];
        let mut numbers = vec![visitors];
        if has_goal {
            metrics.extend([
                metric("total_conversions", "TotalConversions", Kind::Total),
                metric("unique_conversions", "UniqueConversions", Kind::Total),
                metric("conversion_rate", "ConversionRate", Kind::Share),
            ]);
            numbers.extend([goals, buyers]);
        } else {
            metrics.push(VIEWS);
            numbers.push(views);
        }
        Self {
            metrics,
            numbers: numbers.into_iter().map(str::to_owned).collect(),
        }
    }

    fn with_bounces(mut self) -> Self {
        self.metrics.push(BOUNCES);
        self.numbers.push("avgIf($is_bounce, {when})".to_owned());
        self
    }

    fn pairs(&self, web: &Web, time: &Expr) -> Built<Vec<(Expr, String)>> {
        let numbers: Vec<&str> = self.numbers.iter().map(String::as_str).collect();
        let mut pairs = web.pairs(time, &numbers, false)?;
        if self.metrics.iter().any(|m| m.name == "conversion_rate") {
            // Now and before of visitors, conversions, and visitors who did it.
            let share = |all: usize, some: usize| {
                let values = [
                    ("all", pairs[all].0.clone()),
                    ("some", pairs[some].0.clone()),
                ];
                expr_template("if({all} = 0, NULL, {some} / {all})", &values)
            };
            let now = share(0, 4)?;
            let before = match web.previous {
                Some(_) => share(1, 5)?,
                None => null(),
            };
            pairs.extend([(now, "m3".to_owned()), (before, "p3".to_owned())]);
        }
        Ok(pairs)
    }
}

/// Counts by a property of the events, and by their time, as in PostHog.
fn by_event(web: &Web, breakdown: &Breakdown) -> Built<Table> {
    let goal = web.goal()?;
    let is_shown = match &goal {
        Some(goal) => or([is_page(), goal.clone()]),
        None => is_page(),
    };
    let counting = Counting::new(
        goal.is_some(),
        "uniqIf(person_id, {when})",
        "countIf({when})",
        "countIf({when} AND w_goal)",
        "uniqIf(person_id, {when} AND w_goal)",
    );
    let value = breakdown.value.clone();
    let is_language = web.node.breakdown_by.as_deref() == Some("Language");
    let mut query = match is_language {
        true => {
            let language = "if({value} = NULL, NULL, splitByChar('-', assumeNotNull({value}))[1])";
            let region =
                "topKIf(1)(splitByChar('-', assumeNotNull({value}))[2], {value} != NULL)[1]";
            let of = |text| expr_template(text, &[("value", value.clone())]);
            select([of(language)?.named("value"), of(region)?.named("region")])
        }
        false => select([value.named("value")]),
    };
    for (column, name) in counting.pairs(web, &timestamp())? {
        let mut column = column;
        column.visit_mut(&mut |expr| {
            if let (ExprKind::Field(chain), Some(goal)) = (&expr.kind, &goal)
                && chain.len() == 1
                && chain[0] == "w_goal"
            {
                *expr = goal.clone();
            }
            Ok(())
        })?;
        query = query.column(column.named(name));
    }
    let query = query
        .from("events")
        .filter(web.during(&timestamp()))
        .filter(is_shown)
        .filter(web.event_filters(Pick::All)?)
        .group_by([field(["value"])])
        .build();
    Ok(Table {
        query,
        metrics: counting.metrics,
    })
}

/// Counts by a property of the sessions, such as where they came from.
fn by_session(web: &Web, breakdown: &Breakdown) -> Built<Table> {
    let goal = web.goal()?;
    let with_bounces = web.node.include_bounce_rate == Some(true) && goal.is_none();
    let mut wanted = breakdown.of_session.clone();
    let mut counting = Counting::new(
        goal.is_some(),
        "uniqIf(w_person, {when})",
        "sumIf(w_views, {when})",
        "sumIf(w_goals, {when})",
        "uniqIf(w_buyer, {when} AND w_goals > 0)",
    );
    if with_bounces {
        wanted.push("$is_bounce");
        counting = counting.with_bounces();
    }
    let mut more = vec![];
    if let Some(goal) = &goal {
        more.push(("w_goals", call("countIf", [goal.clone()])));
        let person = field(["person_id"]);
        more.push(("w_buyer", call("anyIf", [person, goal.clone()])));
    }
    let inner = web.sessions(goal.as_ref(), Pick::All, &wanted, more)?;
    let mut query = select([breakdown.value.clone().named("value")]);
    for (column, name) in counting.pairs(web, &field(["w_start"]))? {
        query = query.column(column.named(name));
    }
    let query = query
        .from_query(inner, "w")
        .group_by([field(["value"])])
        .build();
    Ok(Table {
        query,
        metrics: counting.metrics,
    })
}

/// Counts by a property of the events, with the bounce rate of the sessions that began
/// with it, and for pages the time that people stayed.
fn with_bounces(web: &Web, breakdown: &Breakdown) -> Built<Table> {
    let time = timestamp();
    let is_page_table = web.node.breakdown_by.as_deref() == Some("Page");
    let numbers = |query: SelectBuilder, numbers: &[&str], time: &Expr| -> Built<Query> {
        let mut query = query;
        for (column, name) in web.pairs(time, numbers, is_page_table)? {
            query = query.column(column.named(name));
        }
        Ok(query.group_by([field(["value"])]).build())
    };
    let counts = select([breakdown.value.clone().named("value")])
        .from("events")
        .filter(web.during(&time))
        .filter(is_page())
        .filter(web.event_filters(Pick::All)?);
    let counts = numbers(
        counts,
        &["uniqIf(person_id, {when})", "countIf({when})"],
        &session_start(),
    )?;
    let (value, sessions) = if is_page_table {
        let (value, mut wanted) = entry_page(web);
        wanted.push("$is_bounce");
        let sessions = web.sessions(None, Pick::NoPath, &wanted, vec![])?;
        (value, sessions)
    } else {
        let first = call("argMin", [breakdown.value.clone(), timestamp()]);
        let more = vec![("w_value", first)];
        let sessions = web.sessions(None, Pick::All, &["$is_bounce"], more)?;
        (field(["w_value"]), sessions)
    };
    let bounces = select([value.named("value")]).from_query(sessions, "w");
    let bounces = numbers(bounces, &["avgIf($is_bounce, {when})"], &field(["w_start"]))?;

    let from = |table: &str, name: &str| field([table, name]);
    let on = |table: &str| eq(from("counts", "value"), from(table, "value"));
    let mut tables = vec![("counts", 0), ("counts", 1)];
    let mut metrics = vec![VISITORS, VIEWS];
    let mut query = select([from("counts", "value").named("value")])
        .from_query(counts, "counts")
        .join_query(JoinKind::Left, bounces, "bounces", on("bounces"));
    let has_time = is_page_table && web.node.include_avg_time_on_page == Some(true);
    if has_time {
        // The page after knows how long this one was open.
        let path = web.clean(property("$prev_pageview_pathname"));
        let is_after = parse_expr(
            "event IN ('$pageview', '$pageleave', '$screen')
                AND properties.$prev_pageview_duration != NULL",
        )?;
        let spent = select([with_host(web, property("$host"), path).named("value")])
            .from("events")
            .filter(web.during(&time))
            .filter(is_after)
            .filter(web.event_filters(Pick::PreviousPath)?);
        let seconds =
            "quantileIf(0.9)(least(toFloat(properties.$prev_pageview_duration), 86400), {when})";
        let spent = numbers(spent, &[seconds], &time)?;
        query = query.join_query(JoinKind::Left, spent, "spent", on("spent"));
        tables.push(("spent", 0));
        metrics.push(TIME);
    }
    tables.push(("bounces", 0));
    metrics.push(BOUNCES);
    for (index, (table, at)) in tables.into_iter().enumerate() {
        // With the time on page, PostHog shows what nobody knows as 0, also the bounce rate.
        let number = |name: &str| match table {
            "spent" | "bounces" if has_time => {
                let number = from(table, &format!("{name}{at}"));
                call("ifNull", [number, 0.0.into()])
            }
            _ => from(table, &format!("{name}{at}")),
        };
        let (now, before) = (number("m"), number("p"));
        query = query
            .column(now.named(format!("m{index}")))
            .column(before.named(format!("p{index}")));
    }
    let query = query.build();
    Ok(Table { query, metrics })
}

fn frustration(web: &Web, breakdown: &Breakdown) -> Built<Table> {
    let numbers = [
        "countIf({when} AND event = '$rageclick')",
        "countIf({when} AND event = '$dead_click')",
        "countIf({when} AND event = '$exception')",
    ];
    let mut query = select([breakdown.value.clone().named("value")]);
    for (column, name) in web.pairs(&session_start(), &numbers, false)? {
        query = query.column(column.named(name));
    }
    let kinds = parse_expr("event IN ('$rageclick', '$dead_click', '$exception')")?;
    let query = query
        .from("events")
        .filter(web.during(&timestamp()))
        .filter(kinds)
        .filter(web.event_filters(Pick::All)?)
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
    let wants_more =
        wants(web.node.include_bounce_rate) || wants(web.node.include_avg_time_on_page);
    let is_frustration = kind == "FrustrationMetrics";
    let table = match kind {
        "FrustrationMetrics" => frustration(web, &breakdown)?,
        _ if !breakdown.of_session.is_empty() => by_session(web, &breakdown)?,
        _ if wants_more && web.node.conversion_goal.is_none() => with_bounces(web, &breakdown)?,
        _ => by_event(web, &breakdown)?,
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
        Missing::Hidden => outer.filter(is_known(field(["value"]))),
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
