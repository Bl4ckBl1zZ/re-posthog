//! How many people an experiment needs, and how long that takes.

use app_core::error::ApiError;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::statistics::{Pair, Statistic, Sums};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Sizing {
    /// A share of people.
    Funnel,
    /// Events of each person.
    MeanCount,
    /// The value of a property for each person.
    MeanSumOrAvg,
    Ratio,
    Retention,
}

/// The control group in the result of a metric.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct Baseline {
    number_of_samples: u64,
    sum: f64,
    #[serde(default)]
    sum_squares: Option<f64>,
    #[serde(default)]
    denominator_sum: Option<f64>,
    #[serde(default)]
    denominator_sum_squares: Option<f64>,
    #[serde(default)]
    numerator_denominator_sum_product: Option<f64>,
    #[serde(default)]
    step_counts: Option<Vec<f64>>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct Plan {
    metric_type: Sizing,
    /// The smallest change that should be found, in percent of the baseline.
    minimum_detectable_effect: f64,
    /// With the control group. Two without it.
    #[serde(default)]
    number_of_variants: Option<u32>,
    /// People who see the experiment each day.
    #[serde(default)]
    exposure_rate_per_day: Option<f64>,
    /// What the metric is now: a share from 0 to 1, or a value of each person.
    #[serde(default)]
    baseline_value: Option<f64>,
    #[serde(default)]
    variance: Option<f64>,
    #[serde(default)]
    baseline_stats: Option<Baseline>,
}

#[derive(Debug, PartialEq, Serialize, ToSchema)]
pub struct Estimate {
    baseline_value: Option<f64>,
    variance: Option<f64>,
    /// People in all variants together.
    recommended_sample_size: Option<u64>,
    recommended_running_time_days: Option<u64>,
}

fn finite(value: f64) -> Option<f64> {
    value.is_finite().then_some(value)
}

impl Baseline {
    fn value(&self, sizing: Sizing) -> Option<f64> {
        let n = self.number_of_samples as f64;
        if n == 0.0 {
            return None;
        }
        finite(match sizing {
            Sizing::MeanCount | Sizing::MeanSumOrAvg => self.sum / n,
            Sizing::Funnel => {
                let last = self.step_counts.as_ref().and_then(|steps| steps.last());
                last.copied().unwrap_or(self.sum) / n
            }
            Sizing::Ratio | Sizing::Retention => {
                self.sum / self.denominator_sum.filter(|sum| *sum != 0.0)?
            }
        })
    }

    /// As the test of the results sees it.
    fn variance(&self, sizing: Sizing) -> Option<f64> {
        let n = self.number_of_samples as f64;
        let sums = |sum: f64, squares: Option<f64>| Sums {
            n,
            sum,
            squares: squares.unwrap_or(0.0),
        };
        let top = sums(self.sum, self.sum_squares);
        let statistic = match sizing {
            Sizing::Funnel => return None,
            Sizing::MeanCount | Sizing::MeanSumOrAvg => Statistic::Mean(top),
            Sizing::Ratio | Sizing::Retention => Statistic::Ratio {
                top,
                bottom: sums(self.denominator_sum?, self.denominator_sum_squares),
                products: self.numerator_denominator_sum_product.unwrap_or(0.0),
            },
        };
        // This checks that the numbers fit together.
        let valid = n >= 2.0 && Pair::new(statistic, statistic).is_ok();
        valid.then(|| statistic.variance()).and_then(finite)
    }
}

/// What is known without the values of people.
fn usual_variance(sizing: Sizing, baseline: f64) -> Option<f64> {
    match sizing {
        Sizing::MeanCount => finite(2.0 * baseline),
        Sizing::MeanSumOrAvg => finite(0.25 * baseline * baseline),
        _ => None,
    }
}

/// For a test with two sides at 95 % that finds the effect in 80 % of all cases.
fn sample_size(
    sizing: Sizing,
    baseline: f64,
    effect: f64,
    variants: u32,
    variance: Option<f64>,
) -> Option<u64> {
    const FACTOR: f64 = 16.0;
    let difference = effect / 100.0 * baseline;
    let variance = match (variance, sizing) {
        (Some(variance), _) => variance,
        (None, Sizing::Funnel) => baseline * (1.0 - baseline),
        (None, _) => usual_variance(sizing, baseline)?,
    };
    let share = 1.0 / f64::from(variants);
    let both = variance / share + variance / share;
    let size = finite(FACTOR * both / 2.0 / (difference * difference))?;
    // Without this, an exact 3200 can become 3201.
    let size = ((size * 1e6).round_ties_even() / 1e6).ceil();
    (size > 0.0 && size < 1e18).then_some(size as u64)
}

