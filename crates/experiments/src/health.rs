//! What can keep an experiment from giving results that people can trust. Keys, codes and
//! limits are PostHog's. Some checks read settings, the others the exposures; those come
//! with the query for exposures.

use app_core::context::Context;
use app_core::error::ApiError;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Map, Value, json};
use utoipa::ToSchema;

use crate::metric::{FLAG_CALLED, Metric, with_link};
use crate::query::MULTIPLE;
use crate::record::{State, baseline, variant_keys};
use crate::results::Subject;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Finding {
    pub code: &'static str,
    pub subcode: Option<&'static str>,
    reason: Option<String>,
    /// `critical`, `warning` or `info`.
    severity: &'static str,
    title: String,
    detail: String,
    #[schema(value_type = Object)]
    evidence: Map<String, Value>,
    /// Buttons that help.
    actions: Vec<&'static str>,
    diagnostic_ref: Option<String>,
    /// The check that found it.
    check: &'static str,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Check {
    pub key: &'static str,
    name: &'static str,
    description: &'static str,
    /// `passed`, `finding`, `not_applicable` or `not_checked`.
    pub status: &'static str,
    /// Why it did not look.
    reason: Option<&'static str>,
    /// What it read.
    #[schema(value_type = Object)]
    values: Map<String, Value>,
    #[schema(value_type = Option<Object>)]
    rule: Option<Value>,
    #[schema(value_type = Vec<Object>)]
    rows: Vec<Value>,
    /// The end of the data that it read.
    as_of: DateTime<Utc>,
}

#[derive(Debug, Default, Serialize, ToSchema)]
pub struct Health {
    pub findings: Vec<Finding>,
    pub checks: Vec<Check>,
}

