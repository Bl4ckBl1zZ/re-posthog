//! `ExperimentQuery` and `ExperimentExposureQuery`: the results of a metric, and how many
//! people saw each variant. Both are asked for like any other query.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use app_core::auth::{Scope, TeamAccess};
use app_core::context::Context;
use app_core::error::ApiError;
use app_core::ids::ProjectId;
use app_core::json::Document;
use app_core::query::{Freshness, QueryRequest, QueryResponse};
use app_core::teams::Team;
use app_query::engine::{Target, target};
use app_query::extra;
use async_trait::async_trait;
use axum::http::HeaderMap;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Value, json};

use crate::distributions::chi_squared_above;
use crate::health;
use crate::metric::{Criteria, Kind, Metric};
use crate::query::{MULTIPLE, Plan};
use crate::record::{Experiment, baseline, variant_keys};
use crate::statistics::{Before, Pair, Quantile, Statistic, Sums, bayesian, frequentist};

pub fn register() {
    extra::register("ExperimentQuery", Arc::new(Results { exposures: false }));
    extra::register(
        "ExperimentExposureQuery",
        Arc::new(Results { exposures: true }),
    );
}

struct Results {
    exposures: bool,
}

/// An experiment with what its queries need.
pub struct Subject {
    pub experiment: Experiment,
    pub filters: Value,
    pub flag_key: String,
    pub variants: Vec<String>,
    target: Target,
    actions: HashMap<i64, Value>,
}

#[async_trait]
impl extra::Node for Results {
    async fn run(
        &self,
        context: &Context,
        headers: &HeaderMap,
        access: &TeamAccess,
        query: &Value,
    ) -> Result<Value, ApiError> {
        let team = &access.team;
        let scope = Scope::read("experiment");
        context.auth.team(headers, team.id, scope).await?;
        let id = query["experiment_id"]
            .as_i64()
            .ok_or_else(|| ApiError::invalid("experiment_id", "experiment_id is required"))?;
        let mut subject = Subject::load(context, team, id).await?;
        match self.exposures {
            true => exposures(context, &mut subject).await,
            false => metric(context, &mut subject, &query["metric"], None).await,
        }
    }
}

impl Subject {
    pub fn team(&self) -> &Team {
        &self.target.team
    }

    pub async fn load(context: &Context, team: &Arc<Team>, id: i64) -> Result<Self, ApiError> {
        let mut db = context.postgres.acquire().await?;
        let experiment = Experiment::find(&mut db, team.id, id, false).await?;
        if experiment.deleted {
            return Err(ApiError::NotFound);
        }
        let (flag_key, filters): (String, Value) =
            sqlx::query_as("SELECT key, filters FROM feature_flags WHERE team_id = $1 AND id = $2")
                .bind(team.id)
                .bind(experiment.feature_flag_id)
                .fetch_one(&mut *db)
                .await?;
        drop(db);
        let mut variants = variant_keys(&filters);
        variants.retain(|key| !experiment.excluded_variants.contains(key));
        Ok(Self {
            experiment,
            filters,
            flag_key,
            variants,
            target: target(context, team.clone()).await?,
            actions: HashMap::new(),
        })
    }
}

async fn actions(
    context: &Context,
    project: ProjectId,
    ids: &[i64],
) -> Result<HashMap<i64, Value>, ApiError> {
    let rows: Vec<(i64, Document)> = sqlx::query_as(
        "SELECT id, steps FROM actions \
         WHERE project_id = $1 AND id = ANY($2) AND deleted_at IS NULL",
    )
    .bind(project)
    .bind(ids)
    .fetch_all(&context.postgres)
    .await?;
    let rows = rows.into_iter();
    Ok(rows.map(|(id, steps)| (id, steps.value)).collect())
}

