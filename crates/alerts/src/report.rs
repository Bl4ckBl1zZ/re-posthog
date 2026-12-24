//! The content of a report: the results of insights as tables. There is no browser on the
//! server that could draw them.

use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::TeamId;
use app_core::query::{Freshness, QueryRequest, QueryResponse};
use serde_json::Value;

use crate::evaluate::{round, source};
use crate::notice::{Section, Table, cut, sparkline};
use crate::shared::{Insight, link};

const ROWS: usize = 20;
const COLUMNS: usize = 8;
/// Of values over time.
const PERIODS: usize = 14;
const SERIES: usize = 5;

/// Filters and variables of a dashboard.
#[derive(Debug, Default)]
pub struct Overrides {
    pub filters: Option<Value>,
    pub variables: Option<Value>,
}

/// Fails only if it can work later.
pub async fn section(
    context: &Context,
    team: TeamId,
    insight: &Insight,
    overrides: &Overrides,
) -> Result<(Section, bool), ApiError> {
    let mut section = Section {
        title: insight.title().to_owned(),
        link: link(context, team, &format!("insights/{}", insight.short_id)),
        ..Section::default()
    };
    let filters = overrides.filters.as_ref();
    let around = filters.is_some_and(|filters| filters.get("import_loss").is_some());
    section.warning = insight.warning(around);
    let request = QueryRequest {
        query: insight.query.clone(),
        filters_override: overrides.filters.clone(),
        variables_override: overrides.variables.clone(),
        freshness: Freshness::CacheAllowed,
    };
    let answer = match context.query.run(team, request).await {
        Ok(answer) => answer,
        Err(error @ (ApiError::Unavailable(_) | ApiError::TooManyRequests)) => return Err(error),
        Err(error) => {
            if let ApiError::Internal(source) = &error {
                tracing::warn!(error = %source, "the query of a report failed");
            }
            section.warning = None;
            section.note = Some("This insight could not be computed.".into());
            return Ok((section, false));
        }
    };
    match table(&insight.query, &answer) {
        Some((table, note)) => {
            (section.table, section.note) = (table, note);
            section.lines = lines(&insight.query, &answer);
        }
        None => section.note = Some("Open the insight to see it.".into()),
    }
    Ok((section, true))
}

/// One small chart for each series over time.
fn lines(query: &Value, answer: &QueryResponse) -> Vec<String> {
    let is_over_time = matches!(
        source(query).get("kind").and_then(Value::as_str),
        Some("TrendsQuery" | "FunnelsQuery")
    );
    let list = answer.results.as_array().filter(|_| is_over_time);
    let line = |one: &Value| {
        let data = one.get("data")?.as_array()?;
        let last = &data[data.len().saturating_sub(PERIODS)..];
        let values: Vec<_> = last.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
        (values.len() > 1).then(|| format!("{} {}", sparkline(&values), cut(name(one), 40)))
    };
    let list = list.into_iter().flatten().take(SERIES);
    list.filter_map(line).collect()
}

/// How long the bar of each number is, compared with the largest of all columns after the first.
fn bars(rows: &[Vec<String>]) -> Vec<Vec<Option<f64>>> {
    let number = |cell: &String| {
        let text = cell.trim_end_matches('%').replace(',', "");
        text.parse().ok().filter(|value: &f64| *value >= 0.0)
    };
    let cells = rows.iter().flat_map(|row| row.iter().skip(1));
    let high = cells.filter_map(number).fold(0.0, f64::max);
    if high <= 0.0 || rows.len() < 2 {
        return vec![];
    }
    let bar = |(column, cell): (usize, &String)| {
        number(cell)
            .filter(|_| column > 0)
            .map(|value| value / high)
    };
    let row = |row: &Vec<String>| row.iter().enumerate().map(bar).collect();
    rows.iter().map(row).collect()
}

fn name(one: &Value) -> String {
    match text(one, "compare_label") {
        period if period.is_empty() => text(one, "label"),
        period => format!("{} ({period})", text(one, "label")),
    }
}

fn show(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Number(number) => number.as_f64().map_or_else(|| number.to_string(), round),
        other => other.to_string(),
    }
}

fn text(value: &Value, name: &str) -> String {
    value.get(name).map(show).unwrap_or_default()
}

fn more(count: usize, shown: usize, what: &str) -> Option<String> {
    (count > shown).then(|| format!("{} more {what} in the app.", count - shown))
}

