//! Clicks to other sites, web vitals by page, and where sessions came from.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Built, Found, Pick, Results, Web, ask, columns, timestamp};
use crate::engine::Answer;
use crate::filters::{Scope, is_empty, wrong};
use crate::hogql::ast::{Expr, Query};
use crate::hogql::build::*;
use crate::hogql::parse_expr;
use crate::insights::Insight;

/// Takes the row that is only there to know if there are more.
fn page(answer: &mut Answer, limit: u32) -> (Vec<Vec<Value>>, bool) {
    let mut rows = std::mem::take(&mut answer.rows.rows);
    let has_more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    (rows, has_more)
}

fn clicks_query(web: &Web) -> Built<(Query, u32)> {
    let url = match web.node.strip_query_params {
        Some(true) => parse_expr("cutQueryStringAndFragment(properties.$external_click_url)")?,
        _ => property("$external_click_url"),
    };
    let inner = query_template(
        "SELECT any(person_id) AS w_person, count() AS w_clicks, {url} AS w_url,
            min(session.$start_timestamp) AS w_start
         FROM events WHERE {time} AND event = '$autocapture'
            AND properties.$event_type = 'click'
            AND properties.$external_click_url != NULL AND properties.$external_click_url != ''
            AND cutToFirstSignificantSubdomain(properties.$external_click_url)
                != cutToFirstSignificantSubdomain(properties.$host)
            AND {filters}
         GROUP BY $session_id, w_url",
        &[
            ("url", web.clean(url)),
            ("time", web.during(&timestamp())),
            ("filters", web.event_filters(Pick::All)?),
        ],
    )?;
    let start = field(["w_start"]);
    let mut query = select([field(["w_url"]).named("url")]);
    for (letter, when) in [("n", web.now(&start)), ("b", web.before(&start))] {
        let sum = |name: &str, column: &str| call(name, [field([column]), when.clone()]);
        query = query
            .column(sum("uniqIf", "w_person").named(format!("{letter}_visitors")))
            .column(sum("sumIf", "w_clicks").named(format!("{letter}_clicks")));
    }
    let (order, descending) = web.order();
    let by = match order {
        Some("Visitors") => "visitors",
        _ => "clicks",
    };
    let way = if descending { Order::Desc } else { Order::Asc };
    let (limit, offset) = web.limits();
    let query = query
        .from_query(inner, "w")
        .group_by([field(["url"])])
        .having(parse_expr("n_clicks > 0 OR b_clicks > 0")?)
        .order_by(field([format!("n_{by}")]), way)
        .order_by(field([format!("b_{by}")]), way)
        .order_by(field(["url"]), Order::Asc)
        .limit(limit + 1)
        .offset(offset);
    Ok((query.build(), limit))
}

pub(super) async fn clicks(insight: &Insight<'_>, web: &Arc<Web>) -> Found {
    let (mut answer, limit) = ask(insight, web, clicks_query).await?;
    let (rows, has_more) = page(&mut answer, limit);
    let compared = web.previous.is_some();
    let rows = rows.iter().map(|row| {
        let pair = |index: usize| {
            let before = compared.then(|| row[index + 2].clone());
            json!([row[index], before])
        };
        json!([row[0], pair(1), pair(2)])
    });
    let results = Results {
        results: Value::Array(rows.collect()),
        columns: Some(columns(["url", "visitors", "clicks"])),
        has_more,
    };
    Ok((answer, results))
}

fn vitals_query(web: &Web) -> Built<(Query, ())> {
    let node = &web.node;
    let share = match node.percentile.as_deref() {
        Some("p75") => 0.75,
        Some("p90") => 0.9,
        Some("p99") => 0.99,
        _ => return Err(wrong("`percentile` must be p75, p90 or p99.")),
    };
    let metric = match node.metric.as_deref() {
        Some(metric @ ("INP" | "LCP" | "CLS" | "FCP")) => metric,
        _ => return Err(wrong("`metric` must be INP, LCP, CLS or FCP.")),
    };
    let Some((good, poor)) = node.thresholds else {
        return Err(wrong("`thresholds` needs two numbers."));
    };
    let value = || {
        call(
            "toFloat",
            [property(&format!("$web_vitals_{metric}_value"))],
        )
    };
    let inner = query_template(
        "SELECT {path} AS path, {percentile} AS value, count({value}) AS samples
         FROM events WHERE {time} AND event = '$web_vitals' AND {filters}
         GROUP BY path HAVING path != NULL AND value >= 0 AND samples >= {least}",
        &[
            ("path", web.clean(property("$pathname"))),
            (
                "percentile",
                call_with("quantile", [share.into()], [value()]),
            ),
            ("value", value()),
            ("time", web.now(&timestamp())),
            ("filters", web.event_filters(Pick::All)?),
            ("least", node.min_samples.unwrap_or(1).max(1).into()),
        ],
    )?;
    let band = expr_template(
        "multiIf(value <= {good}, 'good', value <= {poor}, 'needs_improvements', 'poor')",
        &[("good", good.into()), ("poor", poor.into())],
    )?;
    // The worst pages first, 20 of each band.
    let columns = [field(["path"]), field(["value"]), field(["samples"])];
    let query = select([band.named("band")]);
    let query = columns.into_iter().fold(query, SelectBuilder::column);
    let query = query
        .from_query(inner, "w")
        .order_by(field(["value"]), Order::Desc)
        .order_by(field(["path"]), Order::Asc)
        .limit_by(20, [field(["band"])]);
    Ok((query.build(), ()))
}

