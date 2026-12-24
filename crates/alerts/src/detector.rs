//! Simple statistics that find unusual values, with PostHog's settings and scores: each
//! value is compared with those of the window before it. The score is how unusual it is
//! among them, from 0 to 1.

use serde_json::Value;

const THRESHOLD: f64 = 0.95;
const WINDOW: usize = 30;
const MIN_WINDOW: u64 = 5;
/// A week of quarters of an hour is 672.
const MAX_WINDOW: u64 = 1000;
const MAX_SMOOTHING: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    ZScore,
    Mad,
    /// Its fences are this many ranges away from the quartiles.
    Iqr(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detector {
    kind: Kind,
    threshold: f64,
    window: usize,
    /// Looks at the change from one value to the next.
    differences: bool,
    /// Averages of so many values are compared, 1 for the values themselves.
    smoothing: usize,
}

impl Detector {
    pub fn read(config: &Value) -> Result<Self, String> {
        let number = |name: &str, default: f64| match config.get(name) {
            None | Some(Value::Null) => Ok(default),
            Some(value) => value.as_f64().ok_or(format!("{name} must be a number.")),
        };
        let kind = match config.get("type").and_then(Value::as_str) {
            Some("zscore") => Kind::ZScore,
            Some("mad") => Kind::Mad,
            Some("iqr") => Kind::Iqr(number("multiplier", 1.5)?),
            _ => return Err("The type must be zscore, mad or iqr.".into()),
        };
        let threshold = number("threshold", THRESHOLD)?;
        if !(0.0..=1.0).contains(&threshold) {
            return Err("threshold must be between 0 and 1.".into());
        }
        if matches!(kind, Kind::Iqr(multiplier) if !(0.0..=100.0).contains(&multiplier)) {
            return Err("multiplier must be between 0 and 100.".into());
        }
        let window = match config.get("window") {
            None | Some(Value::Null) => WINDOW,
            Some(value) => match value.as_u64() {
                Some(window @ MIN_WINDOW..=MAX_WINDOW) => window as usize,
                _ => return Err(format!("window must be {MIN_WINDOW} to {MAX_WINDOW}.")),
            },
        };
        let differences = config.pointer("/preprocessing/diffs_n");
        let differences = differences.and_then(Value::as_f64).unwrap_or(0.0) != 0.0;
        let smoothing = config.pointer("/preprocessing/smooth_n");
        let smoothing = match smoothing.and_then(Value::as_f64).unwrap_or(0.0) {
            count if (0.0..=MAX_SMOOTHING as f64).contains(&count) => (count as usize).max(1),
            _ => return Err(format!("smooth_n must be 0 to {MAX_SMOOTHING}.")),
        };
        Ok(Self {
            kind,
            threshold,
            window,
            differences,
            smoothing,
        })
    }

    /// Values needed to judge the last one.
    pub fn needs(&self) -> usize {
        self.window + self.smoothing + usize::from(self.differences)
    }

    pub fn is_unusual(&self, score: f64) -> bool {
        score > self.threshold
    }

    /// Of the last value. `None` if there are not enough before it.
    pub fn score(&self, values: &[f64]) -> Option<f64> {
        let values = &values[values.len().checked_sub(self.needs())?..];
        // As in PostHog: first smoothed, then the changes of that.
        let smooth: Vec<f64>;
        let values = if self.smoothing > 1 {
            let averages = values.windows(self.smoothing);
            let average = |part: &[f64]| part.iter().sum::<f64>() / part.len() as f64;
            smooth = averages.map(average).collect();
            &smooth
        } else {
            values
        };
        let changes: Vec<f64>;
        let values = if self.differences {
            changes = values.windows(2).map(|pair| pair[1] - pair[0]).collect();
            &changes
        } else {
            values
        };
        let (&last, window) = values.split_last()?;
        Some(match self.kind {
            Kind::ZScore => {
                let (mean, deviation) = spread(window);
                if deviation == 0.0 {
                    return Some(f64::from(last != mean));
                }
                let distance = |value: f64| ((value - mean) / deviation).abs();
                rank(window.iter().copied().map(distance), distance(last))
            }
            Kind::Mad => {
                let middle = quantile(window, 0.5);
                let away: Vec<_> = window.iter().map(|value| (value - middle).abs()).collect();
                let usual = quantile(&away, 0.5);
                if usual == 0.0 {
                    return Some(f64::from(last != middle));
                }
                rank(away.into_iter(), (last - middle).abs())
            }
            Kind::Iqr(multiplier) => {
                let (low, high) = (quantile(window, 0.25), quantile(window, 0.75));
                let range = high - low;
                if range == 0.0 {
                    return Some(f64::from(last < low || last > high));
                }
                // Outside of the fences, and how far.
                let distance = |value: f64| {
                    let fence = multiplier * range;
                    ((low - fence - value).max(value - high - fence) / range).max(0.0)
                };
                let (mean, deviation) =
                    spread(&window.iter().copied().map(distance).collect::<Vec<_>>());
                match distance(last) {
                    far if deviation == 0.0 => f64::from(far > mean),
                    far => error_function((far - mean) / deviation / 2f64.sqrt()).clamp(0.0, 1.0),
                }
            }
        })
    }
}

fn spread(values: &[f64]) -> (f64, f64) {
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let squares = values.iter().map(|value| (value - mean).powi(2));
    (mean, (squares.sum::<f64>() / count).sqrt())
}

/// Where a value stands between the lowest and the highest of the others.
fn rank(others: impl Iterator<Item = f64>, value: f64) -> f64 {
    let (low, high) = others.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), other| {
        (low.min(other), high.max(other))
    });
    if low == high {
        return f64::from(value > high);
    }
    ((value - low) / (high - low)).clamp(0.0, 1.0)
}