impl Subject {
    /// `until`: as it was at this time.
    pub fn plan<'a>(
        &'a self,
        criteria: &'a Criteria,
        start: DateTime<Utc>,
        until: Option<DateTime<Utc>>,
    ) -> Plan<'a> {
        let group = self.filters["aggregation_group_type_index"].as_u64();
        let now = until.unwrap_or_else(Utc::now).min(Utc::now());
        Plan {
            target: &self.target,
            actions: &self.actions,
            flag_key: &self.flag_key,
            variants: &self.variants,
            group: group
                .and_then(|index| u8::try_from(index).ok())
                .filter(|index| *index < 5),
            criteria,
            from: start,
            // The end is now for a while, so that the same query can be answered again
            // from what is kept.
            to: self.experiment.end_date.unwrap_or(now).min(now),
            now,
            only_matured: self.experiment.only_count_matured_users,
            lookback: self.lookback(),
        }
    }

    /// Days, if the result should be made more exact with what people did before.
    fn lookback(&self) -> Option<i64> {
        let settings = &self.target.team.settings;
        let config = &self.experiment.stats_config["cuped"];
        let enabled = match config.get("enabled") {
            Some(enabled) => enabled == true,
            None => settings["default_cuped_enabled"] == true,
        };
        let days = config["lookback_days"]
            .as_i64()
            .or(settings["default_cuped_lookback_days"].as_i64());
        enabled.then(|| days.unwrap_or(14).clamp(1, 30))
    }

    /// Reads the actions with these ids, which the queries need.
    pub async fn load_actions(&mut self, context: &Context, ids: &[i64]) -> Result<(), ApiError> {
        self.actions = actions(context, self.team().project_id, ids).await?;
        Ok(())
    }

    pub async fn run(&self, context: &Context, hogql: &str) -> Result<QueryResponse, ApiError> {
        let request = QueryRequest {
            query: json!({"kind": "HogQLQuery", "query": hogql}),
            filters_override: None,
            variables_override: None,
            freshness: Freshness::Recalculate,
        };
        context.query.run(self.target.team.id, request).await
    }
}

/// More are too many for a list that somebody waits for.
const MAX_FROZEN: usize = 200_000;

/// Everybody who takes part, as the ids of persons. Test accounts too: the question is who
/// keeps a variant, and not who counts.
pub async fn participants(
    context: &Context,
    subject: &mut Subject,
) -> Result<Vec<uuid::Uuid>, ApiError> {
    let criteria = Criteria {
        without_test_accounts: false,
        // Those who were called and did nothing more have a variant too.
        activation: None,
        ..criteria_of(&subject.experiment)?
    };
    let Some(start) = subject.experiment.start_date else {
        return Ok(vec![]);
    };
    subject.actions = actions(context, subject.team().project_id, &criteria.action_ids()).await?;
    let hogql = subject.plan(&criteria, start, None).exposed_people()?;
    let query = json!({"kind": "HogQLQuery", "query": hogql});
    let people = context.query.people(subject.team().id, &query).await?;
    if people.ids.len() > MAX_FROZEN {
        return Err(ApiError::Invalid {
            code: "invalid_input",
            detail: format!(
                "This experiment has too many exposed users (over {MAX_FROZEN}) to freeze instantly."
            ),
            attr: None,
        });
    }
    let ids = people.ids.iter();
    Ok(ids.filter_map(|id| id.parse().ok()).collect())
}