/// `None` for kinds that are no table.
fn table(query: &Value, answer: &QueryResponse) -> Option<(Option<Table>, Option<String>)> {
    let list = answer.results.as_array()?;
    if list.is_empty() {
        return Some((None, Some("No data for this time.".into())));
    }
    match source(query).get("kind").and_then(Value::as_str)? {
        "HogQLQuery" | "EventsQuery" => {
            let names = answer.columns.as_ref()?;
            let row = |row: &Value| {
                let cells = row.as_array().into_iter().flatten();
                cells.take(COLUMNS).map(show).collect()
            };
            let rows = Table {
                headers: names.iter().take(COLUMNS).cloned().collect(),
                rows: list.iter().take(ROWS).map(row).collect(),
                // Its columns can be anything.
                bars: vec![],
            };
            Some((Some(rows), more(list.len(), ROWS, "rows")))
        }
        "TrendsQuery" => trends(list),
        "FunnelsQuery" if list[0].get("data").is_some() => trends(list),
        "FunnelsQuery" => {
            let funnels: Vec<&Value> = match list[0].is_array() {
                true => list.iter().collect(),
                false => vec![&answer.results],
            };
            let steps = |funnel: &&Value| {
                let steps = funnel.as_array().cloned().unwrap_or_default();
                let count = |step: &Value| step["count"].as_f64().unwrap_or(0.0);
                let all = steps.first().map_or(0.0, count);
                let row = |step: &Value| {
                    let part = if all == 0.0 {
                        0.0
                    } else {
                        count(step) / all * 100.0
                    };
                    let name = match text(step, "custom_name") {
                        name if name.is_empty() => text(step, "name"),
                        name => name,
                    };
                    let value = step.get("breakdown_value").map(show);
                    let name = match value.filter(|value| !value.is_empty()) {
                        Some(value) => format!("{name}, {value}"),
                        None => name,
                    };
                    vec![name, text(step, "count"), format!("{part:.1}%")]
                };
                steps.iter().map(row).collect::<Vec<_>>()
            };
            let rows: Vec<_> = funnels.iter().flat_map(steps).collect();
            let note = more(rows.len(), ROWS, "steps");
            let headers = ["Step", "People", "Conversion"].map(str::to_owned).to_vec();
            let rows: Vec<_> = rows.into_iter().take(ROWS).collect();
            // Of the count alone: the share says the same.
            let mut bars = bars(&rows.iter().map(|row| row[..2].to_vec()).collect::<Vec<_>>());
            bars.iter_mut().for_each(|row| row.push(None));
            Some((
                Some(Table {
                    headers,
                    rows,
                    bars,
                }),
                note,
            ))
        }
        _ => None,
    }
}

fn trends(list: &[Value]) -> Option<(Option<Table>, Option<String>)> {
    let days = list[0].get("days").and_then(Value::as_array);
    let Some(days) = days.filter(|days| !days.is_empty()) else {
        // One number for each series.
        list[0].get("aggregated_value")?;
        let rows = list.iter().take(ROWS);
        let rows = rows.map(|one| vec![name(one), text(one, "aggregated_value")]);
        let rows: Vec<_> = rows.collect();
        let table = Table {
            headers: vec!["Series".into(), "Value".into()],
            bars: bars(&rows),
            rows,
        };
        return Some((Some(table), more(list.len(), ROWS, "series")));
    };
    let shown = &list[..list.len().min(SERIES)];
    let mut headers = vec!["Date".to_owned()];
    headers.extend(shown.iter().map(name));
    let first = days.len().saturating_sub(PERIODS);
    let row = |index: usize| {
        let mut row = vec![show(&days[index])];
        let value = |one: &Value| one["data"].get(index).map(show).unwrap_or_default();
        row.extend(shown.iter().map(value));
        row
    };
    let rows: Vec<_> = (first..days.len()).rev().map(row).collect();
    let bars = bars(&rows);
    Some((
        Some(Table {
            headers,
            rows,
            bars,
        }),
        more(list.len(), SERIES, "series"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rows(
        kind: &str,
        results: Value,
        columns: Option<Vec<String>>,
    ) -> Option<(Option<Table>, Option<String>)> {
        let answer = QueryResponse {
            results,
            columns,
            types: None,
            has_more: false,
            is_cached: false,
            calculated_at: chrono::Utc::now(),
            more: Default::default(),
        };
        table(
            &json!({"kind": "InsightVizNode", "source": {"kind": kind}}),
            &answer,
        )
    }

    fn some(kind: &str, results: Value, columns: Option<Vec<String>>) -> (Table, Option<String>) {
        let (table, note) = rows(kind, results, columns).unwrap();
        (table.unwrap(), note)
    }

    #[test]
    fn series_become_small_charts() {
        assert_eq!(sparkline(&[0.0, 7.0, 14.0]), "▁▅█");
        assert_eq!(sparkline(&[3.0, 3.0]), "██");
        assert_eq!(sparkline(&[0.0, 0.0]), "▁▁");
        assert_eq!(bars(&[vec!["a".into(), "0".into()]]), Vec::<Vec<_>>::new());
        let rows = [["Mon", "1,000"], ["Tue", "x"]].map(|row| row.map(str::to_owned).to_vec());
        assert_eq!(bars(&rows), [vec![None, Some(1.0)], vec![None, None]]);
    }

    #[test]
    fn results_become_tables() {
        let many: Vec<_> = (0..30).map(|n| json!([n, "x"])).collect();
        let columns = Some(vec!["n".to_owned(), "x".to_owned()]);
        let (table, note) = some("HogQLQuery", json!(many), columns);
        assert_eq!((table.headers.len(), table.rows.len()), (2, 20));
        assert_eq!(note.unwrap(), "10 more rows in the app.");

        let days: Vec<_> = (1..=20).map(|day| format!("2026-12-{day:02}")).collect();
        let data: Vec<_> = (1..=20).collect();
        let one = json!([{"label": "Views", "days": days, "data": data}]);
        let (table, note) = some("TrendsQuery", one, None);
        assert_eq!(table.rows[0], ["2026-12-20", "20"]);
        assert_eq!((table.rows.len(), note), (14, None));
        assert_eq!(table.bars[0], [None, Some(1.0)]);

        let total = json!([{"label": "Views", "aggregated_value": 1.5}]);
        let (table, _) = some("TrendsQuery", total, None);
        assert_eq!(table.rows, [["Views", "1.5"]]);

        let steps = json!([{"name": "a", "count": 4}, {"name": "b", "count": 1}]);
        let (table, _) = some("FunnelsQuery", steps, None);
        assert_eq!(table.rows[1], ["b", "1", "25.0%"]);
        assert_eq!(table.bars[1], [None, Some(0.25), None]);

        assert!(rows("RetentionQuery", json!([{"values": []}]), None).is_none());
        assert!(rows("TrendsQuery", json!([]), None).unwrap().1.is_some());
    }
}