enum Outcome {
    Passed,
    Found(Finding),
    Skipped(&'static str),
}
use Outcome::{Found, Passed, Skipped};

const AFTER_LAUNCH: &str = "Runs after the launch";
const NOT_AFTER_END: &str = "Does not run after the end";

fn finding(
    severity: &'static str,
    code: &'static str,
    subcode: Option<&'static str>,
    title: impl Into<String>,
    detail: impl Into<String>,
    evidence: Value,
    actions: &[&'static str],
) -> Outcome {
    let evidence = match evidence {
        Value::Object(evidence) => evidence,
        _ => Map::new(),
    };
    Found(Finding {
        code,
        subcode,
        reason: None,
        severity,
        title: title.into(),
        detail: detail.into(),
        evidence,
        actions: actions.to_vec(),
        diagnostic_ref: None,
        check: "",
    })
}

impl Health {
    fn add(
        &mut self,
        (key, name, description): (&'static str, &'static str, &'static str),
        values: Value,
        rule: Option<Value>,
        outcome: Outcome,
    ) {
        let (status, reason) = match &outcome {
            Passed => ("passed", None),
            Found(_) => ("finding", None),
            Skipped(reason) => ("not_applicable", Some(*reason)),
        };
        self.checks.push(Check {
            key,
            name,
            description,
            status,
            reason,
            values: match values {
                Value::Object(values) => values,
                _ => Map::new(),
            },
            rule,
            rows: vec![],
            as_of: Utc::now(),
        });
        if let Found(found) = outcome {
            self.findings.push(Finding {
                check: key,
                ..found
            });
        }
    }
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or(0.0)
}

/// The variants with their shares, in percent.
fn split(filters: &Value) -> Vec<(String, f64)> {
    let variants = filters["multivariate"]["variants"].as_array();
    let shares = variants.into_iter().flatten().filter_map(|variant| {
        let share = &variant["rollout_percentage"];
        Some((variant["key"].as_str()?.to_owned(), number(share)))
    });
    shares.collect()
}

/// Conditions that let somebody in. Without a share, all who match.
fn open_conditions(filters: &Value) -> Vec<&Value> {
    let groups = filters["groups"].as_array().into_iter().flatten();
    let is_open = |group: &&Value| group["rollout_percentage"].as_f64() != Some(0.0);
    groups.filter(is_open).collect()
}

/// The variant that everybody gets, if the split gives all to one.
fn shipped(filters: &Value) -> Option<String> {
    let mut served = split(filters).into_iter().filter(|(_, share)| *share > 0.0);
    let (key, share) = served.next()?;
    (served.next().is_none() && share >= 100.0).then_some(key)
}

struct Flag {
    active: bool,
    deleted: bool,
}

fn flag_state(subject: &Subject, flag: &Flag, others_run: bool) -> Outcome {
    let filters = &subject.filters;
    let nobody = open_conditions(filters).is_empty();
    let served = split(filters)
        .iter()
        .filter(|(_, share)| *share > 0.0)
        .count();
    let wrong = |code, subcode, title: &str, detail: &str| {
        let actions = ["open_feature_flag", "end_experiment"];
        finding(
            "warning",
            code,
            Some(subcode),
            title,
            detail,
            json!({}),
            &actions,
        )
    };
    match subject.experiment.state() {
        State::Running if flag.deleted => wrong(
            "flag_off_while_running",
            "running_but_flag_deleted",
            "The experiment runs, but its feature flag is deleted",
            "Nobody new gets a variant. Restore the flag, or end the experiment.",
        ),
        State::Running if !flag.active => wrong(
            "flag_off_while_running",
            "running_but_flag_disabled",
            "The experiment runs, but its feature flag is disabled",
            "Nobody gets a variant. Resume the experiment, or end it.",
        ),
        State::Running if nobody => wrong(
            "flag_off_while_running",
            "running_but_no_rollout",
            "The experiment runs, but its feature flag is for nobody",
            "All conditions of the flag have a share of 0%, so nobody new gets a variant. Raise a share, or end the experiment.",
        ),
        State::Running => match shipped(filters) {
            Some(key) => finding(
                "warning",
                "variant_shipped_while_running",
                Some("running_but_single_variant_shipped"),
                "The experiment runs, but everybody gets the same variant",
                format!(
                    "The flag gives {key} to 100%, so there is nothing to compare. End the experiment, or change the shares of the variants."
                ),
                json!({"variant_key": key}),
                &["open_feature_flag", "end_experiment"],
            ),
            None => Passed,
        },
        _ if flag.deleted || !flag.active || nobody || served < 2 => Passed,
        _ if others_run => Skipped("Another experiment on the same flag decides its state"),
        State::Stopped => wrong(
            "flag_live_after_end",
            "ended_but_multiple_variants_rolled_out",
            "The experiment has ended, but people still get different variants",
            "Ship one variant, or disable the flag.",
        ),
        State::Draft => finding(
            "info",
            "flag_live_before_launch",
            Some("not_started_but_multiple_variants_rolled_out"),
            "The feature flag is enabled before the launch",
            "People get variants already, but do not count before you launch the experiment.",
            json!({}),
            &["open_feature_flag"],
        ),
    }
}

fn forced_variant(subject: &Subject) -> Outcome {
    if subject.experiment.state() == State::Stopped {
        return Skipped(NOT_AFTER_END);
    }
    let known = variant_keys(&subject.filters);
    let open = open_conditions(&subject.filters);
    let forced = open.iter().filter(|group| {
        let variant = group["variant"].as_str();
        variant.is_some_and(|key| known.iter().any(|known| known == key))
    });
    let forced = forced.count();
    if forced == 0 {
        return Passed;
    }
    let (subcode, title) = match forced == open.len() {
        true => (
            "all_conditions_pinned",
            "The conditions of the flag choose the variants, and not chance",
        ),
        false => (
            "some_conditions_pinned",
            "Some conditions of the flag give people a fixed variant",
        ),
    };
    finding(
        "warning",
        "forced_variant_release_condition",
        Some(subcode),
        title,
        "Those people were not divided by chance, so the comparison can be wrong. Remove the variant from the conditions, or leave these people out with the filters for test accounts.",
        json!({"forced_condition_count": forced}),
        &["edit_release_conditions"],
    )
}

fn variants(subject: &Subject) -> Outcome {
    let state = subject.experiment.state();
    let known = variant_keys(&subject.filters);
    if state == State::Stopped {
        return Skipped(NOT_AFTER_END);
    }
    if known.is_empty() && state == State::Draft {
        return Skipped("Runs when the flag has variants");
    }
    if known.is_empty() {
        return finding(
            "warning",
            "flag_variants_mismatch",
            Some("flag_has_no_variants"),
            "The experiment runs, but its feature flag has no variants",
            "Without them nobody can be counted. Add the variants to the flag again.",
            json!({}),
            &["open_feature_flag"],
        );
    }
    let baseline = baseline(&subject.experiment.stats_config, &known);
    if known.contains(&baseline) {
        return Passed;
    }
    finding(
        "warning",
        "flag_variants_mismatch",
        Some("no_control_variant"),
        "The baseline is not a variant of the feature flag",
        format!(
            "The flag has no variant {baseline}, so there is nothing to compare with. Add it to the flag, or choose another baseline in the settings."
        ),
        json!({"baseline_variant_key": baseline}),
        &["open_feature_flag"],
    )
}

/// The checks of the experiment, its flag and its metrics.
pub async fn settings(context: &Context, subject: &Subject) -> Result<Health, ApiError> {
    let experiment = &subject.experiment;
    let state = experiment.state();
    let db = &context.postgres;
    let (active, deleted): (bool, bool) =
        sqlx::query_as("SELECT active, deleted_at IS NOT NULL FROM feature_flags WHERE id = $1")
            .bind(experiment.feature_flag_id)
            .fetch_one(db)
            .await?;
    let flag = Flag { active, deleted };
    let (running, drafts): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE start_date IS NOT NULL AND end_date IS NULL), \
           count(*) FILTER (WHERE start_date IS NULL) FROM experiments \
         WHERE feature_flag_id = $1 AND id <> $2 AND deleted_at IS NULL AND NOT archived",
    )
    .bind(experiment.feature_flag_id)
    .bind(experiment.id)
    .fetch_one(db)
    .await?;
    let shared: Vec<(Value, Value, String)> = sqlx::query_as(
        "SELECT m.query, l.metadata, m.name FROM experiment_saved_metric_links l \
         JOIN experiment_saved_metrics m ON m.id = l.saved_metric_id \
         WHERE l.team_id = $1 AND l.experiment_id = $2 ORDER BY l.id",
    )
    .bind(subject.team().id)
    .bind(experiment.id)
    .fetch_all(db)
    .await?;
    let own = [&experiment.metrics, &experiment.metrics_secondary];
    let own = own.into_iter().filter_map(Value::as_array).flatten();
    let mut metrics: Vec<Value> = own.cloned().collect();
    metrics.extend(shared.iter().map(|(query, metadata, name)| {
        let mut metric = with_link(query, metadata);
        metric["name"] = name.as_str().into();
        metric
    }));
    let mut health = Health::default();
    health.add(
        (
            "flag_state",
            "The flag fits the state of the experiment",
            "A running experiment needs a flag that is enabled and gives out every variant. Before the launch and after the end, people who get variants do not count.",
        ),
        json!({"flag_active": active, "flag_deleted": deleted,
            "flag_rolled_out": !open_conditions(&subject.filters).is_empty(),
            "shipped_variant": shipped(&subject.filters)}),
        None,
        flag_state(subject, &flag, running > 0),
    );

    let is_running = state == State::Running;
    let shared = match (state, running, drafts) {
        (State::Stopped, ..) => Skipped(NOT_AFTER_END),
        (_, 0, 0) | (State::Draft, 0, _) => Passed,
        (_, 0, _) => finding(
            "info",
            "flag_shared",
            Some("running_flag_shared_with_draft"),
            "A draft uses the same feature flag",
            "Changes of its variants, share or holdout change the flag of this experiment too.",
            json!({"other_draft_experiments": drafts}),
            &[],
        ),
        _ => finding(
            "warning",
            "flag_shared",
            Some(match is_running {
                true => "running_flag_shared_with_running",
                false => "draft_flag_shared_with_running",
            }),
            "Another running experiment uses the same feature flag",
            "The same people count in both, and pausing one, shipping a variant or changing the shares changes the flag for both. To test separately, use another flag.",
            json!({"other_running_experiments": running}),
            &[],
        ),
    };
    health.add(
        (
            "flag_shared",
            "No other experiment uses the flag",
            "What changes the flag for one experiment changes it for all that use it.",
        ),
        json!({"other_running_experiment_count": running, "other_draft_experiment_count": drafts}),
        None,
        shared,
    );
    health.add(
        (
            "flag_variants_mismatch",
            "The flag has the variants",
            "The flag needs the variants of the experiment, also the one that the others are compared with.",
        ),
        json!({"baseline_variant": baseline(&experiment.stats_config, &variant_keys(&subject.filters))}),
        None,
        variants(subject),
    );
    health.add(
        (
            "forced_variant_release_condition",
            "Chance decides who gets which variant",
            "Conditions of the flag can give people a fixed variant. Only people who are divided by chance can be compared.",
        ),
        json!({}),
        None,
        forced_variant(subject),
    );

    let no_metric = match (state, metrics.len()) {
        (State::Draft, _) => Skipped(AFTER_LAUNCH),
        (_, 0) => finding(
            "warning",
            "no_metric",
            None,
            "There are no metrics",
            "The experiment has started, but nothing says which variant does better. Add a metric. It also counts what happened before.",
            json!({}),
            &["add_primary_metric", "add_secondary_metric"],
        ),
        _ => Passed,
    };
    health.add(
        (
            "no_metric",
            "There is a metric",
            "Without a metric the variants cannot be compared.",
        ),
        json!({"metric_count": metrics.len()}),
        None,
        no_metric,
    );

    let parsed = metrics
        .iter()
        .filter_map(|metric| Metric::parse(metric).ok());
    let mut events: Vec<String> = parsed
        .flat_map(|metric| {
            let names = metric.events().into_iter().map(str::to_owned);
            names.collect::<Vec<_>>()
        })
        .filter(|name| name != FLAG_CALLED)
        .collect();
    events.sort();
    events.dedup();
    let missing: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM unnest($2::text[]) AS name WHERE NOT EXISTS (\
         SELECT FROM event_definitions d WHERE d.project_id = $1 AND d.name = name.name \
         AND d.last_seen_at IS NOT NULL) ORDER BY name",
    )
    .bind(subject.team().project_id)
    .bind(&events)
    .fetch_all(db)
    .await?;
    let received = match (state, missing.as_slice()) {
        (State::Stopped, _) => Skipped(NOT_AFTER_END),
        _ if events.is_empty() => Skipped("Runs when a metric uses an event"),
        (_, []) => Passed,
        (_, missing) => finding(
            if is_running { "warning" } else { "info" },
            "metric_event_not_ingested",
            None,
            "Metrics use events that never arrived",
            format!(
                "This project has no events named {}. Until they arrive, the metric stays at zero. Check the names, or send them from your code.",
                missing.join(", ")
            ),
            json!({"events": missing.join(", ")}),
            &[],
        ),
    };
    health.add(
        (
            "metric_event_not_ingested",
            "The events of the metrics arrive",
            "A metric whose event never arrives stays at zero.",
        ),
        json!({}),
        None,
        received,
    );