fn quantile(values: &[f64], part: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let place = part * (sorted.len().max(1) - 1) as f64;
    let at = |index: usize| sorted.get(index).copied().unwrap_or_default();
    let (low, high) = (at(place.floor() as usize), at(place.ceil() as usize));
    low + (high - low) * place.fract()
}

/// To about seven digits, after Abramowitz and Stegun, 7.1.26.
fn error_function(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let parts = [
        0.254_829_592,
        -0.284_496_736,
        1.421_413_741,
        -1.453_152_027,
        1.061_405_429,
    ];
    let sum = parts.iter().rev().fold(0.0, |sum, part| (sum + part) * t);
    (1.0 - sum * (-x * x).exp()).copysign(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn usual() -> Vec<f64> {
        (0..40).map(|n| 100.0 + f64::from(n * 7 % 11)).collect()
    }

    #[test]
    fn each_kind_finds_a_jump_and_nothing_else() {
        for kind in ["zscore", "mad", "iqr"] {
            for config in [
                json!({"type": kind}),
                json!({"type": kind, "preprocessing": {"diffs_n": 1}}),
            ] {
                let detector = Detector::read(&config).unwrap();
                let mut values = usual();
                values.push(105.0);
                let score = detector.score(&values).unwrap();
                assert!(!detector.is_unusual(score), "{config} {score}");
                values.pop();
                values.push(400.0);
                assert!(
                    detector.is_unusual(detector.score(&values).unwrap()),
                    "{config}"
                );
            }
        }
    }

    #[test]
    fn smoothing_looks_past_a_small_peak() {
        let read = |smooth: u64| {
            let preprocessing = json!({"diffs_n": 1, "smooth_n": smooth});
            Detector::read(&json!({"type": "zscore", "preprocessing": preprocessing})).unwrap()
        };
        let mut values = usual();
        values.push(400.0);
        assert!(read(3).is_unusual(read(3).score(&values).unwrap()));
        // Up and down again by turns, with one step that is a bit larger.
        let mut turns: Vec<f64> = (0..60).map(|n| f64::from(n % 2) * 10.0).collect();
        turns.push(-1.0);
        assert!(read(0).is_unusual(read(0).score(&turns).unwrap()));
        assert_eq!(read(0).needs(), read(1).needs());
    }

    #[test]
    fn flat_and_short_series() {
        for kind in ["zscore", "mad", "iqr"] {
            let detector = Detector::read(&json!({"type": kind})).unwrap();
            assert_eq!(detector.score(&[1.0; 30]), None);
            assert_eq!(detector.score(&[1.0; 31]), Some(0.0));
            let jump = [&[1.0; 30][..], &[2.0]].concat();
            assert_eq!(detector.score(&jump), Some(1.0));
        }
    }

    #[test]
    fn bad_settings() {
        for config in [
            json!({}),
            json!({"type": "llm"}),
            json!({"type": "zscore", "threshold": 2}),
            json!({"type": "zscore", "threshold": "high"}),
            json!({"type": "mad", "window": 2}),
            json!({"type": "iqr", "multiplier": -1}),
            json!({"type": "zscore", "window": 1001}),
            json!({"type": "zscore", "preprocessing": {"smooth_n": 31}}),
        ] {
            assert!(Detector::read(&config).is_err(), "{config}");
        }
        let detector = Detector::read(&json!({"type": "zscore", "window": 90})).unwrap();
        assert_eq!(detector.needs(), 91);
        let both = json!({"type": "zscore", "window": 90,
            "preprocessing": {"diffs_n": 1, "smooth_n": 5}});
        assert_eq!(Detector::read(&both).unwrap().needs(), 96);
    }

    #[test]
    fn known_values() {
        assert!((error_function(1.0) - 0.842_700_79).abs() < 1e-6);
        assert!((error_function(-0.5) + 0.520_499_88).abs() < 1e-6);
        assert_eq!(quantile(&[4.0, 1.0, 3.0, 2.0], 0.5), 2.5);
    }
}