pub fn criteria_of(experiment: &Experiment) -> Result<Criteria, ApiError> {
    Criteria::parse(&experiment.exposure_criteria)
        .map_err(|error| ApiError::invalid("exposure_criteria", error))
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

/// Whole numbers without a point, as PostHog writes counts.
fn show_number(value: f64) -> Value {
    match value.fract() == 0.0 && value.abs() < 9e15 {
        true => json!(value as i64),
        false => json!(value),
    }
}

/// The result of a metric, today or as it was at another time.
pub async fn metric(
    context: &Context,
    subject: &mut Subject,
    definition: &Value,
    until: Option<DateTime<Utc>>,
) -> Result<Value, ApiError> {
    let metric = Metric::parse(definition).map_err(|error| ApiError::invalid("metric", error))?;
    let criteria = criteria_of(&subject.experiment)?;
    let Some(start) = subject.experiment.start_date else {
        return Err(ApiError::invalid(
            "experiment_id",
            "Experiment has not been launched yet.",
        ));
    };
    let mut ids = metric.action_ids();
    ids.extend(criteria.action_ids());
    subject.actions = actions(context, subject.target.team.project_id, &ids).await?;
    let plan = subject.plan(&criteria, start, until);
    let hogql = plan.metric(&metric)?;
    let answer = subject.run(context, &hogql).await?;
    let rows = Row::read(&answer.results, !metric.breakdowns().is_empty());
    let has_before = plan.lookback_for(&metric).is_some();
    // Quantiles of parts do not add up to the one of all.
    let whole = match &metric.kind {
        Kind::Quantile { .. } if !metric.breakdowns().is_empty() => {
            let hogql = plan.metric(&metric.without_breakdowns())?;
            Row::read(&subject.run(context, &hogql).await?.results, false)
        }
        _ => rows.clone(),
    };

    let config = &subject.experiment.stats_config;
    let comparison = Comparison {
        settings: Settings::new(config, &subject.target.team.settings),
        control: baseline(config, &subject.variants),
        variants: &subject.variants,
        metric: &metric,
        has_before,
    };
    let (baseline, variants) = comparison.compare(&whole)?;
    let mut shown = json!({
        "kind": "ExperimentQuery",
        "metric": definition,
        // PostHog's clients read the two below, and ours the results of any query.
        "results": {"baseline": baseline, "variant_results": variants},
        "baseline": baseline,
        "variant_results": variants,
        "hogql": hogql,
        "is_cached": answer.is_cached,
        "last_refresh": answer.calculated_at,
        "timezone": subject.target.team.timezone,
    });
    if !rows.is_empty() && !metric.breakdowns().is_empty() {
        let groups: BTreeSet<&Vec<String>> = rows.iter().map(|row| &row.breakdown).collect();
        let parts = groups.into_iter().take(MAX_BREAKDOWNS).map(|group| {
            let own = rows.iter().filter(|row| row.breakdown == *group);
            let own: Vec<Row> = own.cloned().collect();
            let (baseline, variants) = comparison.compare(&own)?;
            Ok(json!({"breakdown_value": group, "baseline": baseline, "variants": variants}))
        });
        let parts: Result<Vec<Value>, ApiError> = parts.collect();
        let parts: Value = parts?.into();
        shown["results"]["breakdown_results"] = parts.clone();
        shown["breakdown_results"] = parts;
    }
    Ok(shown)
}

/// More would not fit on a page, and cost a test each.
const MAX_BREAKDOWNS: usize = 1000;

/// A row of [`Plan::metric`].
#[derive(Clone)]
struct Row {
    variant: String,
    breakdown: Vec<String>,
    numbers: Vec<f64>,
    /// Values for [`Quantile::levels`].
    grid: Vec<f64>,
}

impl Row {
    fn read(results: &Value, has_breakdown: bool) -> Vec<Self> {
        let rows = results.as_array().into_iter().flatten();
        let rows = rows.filter_map(Value::as_array).map(|row| {
            let (names, values) = row.split_at(1 + usize::from(has_breakdown));
            let breakdown = names.get(1).and_then(Value::as_array).into_iter().flatten();
            let breakdown = breakdown.map(|value| value.as_str().unwrap_or_default().to_owned());
            let grid = values.last().and_then(Value::as_array);
            Self {
                variant: names[0].as_str().unwrap_or_default().to_owned(),
                breakdown: breakdown.collect(),
                numbers: values.iter().map(number).collect(),
                grid: grid.into_iter().flatten().map(number).collect(),
            }
        });
        rows.collect()
    }
}

struct Comparison<'a> {
    settings: Settings,
    control: String,
    variants: &'a [String],
    metric: &'a Metric,
    has_before: bool,
}