    let failed: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT ON (metric_uuid) metric_uuid, coalesce(error, '') \
         FROM experiment_results WHERE experiment_id = $1 ORDER BY metric_uuid, updated_at DESC",
    )
    .bind(experiment.id)
    .fetch_all(db)
    .await?;
    let failed = metrics.iter().find_map(|metric| {
        let id = metric["uuid"].as_str()?;
        let (_, error) = failed
            .iter()
            .find(|(failed, error)| failed == id && !error.is_empty())?;
        Some((metric["name"].as_str().unwrap_or("A metric"), error))
    });
    let calculated = match failed {
        _ if state == State::Draft => Skipped(AFTER_LAUNCH),
        None => Passed,
        Some((name, error)) => finding(
            "warning",
            "metric_calculation_failed",
            None,
            "A metric cannot be calculated",
            format!("{name}: {error}"),
            json!({"metric_1": name}),
            &[],
        ),
    };
    health.add(
        (
            "metric_calculation_failed",
            "The metrics can be calculated",
            "Reads the last stored day of each metric.",
        ),
        json!({}),
        None,
        calculated,
    );

    let days = experiment
        .start_date
        .map_or(0, |start| (Utc::now() - start).num_days());
    let stale = match state {
        State::Draft => Skipped(AFTER_LAUNCH),
        State::Stopped => Skipped(NOT_AFTER_END),
        State::Running if days < 60 => Passed,
        State::Running => finding(
            "info",
            "stale_experiment",
            None,
            format!("This experiment has been running for {days} days"),
            "Results are stored each day only for the first 60 days. If you have your answer, end the experiment. To watch the people who take part for longer, freeze it, so that nobody new comes in.",
            json!({"days_running": days}),
            &["end_experiment", "freeze_exposure"],
        ),
    };
    health.add(
        (
            "stale_experiment",
            "The experiment is not forgotten",
            "Looks for experiments that run longer than their results are stored each day.",
        ),
        json!({"since_start_days": days}),
        None,
        stale,
    );
    Ok(health)
}