pub(super) async fn vitals(insight: &Insight<'_>, web: &Arc<Web>) -> Found {
    let (answer, ()) = ask(insight, web, vitals_query).await?;
    let band = |name: &str| {
        let rows = answer.rows.rows.iter().filter(|row| row[0] == name);
        let rows = rows.map(|row| json!({"path": row[1], "value": row[2], "count": row[3]}));
        rows.collect::<Vec<_>>()
    };
    let results = json!([{
        "good": band("good"),
        "needs_improvements": band("needs_improvements"),
        "poor": band("poor"),
    }]);
    let results = Results {
        results,
        columns: None,
        has_more: false,
    };
    Ok((answer, results))
}

const AD_IDS: [&str; 15] = [
    "gclid",
    "gad_source",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "fbclid",
    "msclkid",
    "twclid",
    "li_fat_id",
    "mc_cid",
    "igshid",
    "ttclid",
    "_kx",
    "irclid",
];

/// Name in `groupBy`, name of the column.
const ORIGINS: [(&str, &str, &str); 7] = [
    ("ChannelType", "channel_type", "$channel_type"),
    (
        "ReferringDomain",
        "referring_domain",
        "$entry_referring_domain",
    ),
    ("Source", "utm_source", "$entry_utm_source"),
    ("Medium", "utm_medium", "$entry_utm_medium"),
    ("Campaign", "utm_campaign", "$entry_utm_campaign"),
    ("AdIds", "ad_ids", ""),
    ("InitialURL", "example_entry_urls", "$entry_current_url"),
];

/// The value for origins that sessions are grouped by, else the ten most common ones.
fn attribution_query(web: &Web) -> Built<(Query, u32)> {
    let wanted = web.node.group_by.as_deref().unwrap_or_default();
    let known = |name: &String| ORIGINS.iter().any(|(other, ..)| other == name);
    if let Some(other) = wanted.iter().find(|name| !known(name)) {
        return Err(wrong(format!("Sessions have no `{other}` to group by.")));
    }
    let ad_ids = AD_IDS.map(|name| {
        let id = field([format!("$entry_{name}")]);
        call("if", [call("isNotNull", [id]), name.into(), "".into()])
    });
    let ad_ids = expr_template(
        "nullIf(arrayStringConcat(arrayFilter(x -> x != '', {ids}), ','), '')",
        &[("ids", array(ad_ids))],
    )?;
    let mut query = select([call("count", []).named("w_count")]);
    let mut keys: Vec<Expr> = vec![];
    for (name, column, from) in ORIGINS {
        let value = match from {
            "" => ad_ids.clone(),
            from => field([from]),
        };
        let alias = format!("w_{column}");
        query = query.column(if wanted.iter().any(|other| other == name) {
            keys.push(field([alias.as_str()]));
            value.named(alias)
        } else {
            call_with("topK", [10.into()], [value]).named(alias)
        });
    }
    let mut query = query.from("sessions").group_by(keys.clone());
    if let Some(filters) = &web.node.filters {
        let start = field(["$start_timestamp"]);
        if filters.date_range.is_some() {
            query = query.filter(web.now(&start));
        }
        if !is_empty(&filters.properties) {
            let own = web
                .target
                .filter("sessions", Scope::Session, &filters.properties)?;
            query = query.filter(own);
        }
    }
    let (limit, offset) = web.limits();
    let mut query = query.order_by(field(["w_count"]), Order::Desc);
    for key in keys {
        query = query.order_by(key, Order::Asc);
    }
    Ok((query.limit(limit + 1).offset(offset).build(), limit))
}

pub(super) async fn attribution(insight: &Insight<'_>, web: &Arc<Web>) -> Found {
    let (mut answer, limit) = ask(insight, web, attribution_query).await?;
    let (rows, has_more) = page(&mut answer, limit);
    let mut names = columns(["count"]);
    names.extend(ORIGINS.map(|(_, column, _)| format!("context.columns.{column}")));
    let results = Results {
        results: rows.into_iter().map(Value::Array).collect(),
        columns: Some(names),
        has_more,
    };
    Ok((answer, results))
}
