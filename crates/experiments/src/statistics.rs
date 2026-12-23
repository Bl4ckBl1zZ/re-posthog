//! Compares two variants, with the numbers of PostHog: a normal posterior without a
//! prior, Welch's t-test, and its sequential form that may be looked at every day.

use crate::distributions::{normal_above, normal_quantile, t_above, t_quantile_above};

/// Smaller means count as zero.
const ZERO: f64 = 1e-10;

/// Why there is no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Unusable(&'static str);

type Result<T> = std::result::Result<T, Unusable>;

/// What is known about the values of one group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sums {
    pub n: f64,
    pub sum: f64,
    pub squares: f64,
}

impl Sums {
    fn check(&self) -> Result<()> {
        if self.n <= 0.0 {
            return Err(Unusable("there are no samples"));
        }
        if self.squares < self.sum * self.sum / self.n {
            return Err(Unusable("the squares do not fit the sum"));
        }
        Ok(())
    }

    fn mean(&self) -> f64 {
        self.sum / self.n
    }

    fn variance(&self) -> f64 {
        match self.n <= 1.0 {
            true => 0.0,
            false => (self.squares - self.sum * self.sum / self.n) / (self.n - 1.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Statistic {
    Mean(Sums),
    /// People, and how many of them did it.
    Proportion {
        n: f64,
        sum: f64,
    },
    Ratio {
        top: Sums,
        bottom: Sums,
        /// Of both values of each person.
        products: f64,
    },
    Quantile(Quantile),
}

/// 0.975 of the normal distribution. It is taken out again, so it does not depend on alpha.
const Z: f64 = 1.959_963_984_540_054;
/// With fewer events, their quantile may vary by nothing at all.
const QUANTILE_FLOOR: f64 = 1e-5;

/// A quantile of the values of all events of a group. People are assigned and not events, so
/// the variance is that of events of the same person together (Deng, Knoblich and Lu 2018).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quantile {
    level: f64,
    value: f64,
    /// Values at both ends of an interval for `reference` events.
    low: f64,
    high: f64,
    reference: f64,
    /// Events of each person that are not above the quantile.
    below: Sums,
    /// All events of each person.
    events: Sums,
    products: f64,
}

/// For how many events intervals are asked for. How many there are is known only later.
fn references() -> impl Iterator<Item = f64> {
    (0..20).map(|power| 100.0 * f64::from(1 << power))
}

impl Quantile {
    /// What to ask for: the quantile itself, then the lower and upper end for each reference.
    pub fn levels(level: f64) -> Vec<f64> {
        let round = |value: f64| (value * 1e10).round_ties_even() / 1e10;
        let ends = references().flat_map(|reference| {
            let error = Z * (level * (1.0 - level) / reference).sqrt();
            [
                round((level - error).max(1e-8)),
                round((level + error).min(1.0 - 1e-8)),
            ]
        });
        std::iter::once(level).chain(ends).collect()
    }

    /// `grid` has the values for [`Self::levels`].
    pub fn new(level: f64, grid: &[f64], below: Sums, events: Sums, products: f64) -> Result<Self> {
        if events.sum <= 0.0 || grid.len() != 41 {
            return Err(Unusable("there are no events"));
        }
        if below.n <= 0.0 || below.sum < 0.0 || below.sum > events.sum {
            return Err(Unusable("the events do not fit the people"));
        }
        let ends = references().zip(grid[1..].as_chunks::<2>().0);
        let ends = ends.map(|(reference, [low, high])| (reference, *low, *high));
        let chosen = ends
            .enumerate()
            .filter(|(index, (reference, ..))| *index == 0 || *reference <= events.sum)
            .filter(|(_, (_, low, high))| high > low)
            .last();
        let Some((_, (reference, low, high))) = chosen else {
            return Err(Unusable("too many events have the same value"));
        };
        let quantile = Self {
            level,
            value: grid[0],
            low,
            high,
            reference,
            below,
            events,
            products,
        };
        quantile.check()?;
        Ok(quantile)
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    fn check(&self) -> Result<()> {
        let n = self.events.sum;
        let odds = self.level / (1.0 - self.level);
        if n <= Z * Z * odds || n <= Z * Z / odds || self.raw_variance() <= 0.0 {
            return Err(Unusable("too few events for this quantile"));
        }
        if self.value == self.low || self.value == self.high {
            return Err(Unusable("too many events have the value of the quantile"));
        }
        if self.events.squares <= 0.0 || n * n / self.events.squares < 50.0 {
            return Err(Unusable("a few people have most of the events"));
        }
        let is_finite = self.value.is_finite() && self.raw_variance().is_finite();
        is_finite
            .then_some(())
            .ok_or(Unusable("the values are not finite"))
    }

    fn raw_variance(&self) -> f64 {
        let (n, people) = (self.events.sum, self.below.n);
        if n <= 1.0 || people <= 1.0 {
            return 0.0;
        }
        let width = (self.high - self.low) / (2.0 * Z);
        let independent = self.reference / n * (n - 1.0) * width * width;
        let (below, all) = (self.below.sum / people, n / people);
        let covariance = covariance(people, self.below.sum, n, self.products);
        let clustered = (self.below.variance() - 2.0 * below * covariance / all
            + below.powi(2) * self.events.variance() / all.powi(2))
            / (people * all.powi(2));
        independent * clustered / (self.level * (1.0 - self.level) / n)
    }

    fn variance(&self) -> f64 {
        let variance = self.raw_variance();
        match self.events.sum >= 100.0 {
            true => variance.max(QUANTILE_FLOOR),
            false => variance,
        }
    }
}

impl Statistic {
    fn check(&self) -> Result<()> {
        match self {
            Self::Mean(sums) => sums.check(),
            Self::Proportion { n, sum } => match *n > 0.0 && *sum >= 0.0 && sum <= n {
                true => Ok(()),
                false => Err(Unusable("more successes than people")),
            },
            Self::Ratio { top, bottom, .. } => {
                top.check()?;
                bottom.check()?;
                match bottom.mean().abs() < ZERO {
                    true => Err(Unusable("the denominator is zero")),
                    false => Ok(()),
                }
            }
            Self::Quantile(quantile) => quantile.check(),
        }
    }

    fn n(&self) -> f64 {
        match self {
            Self::Mean(sums) | Self::Ratio { top: sums, .. } => sums.n,
            Self::Proportion { n, .. } => *n,
            Self::Quantile(quantile) => quantile.events.sum,
        }
    }

    /// Those who got a variant by chance.
    fn people(&self) -> f64 {
        match self {
            Self::Quantile(quantile) => quantile.below.n,
            _ => self.n(),
        }
    }

    pub fn mean(&self) -> f64 {
        match self {
            Self::Mean(sums) => sums.mean(),
            Self::Proportion { n, sum } => sum / n,
            Self::Ratio { top, bottom, .. } => top.sum / bottom.sum,
            Self::Quantile(quantile) => quantile.value,
        }
    }

    /// Of the value of one person, or of one event for quantiles.
    pub fn variance(&self) -> f64 {
        match self {
            Self::Mean(sums) => sums.variance(),
            Self::Quantile(quantile) => quantile.variance(),
            Self::Proportion { .. } => self.mean() * (1.0 - self.mean()),
            Self::Ratio {
                top,
                bottom,
                products,
            } => {
                let covariance = covariance(top.n, top.sum, bottom.sum, *products);
                variance_of_ratio(
                    (top.mean(), top.variance()),
                    (bottom.mean(), bottom.variance()),
                    covariance,
                )
            }
        }
    }

    fn sum(&self) -> f64 {
        match self {
            Self::Mean(sums) | Self::Ratio { top: sums, .. } => sums.sum,
            Self::Proportion { sum, .. } => *sum,
            Self::Quantile(quantile) => quantile.below.sum,
        }
    }
}

fn covariance(n: f64, a: f64, b: f64, products: f64) -> f64 {
    match n <= 1.0 {
        true => 0.0,
        false => (products - a * b / n) / (n - 1.0),
    }
}

/// By the delta method, from mean and variance of both.
fn variance_of_ratio(top: (f64, f64), bottom: (f64, f64), covariance: f64) -> f64 {
    let (mean, below) = (top.0, bottom.0);
    top.1 / below.powi(2) + mean.powi(2) * bottom.1 / below.powi(4)
        - 2.0 * mean * covariance / below.powi(3)
}

/// The values of the same people before they saw the experiment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Before {
    pub values: Sums,
    /// Of the value before and the value after.
    pub products: f64,
}

/// What a relative difference is relative to.
#[derive(Debug, Clone, Copy)]
struct Baseline {
    mean: f64,
    variance: f64,
    /// With the difference, which has the control group in it too.
    covariance: f64,
}

/// Two variants, ready to be compared.
#[derive(Debug, Clone, Copy)]
pub struct Pair {
    test: Statistic,
    control: Statistic,
    baseline: Option<Baseline>,
}

impl Pair {
    pub fn new(test: Statistic, control: Statistic) -> Result<Self> {
        test.check()?;
        control.check()?;
        Ok(Self {
            test,
            control,
            baseline: None,
        })
    }

    /// Takes out what the values before the experiment explain (CUPED).
    pub fn adjusted(self, test: Before, control: Before) -> Result<Self> {
        const LEAST: f64 = 1e-10;
        test.values.check()?;
        control.values.check()?;
        let groups = [(self.test, test), (self.control, control)];
        let total = |of: fn(&(Statistic, Before)) -> f64| of(&groups[0]) + of(&groups[1]);
        let n = total(|(after, _)| after.n());
        let before = total(|(_, before)| before.values.sum);
        let squares = total(|(_, before)| before.values.squares);
        let variance = (squares - before.powi(2) / n) / (n - 1.0);
        if variance < LEAST {
            return Ok(self);
        }
        let products = total(|(_, before)| before.products);
        let after = total(|(after, _)| after.sum());
        let theta = covariance(n, after, before, products) / variance;
        if theta == 0.0 {
            return Ok(self);
        }
        let shared = |(after, before): (Statistic, Before)| {
            covariance(after.n(), after.sum(), before.values.sum, before.products)
        };
        let adjust = |(after, before): (Statistic, Before)| {
            let n = after.n();
            let mean = after.mean() - theta * before.values.mean();
            let variance = after.variance() + theta.powi(2) * before.values.variance()
                - 2.0 * theta * shared((after, before));
            let sum = mean * n;
            let squares = variance.max(LEAST) * (n - 1.0) + sum.powi(2) / n;
            Statistic::Mean(Sums { n, sum, squares })
        };
        let raw = self.control;
        let explained = theta * shared(groups[1]);
        Ok(Self {
            test: adjust(groups[0]),
            control: adjust(groups[1]),
            baseline: Some(Baseline {
                mean: raw.mean(),
                variance: raw.variance() / raw.n(),
                covariance: -(raw.variance() - explained) / raw.n(),
            }),
        })
    }

    fn error(statistic: &Statistic) -> f64 {
        statistic.variance() / statistic.n()
    }

    /// The difference and its variance.
    fn difference(&self, relative: bool) -> Result<(f64, f64)> {
        let (test, control) = (self.test.mean(), self.control.mean());
        let (test_error, control_error) = (Self::error(&self.test), Self::error(&self.control));
        if !relative {
            return Ok((test - control, test_error + control_error));
        }
        let baseline = self.baseline.unwrap_or(Baseline {
            mean: control,
            variance: control_error,
            covariance: -control_error,
        });
        if baseline.mean.abs() < ZERO {
            return Err(Unusable("the baseline is zero"));
        }
        let shift = baseline.variance + control_error + 2.0 * baseline.covariance;
        let variance = variance_of_ratio(
            (test + (baseline.mean - control), test_error + shift),
            (baseline.mean, baseline.variance),
            baseline.variance + baseline.covariance,
        );
        Ok(((test - control) / baseline.mean.abs(), variance))
    }

    fn sizes(&self) -> f64 {
        self.test.people() + self.control.people()
    }
}

fn usable(variance: f64) -> Result<f64> {
    match variance > 0.0 && variance.is_finite() {
        true => Ok(variance),
        false => Err(Unusable("the values do not vary")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bayesian {
    /// How likely the variant is above the control group.
    pub chance_to_win: f64,
    pub interval: (f64, f64),
    pub significant: bool,
}

pub fn bayesian(pair: &Pair, level: f64, relative: bool) -> Result<Bayesian> {
    if !(level > 0.0 && level < 1.0) {
        return Err(Unusable("the level must be between 0 and 1"));
    }
    for statistic in [&pair.test, &pair.control] {
        match statistic {
            Statistic::Proportion { n, sum } => {
                if *sum < 5.0 || n - sum < 5.0 {
                    return Err(Unusable("too few people for a normal distribution"));
                }
            }
            Statistic::Mean(sums) => {
                if sums.sum.abs() > 1e15 || sums.squares > 1e30 {
                    return Err(Unusable("the values are too large"));
                }
            }
            Statistic::Ratio { .. } | Statistic::Quantile(_) => {}
        }
        let is_valid = statistic.mean().is_finite() && statistic.variance() >= 0.0;
        if !is_valid || !statistic.variance().is_finite() {
            return Err(Unusable("the values are not finite"));
        }
    }
    let (effect, variance) = pair.difference(relative)?;
    let deviation = usable(variance)?.sqrt();
    let chance_to_win = normal_above(-effect / deviation);
    let margin = -normal_quantile((1.0 - level) / 2.0) * deviation;
    Ok(Bayesian {
        chance_to_win,
        interval: (effect - margin, effect + margin),
        significant: chance_to_win > level || chance_to_win < 1.0 - level,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frequentist {
    pub p_value: f64,
    pub interval: (f64, f64),
    pub significant: bool,
}

/// `sequential` is the number of people for which that test is tuned.
pub fn frequentist(
    pair: &Pair,
    alpha: f64,
    relative: bool,
    sequential: Option<f64>,
) -> Result<Frequentist> {
    if !(alpha > 0.0 && alpha < 1.0) {
        return Err(Unusable("alpha must be between 0 and 1"));
    }
    if pair.test.n() < 5.0 || pair.control.n() < 5.0 {
        return Err(Unusable("too few samples"));
    }
    let (effect, variance) = pair.difference(relative)?;
    let variance = usable(variance)?;
    let (p_value, margin) = match sequential {
        None => {
            let (a, b) = (Pair::error(&pair.test), Pair::error(&pair.control));
            let parts = a.powi(2) / (pair.test.n() - 1.0) + b.powi(2) / (pair.control.n() - 1.0);
            let freedom = (a + b).powi(2) / parts;
            let t = (effect / variance.sqrt()).abs();
            let p_value = 2.0 * t_above(t, freedom);
            let margin = t_quantile_above(alpha / 2.0, freedom) * variance.sqrt();
            (p_value, margin)
        }
        Some(tuning) => {
            if tuning <= 0.0 {
                return Err(Unusable("the tuning must be positive"));
            }
            // Waudby-Smith and others, "Time-uniform central limit theory".
            let n = pair.sizes();
            let log = -2.0 * alpha.ln();
            let rho2 = (log + (log + 1.0).ln()) / tuning;
            let spread = n * rho2 + 1.0;
            let evidence = rho2 * (effect.powi(2) * n / variance) / (2.0 * spread);
            let p_value = (-(evidence - 0.5 * spread.ln())).exp().min(1.0);
            let width = 2.0 * spread * (spread.sqrt() / alpha).ln() / (n * n * rho2);
            (p_value, (variance * n).sqrt() * width.sqrt())
        }
    };
    Ok(Frequentist {
        p_value,
        interval: (effect - margin, effect + margin),
        significant: p_value < alpha,
    })
}