/// What the query for exposures found.
pub struct Seen<'a> {
    /// People by variant.
    pub totals: &'a Map<String, Value>,
    pub p_value: Option<f64>,
    pub expected: Option<&'a Value>,
    pub first_seen: bool,
    pub hours: f64,
    /// Without the filters for test accounts, if that was counted.
    pub unfiltered: Option<f64>,
}

/// With fewer people, somebody could wonder about the filters for test accounts.
pub const FEW: f64 = 1000.0;

/// The share of people in several variants, if leaving them out can change the result.
pub fn bias_risk(subject: &Subject, seen: &Seen<'_>) -> Option<f64> {
    let shares = split(&subject.filters).into_iter();
    let shares = shares.filter(|(key, share)| *share > 0.0 && subject.variants.contains(key));
    let shares: Vec<f64> = shares.map(|(_, share)| share).collect();
    let most = shares.iter().copied().fold(0.0, f64::max);
    let least = shares.iter().copied().fold(100.0, f64::min);
    let (several, share) = seen.several();
    let is_uneven = shares.len() > 1 && most - least > 1.0;
    (!seen.first_seen && is_uneven && several >= 5.0 && share > 0.1).then_some(share)
}

impl Seen<'_> {
    fn people(&self) -> f64 {
        self.totals.values().map(number).sum()
    }

    /// People who saw several variants, and their share in percent.
    fn several(&self) -> (f64, f64) {
        let several = self.totals.get(MULTIPLE).map_or(0.0, number);
        (several, 100.0 * several / self.people().max(1.0))
    }
}