impl Comparison<'_> {
    /// The control group, and the others with their tests. Rows of a variant are added up.
    fn compare(&self, rows: &[Row]) -> Result<(Value, Vec<Value>), ApiError> {
        let metric = self.metric;
        let read = |key: &String| {
            let mut numbers = vec![0.0; 3];
            let mut grid = vec![];
            for row in rows.iter().filter(|row| row.variant == *key) {
                numbers.resize(row.numbers.len().max(numbers.len()), 0.0);
                for (sum, number) in numbers.iter_mut().zip(&row.numbers) {
                    *sum += number;
                }
                if !row.grid.is_empty() {
                    grid.clone_from(&row.grid);
                }
            }
            Counted::new(key, metric, self.has_before, numbers, grid)
        };
        let counted: Vec<Counted> = self.variants.iter().map(read).collect();
        let Some(base) = counted.iter().find(|variant| variant.key == self.control) else {
            return Err(ApiError::Invalid {
                code: "no_data",
                detail: format!(
                    "No exposures for the '{}' variant yet. Results can be calculated once it has data.",
                    self.control
                ),
                attr: None,
            });
        };
        let relative = self.settings.relative;
        let base_failures = base.failures(metric, true, relative);
        let mut baseline = base.show();
        baseline["validation_failures"] = json!(base_failures);
        let others = counted.iter().filter(|other| other.key != self.control);
        let variants = others.map(|variant| {
            let failures = variant.failures(metric, false, relative);
            let mut shown = variant.show();
            let usable = base_failures.is_empty() && failures.is_empty();
            shown["validation_failures"] = json!(failures);
            let pair = usable.then_some((variant, base));
            self.settings.compare(&mut shown, pair, metric);
            shown
        });
        Ok((baseline, variants.collect()))
    }
}

/// What a variant's people did, in sums.
struct Counted {
    key: String,
    values: Sums,
    steps: Vec<f64>,
    /// The denominator of ratio and retention.
    bottom: Option<(Sums, f64)>,
    before: Option<Before>,
    grid: Option<Vec<f64>>,
}

impl Counted {
    /// `numbers` are a row of [`Plan::metric`] without the variant.
    fn new(
        key: &str,
        metric: &Metric,
        has_before: bool,
        numbers: Vec<f64>,
        grid: Vec<f64>,
    ) -> Self {
        let at = |index: usize| numbers.get(index).copied().unwrap_or(0.0);
        let n = at(0);
        let more = Sums {
            n,
            sum: at(3),
            squares: at(4),
        };
        let mut counted = Self {
            key: key.to_owned(),
            values: Sums {
                n,
                sum: at(1),
                squares: at(2),
            },
            steps: vec![],
            bottom: None,
            before: None,
            grid: None,
        };
        match &metric.kind {
            Kind::Funnel { series, .. } => {
                counted.steps = (0..series.len()).map(|step| at(3 + step)).collect();
                let next = 3 + series.len();
                if has_before {
                    counted.before = Some(Before {
                        values: Sums {
                            n,
                            sum: at(next),
                            squares: at(next + 1),
                        },
                        products: at(next + 2),
                    });
                }
            }
            Kind::Quantile { .. } => {
                counted.bottom = Some((more, at(5)));
                counted.grid = Some(grid);
            }
            Kind::Ratio { .. } | Kind::Retention { .. } => counted.bottom = Some((more, at(5))),
            Kind::Mean { .. } if has_before => {
                counted.before = Some(Before {
                    values: more,
                    products: at(5),
                });
            }
            Kind::Mean { .. } => {}
        }
        counted
    }