pub fn estimate(plan: &Plan) -> Result<Estimate, ApiError> {
    let wrong = |attr: &str, detail: &str| Err(ApiError::invalid(attr, detail));
    let effect = plan.minimum_detectable_effect;
    if effect <= 0.0 {
        return wrong("minimum_detectable_effect", "Must be greater than 0.");
    }
    let variants = plan.number_of_variants.unwrap_or(2);
    if !(2..=100).contains(&variants) {
        return wrong("number_of_variants", "Must be between 2 and 100.");
    }
    if plan.exposure_rate_per_day.is_some_and(|rate| rate < 0.0) {
        return wrong(
            "exposure_rate_per_day",
            "Ensure this value is greater than or equal to 0.",
        );
    }
    let sizing = plan.metric_type;
    let stats = plan.baseline_stats.as_ref();
    if plan.baseline_value.is_none() && stats.is_none() {
        return wrong(
            "baseline_value",
            "Provide either baseline_value or baseline_stats.",
        );
    }
    if matches!(sizing, Sizing::Ratio | Sizing::Retention)
        && (plan.baseline_value.is_none() || plan.variance.is_none())
    {
        let Some(stats) = stats else {
            return wrong(
                "baseline_stats",
                "Ratio and retention metrics require baseline_stats, or both baseline_value and \
                 variance.",
            );
        };
        if stats.denominator_sum.is_none_or(|sum| sum == 0.0) {
            return wrong(
                "baseline_stats",
                "denominator_sum is required to size ratio and retention metrics.",
            );
        }
    }
    let baseline = plan
        .baseline_value
        .or_else(|| stats.and_then(|stats| stats.value(sizing)));
    let variance = plan.variance.or_else(|| {
        let seen = stats.and_then(|stats| stats.variance(sizing));
        seen.or_else(|| usual_variance(sizing, baseline?))
    });
    let size =
        baseline.and_then(|baseline| sample_size(sizing, baseline, effect, variants, variance));
    let days = size.and_then(|size| {
        let rate = plan.exposure_rate_per_day.filter(|rate| *rate > 0.0)?;
        finite((size as f64 / rate).ceil())
    });
    Ok(Estimate {
        baseline_value: baseline,
        variance,
        recommended_sample_size: size,
        recommended_running_time_days: days.map(|days| days as u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn answer(plan: Value) -> Value {
        let plan = serde_json::from_value(plan).unwrap();
        serde_json::to_value(estimate(&plan).unwrap()).unwrap()
    }

    #[test]
    fn as_in_posthog() {
        let funnel = json!({"metric_type": "funnel", "minimum_detectable_effect": 20,
            "baseline_value": 0.1, "exposure_rate_per_day": 1000});
        assert_eq!(
            answer(funnel),
            json!({"baseline_value": 0.1, "variance": null, "recommended_sample_size": 7200,
                "recommended_running_time_days": 8})
        );
        let count = json!({"metric_type": "mean_count", "minimum_detectable_effect": 10,
            "baseline_value": 5, "number_of_variants": 3});
        let count = answer(count);
        assert_eq!(count["variance"], 10.0);
        assert_eq!(count["recommended_sample_size"], 1920);
        assert!(count["recommended_running_time_days"].is_null());
        // What was seen says more than the usual variance.
        let seen = json!({"metric_type": "mean_sum_or_avg", "minimum_detectable_effect": 50,
            "baseline_stats": {"number_of_samples": 5, "sum": 10, "sum_squares": 36}});
        let seen = answer(seen);
        assert_eq!(
            (&seen["baseline_value"], &seen["variance"]),
            (&json!(2.0), &json!(4.0))
        );
        assert_eq!(seen["recommended_sample_size"], 128);
        // Nothing to find for a share that is always reached.
        let all = json!({"metric_type": "funnel", "minimum_detectable_effect": 5,
            "baseline_value": 1});
        assert!(answer(all)["recommended_sample_size"].is_null());
    }

    #[test]
    fn what_is_missing() {
        for plan in [
            json!({"metric_type": "funnel", "minimum_detectable_effect": 0, "baseline_value": 1}),
            json!({"metric_type": "funnel", "minimum_detectable_effect": 5}),
            json!({"metric_type": "ratio", "minimum_detectable_effect": 5, "baseline_value": 1}),
            json!({"metric_type": "retention", "minimum_detectable_effect": 5,
                "baseline_stats": {"number_of_samples": 5, "sum": 1}}),
            json!({"metric_type": "funnel", "minimum_detectable_effect": 5, "baseline_value": 1,
                "number_of_variants": 1}),
        ] {
            let plan: Plan = serde_json::from_value(plan).unwrap();
            assert!(estimate(&plan).is_err());
        }
    }
}