/// The checks of who took part.
pub fn exposures(subject: &Subject, seen: &Seen<'_>) -> Health {
    let mut health = Health::default();
    let people = seen.people();
    let ended = subject.experiment.end_date.is_some();
    let nobody = match seen.hours < 24.0 {
        true => Skipped("Runs 24 hours after the launch"),
        false if people > 0.0 => Passed,
        false => finding(
            "warning",
            "zero_exposures",
            None,
            match ended {
                true => "Nobody took part",
                false => "Nobody takes part yet",
            },
            "People count when your code asks for the flag with an SDK, which sends $feature_flag_called. Reading all flags at once or only a payload sends nothing. Check the key of the flag, and the exposure criteria in the settings.",
            json!({"hours_since_launch": seen.hours as i64}),
            &["edit_exposure_criteria", "show_setup_code"],
        ),
    };
    health.add(
        (
            "zero_exposures",
            "People take part",
            "Looks for experiments that nobody sees a day after the launch.",
        ),
        json!({"exposed_count": people, "since_launch_hours": (seen.hours * 10.0).round() / 10.0}),
        None,
        nobody,
    );

    let off = seen.expected.map(|expected| {
        let expected = expected.as_object().into_iter().flatten();
        let missing = expected.map(|(key, wanted)| {
            (number(wanted) - seen.totals.get(key).map_or(0.0, number)).max(0.0)
        });
        missing.sum::<f64>() / (people - seen.several().0).max(1.0)
    });
    let ratio = match seen.p_value {
        None => Skipped("Runs when 100 people have seen at least two variants of the split"),
        Some(p_value) if p_value >= 0.001 => Passed,
        Some(p_value) => finding(
            // It moves too few people to change much.
            if off.unwrap_or(1.0) < 0.01 {
                "info"
            } else {
                "warning"
            },
            "srm",
            None,
            "The variants do not have the shares that the flag gives them",
            "This happens by chance less than once in 1,000 experiments, so results may be wrong. Usual causes: one variant is slower or breaks and sends no events, the shares changed after the launch, or people get their variant from somewhere else.",
            json!({"p_value": p_value, "share_off_split": off}),
            &["open_feature_flag_history"],
        ),
    };
    health.add(
        (
            "srm",
            "The variants have their shares",
            "Compares how many people saw each variant with the shares in the flag.",
        ),
        json!({"p_value": seen.p_value, "compared_count": people - seen.several().0}),
        Some(
            json!({"value": "p_value", "threshold": 0.001, "warns": "below",
            "test": "chi_squared", "minimum": {"value": "compared_count", "threshold": 100}}),
        ),
        ratio,
    );

    let (several, share) = seen.several();
    let evidence = json!({"multiple_variant_percentage": share, "multiple_variant_count": several});
    let values = json!({"exposed_count": people, "multiple_variant_count": several,
        "multiple_variant_percentage": share,
        "multiple_variant_handling": if seen.first_seen { "first_seen" } else { "exclude" }});
    let many = match seen.first_seen {
        true => Skipped("Runs when people who saw several variants are left out"),
        false if several < 5.0 || share <= 5.0 => Passed,
        false => finding(
            "warning",
            "multiple_variants_share",
            None,
            "Many people saw several variants",
            format!(
                "{share:.1}% are left out because of this. Mostly one person has several ids: before and after signing in, on several devices, or in the browser and on your server. Identify people before you ask for the flag, and use the same id everywhere."
            ),
            evidence.clone(),
            &["use_first_seen_variant"],
        ),
    };
    health.add(
        (
            "multiple_variants_share",
            "People see one variant",
            "People who saw several variants are left out. If they are many, the others may not be typical.",
        ),
        values.clone(),
        Some(json!({"value": "multiple_variant_percentage", "threshold": 5.0, "warns": "above",
            "test": null, "minimum": {"value": "multiple_variant_count", "threshold": 5}})),
        many,
    );
    let bias = match (seen.first_seen, bias_risk(subject, seen)) {
        (true, _) => Skipped("Runs when people who saw several variants are left out"),
        (_, None) => Passed,
        (_, Some(_)) => finding(
            "warning",
            "bias_risk_multiple_excluded",
            None,
            "Leaving out people can favour a variant",
            "The variants have different shares, and people who saw several of them are left out. A small variant loses more of its people that way. Give the variants equal shares, or count people for the variant that they saw first.",
            evidence,
            &["adjust_distribution", "use_first_seen_variant"],
        ),
    };
    health.add(
        (
            "bias_risk_multiple_excluded",
            "Leaving out people is fair",
            "With uneven shares, leaving out people who saw several variants changes the variants differently.",
        ),
        values,
        Some(json!({"value": "multiple_variant_percentage", "threshold": 0.1, "warns": "above",
            "test": null, "minimum": {"value": "multiple_variant_count", "threshold": 5}})),
        bias,
    );

    let filtered = match seen.unfiltered {
        None => Skipped(
            "Runs with few people, when filters for test accounts keep only those they match",
        ),
        Some(all) if all < 100.0 => Skipped("Runs once 100 people take part"),
        Some(all) if people * 10.0 >= all => Passed,
        Some(all) => finding(
            "warning",
            "test_account_filter_removes_exposures",
            None,
            "The filters for test accounts remove most people",
            format!(
                "They keep {people} of {all} people. Each filter is a condition that people must meet to count, so write it to leave out your team, for example with \"does not contain\". Or turn the filters off in the settings of this experiment."
            ),
            json!({"exposed_with_test_account_filter": people, "exposed_without_test_account_filter": all}),
            &["edit_exposure_criteria"],
        ),
    };
    health.add(
        (
            "test_account_filter_removes_exposures",
            "The filters for test accounts are right",
            "Looks for filters that keep only a few people instead of leaving out a few.",
        ),
        json!({"exposed_count": people, "exposed_without_test_account_filter_count": seen.unfiltered}),
        Some(json!({"value": "kept_by_test_account_filter_percentage", "threshold": 10.0,
            "warns": "below", "test": null,
            "minimum": {"value": "exposed_without_test_account_filter_count", "threshold": 100}})),
        filtered,
    );
    health
}