    /// Why nothing can be said about this variant, with PostHog's words.
    fn failures(&self, metric: &Metric, is_baseline: bool, relative: bool) -> Vec<&'static str> {
        let mut failures = Vec::new();
        if self.values.n < 50.0 {
            failures.push("not-enough-exposures");
        }
        let too_little = match metric.kind {
            Kind::Funnel { .. } | Kind::Retention { .. } => self.values.sum < 5.0,
            Kind::Ratio { .. } => self.bottom.is_none_or(|(bottom, _)| bottom.sum == 0.0),
            Kind::Quantile { .. } => self.quantile(metric).is_none(),
            Kind::Mean { .. } => false,
        };
        if too_little {
            failures.push("not-enough-metric-data");
        }
        let is_zero = match metric.kind {
            Kind::Quantile { .. } => {
                let quantile = self.quantile(metric).map(|quantile| quantile.value());
                relative && quantile == Some(0.0)
            }
            _ => self.values.sum == 0.0,
        };
        if is_baseline && is_zero {
            failures.push("baseline-mean-is-zero");
        }
        failures
    }

    fn quantile(&self, metric: &Metric) -> Option<Quantile> {
        let Kind::Quantile { quantile, .. } = metric.kind else {
            return None;
        };
        let (events, products) = self.bottom?;
        let grid = self.grid.as_deref()?;
        Quantile::new(quantile, grid, self.values, events, products).ok()
    }

    pub fn statistic(&self, metric: &Metric) -> Statistic {
        if let Some(quantile) = self.quantile(metric) {
            return Statistic::Quantile(quantile);
        }
        let share = Statistic::Proportion {
            n: self.values.n,
            sum: self.values.sum,
        };
        match (&metric.kind, self.bottom) {
            (Kind::Funnel { .. }, _)
            | (
                Kind::Mean {
                    threshold: Some(_), ..
                },
                _,
            ) => share,
            (_, Some((bottom, products))) => Statistic::Ratio {
                top: self.values,
                bottom,
                products,
            },
            _ => Statistic::Mean(self.values),
        }
    }

    fn show(&self) -> Value {
        let mut shown = json!({
            "key": self.key,
            "number_of_samples": show_number(self.values.n),
            "sum": show_number(self.values.sum),
            "sum_squares": show_number(self.values.squares),
        });
        if !self.steps.is_empty() {
            shown["step_counts"] = self.steps.iter().copied().map(show_number).collect();
        }
        if let Some((bottom, products)) = &self.bottom {
            shown["denominator_sum"] = show_number(bottom.sum);
            shown["denominator_sum_squares"] = show_number(bottom.squares);
            shown["numerator_denominator_sum_product"] = show_number(*products);
        }
        if let Some(grid) = &self.grid {
            shown["quantile_grid"] = grid.iter().copied().map(show_number).collect();
        }
        if let Some(before) = &self.before {
            shown["covariate_sum"] = show_number(before.values.sum);
            shown["covariate_sum_squares"] = show_number(before.values.squares);
            shown["covariate_sum_product"] = show_number(before.products);
        }
        shown
    }
}

/// How to test, from the experiment, the project, or PostHog's defaults.
struct Settings {
    is_frequentist: bool,
    /// The level of the interval, or alpha.
    level: f64,
    relative: bool,
    sequential: Option<f64>,
}

impl Settings {
    fn new(config: &Value, team: &Value) -> Self {
        let is_frequentist = config["method"] == "frequentist";
        let own = match is_frequentist {
            true => &config["frequentist"],
            false => &config["bayesian"],
        };
        let (name, default) = match is_frequentist {
            true => ("alpha", 0.05),
            false => ("ci_level", 0.95),
        };
        let between = |value: &Value, low: f64, high: f64| {
            let value = value.as_f64().or_else(|| value.as_str()?.parse().ok());
            value.filter(|value| (low..=high).contains(value))
        };
        let is_sequential = match own.get("sequential_testing_enabled") {
            Some(enabled) => enabled == true,
            None => team["default_sequential_testing_enabled"] == true,
        };
        let tuning = between(&own["sequential_tuning_parameter"], 1.0, 1e9)
            .or_else(|| between(&team["default_sequential_tuning_parameter"], 1.0, 1e9));
        Self {
            is_frequentist,
            level: between(&own[name], 0.0, 1.0).unwrap_or(default),
            relative: own["difference_type"] != "ABSOLUTE",
            sequential: (is_frequentist && is_sequential).then(|| tuning.unwrap_or(5000.0)),
        }
    }

    /// Adds the result of the test, if there is enough to test.
    fn compare(&self, shown: &mut Value, pair: Option<(&Counted, &Counted)>, metric: &Metric) {
        let pair = pair.and_then(|(test, control)| {
            let both = Pair::new(test.statistic(metric), control.statistic(metric)).ok()?;
            match (test.before, control.before) {
                (Some(test), Some(control)) => both.adjusted(test, control).ok(),
                _ => Some(both),
            }
        });
        if self.is_frequentist {
            shown["method"] = "frequentist".into();
            let result =
                pair.and_then(|p| frequentist(&p, self.level, self.relative, self.sequential).ok());
            if let Some(result) = result {
                shown["p_value"] = json!(result.p_value);
                shown["confidence_interval"] = json!(result.interval);
                shown["significant"] = json!(result.significant);
            }
            return;
        }
        shown["method"] = "bayesian".into();
        if let Some(result) = pair.and_then(|p| bayesian(&p, self.level, self.relative).ok()) {
            shown["chance_to_win"] = json!(result.chance_to_win);
            shown["credible_interval"] = json!(result.interval);
            shown["significant"] = json!(result.significant);
        }
    }
}

async fn exposures(context: &Context, subject: &mut Subject) -> Result<Value, ApiError> {
    let criteria = criteria_of(&subject.experiment)?;
    let empty = json!({
        "kind": "ExperimentExposureQuery", "timeseries": [], "total_exposures": {},
        "results": {"timeseries": [], "total_exposures": {}, "sample_ratio_mismatch": null},
        "date_range": {"date_from": null, "date_to": null},
    });
    let Some(start) = subject.experiment.start_date else {
        return Ok(empty);
    };
    subject.actions = actions(
        context,
        subject.target.team.project_id,
        &criteria.action_ids(),
    )
    .await?;
    let plan = subject.plan(&criteria, start, None);
    let (from, to) = (plan.from, plan.to);
    let answer = subject.run(context, &plan.exposures_by_day()?).await?;
    let mut counts: BTreeMap<(String, NaiveDate), i64> = BTreeMap::new();
    for row in answer.results.as_array().into_iter().flatten() {
        let day = row[0].as_str().and_then(|day| day.get(..10)?.parse().ok());
        if let (Some(day), Some(variant)) = (day, row[1].as_str()) {
            counts.insert((variant.to_owned(), day), number(&row[2]) as i64);
        }
    }
    let timezone = subject.target.clock.timezone;
    let day_of = |time: DateTime<Utc>| time.with_timezone(&timezone).date_naive();
    let days: Vec<NaiveDate> = day_of(from)
        .iter_days()
        .take_while(|day| *day <= day_of(to))
        // More than ten years.
        .take(4000)
        .collect();
    let mut keys = subject.variants.clone();
    if counts.keys().any(|(variant, _)| variant == MULTIPLE) {
        keys.push(MULTIPLE.to_owned());
    }
    let (mut series, mut totals) = (Vec::new(), serde_json::Map::new());
    for key in &keys {
        let mut total = 0;
        let mut sums = Vec::with_capacity(days.len());
        for day in &days {
            total += counts.get(&(key.clone(), *day)).copied().unwrap_or(0);
            sums.push(total);
        }
        series.push(json!({"variant": key, "days": days, "exposure_counts": sums}));
        totals.insert(key.clone(), total.into());
    }
    let mismatch = mismatch(&subject.filters, &subject.variants, &totals);
    let people: f64 = totals.values().map(number).sum();
    let filters = subject.team().test_account_filters.as_array();
    let keeps_only = filters.into_iter().flatten().any(|filter| {
        let operator = filter["operator"].as_str().unwrap_or("exact");
        !operator.starts_with("not_") && !operator.starts_with("is_not")
    });
    let unfiltered = match criteria.without_test_accounts && keeps_only && people < health::FEW {
        true => {
            let all = Criteria {
                without_test_accounts: false,
                ..criteria.clone()
            };
            let rows = subject
                .run(
                    context,
                    &subject.plan(&all, start, None).exposures_by_day()?,
                )
                .await?;
            let rows = rows.results.as_array().into_iter().flatten();
            Some(rows.map(|row| number(&row[2])).sum())
        }
        false => None,
    };
    let seen = health::Seen {
        totals: &totals,
        p_value: mismatch.as_ref().and_then(|m| m["p_value"].as_f64()),
        expected: mismatch.as_ref().map(|m| &m["expected"]),
        first_seen: criteria.first_seen,
        hours: (Utc::now() - start).num_minutes() as f64 / 60.0,
        unfiltered,
    };
    let bias = health::bias_risk(subject, &seen);
    let bias = bias.map(|share| json!({"multiple_variant_percentage": share}));
    let health = health::exposures(subject, &seen);
    Ok(json!({
        "kind": "ExperimentExposureQuery",
        "results": {
            "timeseries": series, "total_exposures": totals, "sample_ratio_mismatch": mismatch,
            "health_findings": health.findings,
        },
        "timeseries": series,
        "total_exposures": totals,
        "date_range": {
            "date_from": from.with_timezone(&timezone).to_rfc3339(),
            "date_to": to.with_timezone(&timezone).to_rfc3339(),
        },
        "sample_ratio_mismatch": mismatch,
        "bias_risk": bias,
        "health_findings": health.findings,
        "health_checks": health.checks,
        "is_cached": answer.is_cached,
        "last_refresh": answer.calculated_at,
        "timezone": subject.target.team.timezone,
    }))
}

/// Compares how many people got each variant with the shares in the flag. A small
/// `p_value` means that something is wrong with the flag or its events.
fn mismatch(
    filters: &Value,
    variants: &[String],
    totals: &serde_json::Map<String, Value>,
) -> Option<Value> {
    let list = filters["multivariate"]["variants"].as_array()?;
    let shares: Vec<(&str, f64)> = list
        .iter()
        .filter_map(|variant| {
            let key = variant["key"].as_str()?;
            let is_used = variants.iter().any(|used| used == key);
            is_used.then(|| (key, number(&variant["rollout_percentage"])))
        })
        .collect();
    let seen = |key: &str| totals.get(key).map_or(0.0, number);
    let people: f64 = shares.iter().map(|(key, _)| seen(key)).sum();
    let whole: f64 = shares.iter().map(|(_, share)| share).sum();
    if people < 100.0 || whole <= 0.0 || shares.len() < 2 {
        return None;
    }
    let mut expected = serde_json::Map::new();
    let mut distance = 0.0;
    for (key, share) in &shares {
        let wanted = share / whole * people;
        if wanted > 0.0 {
            distance += (seen(key) - wanted).powi(2) / wanted;
        } else if seen(key) > 0.0 {
            distance = f64::INFINITY;
        }
        expected.insert((*key).to_owned(), json!(wanted));
    }
    let p_value = match distance.is_finite() {
        true => chi_squared_above(distance, shares.len() as f64 - 1.0),
        false => 0.0,
    };
    Some(json!({"expected": expected, "p_value": p_value}))
}
