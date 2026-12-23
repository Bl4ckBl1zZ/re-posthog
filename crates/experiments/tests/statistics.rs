//! The numbers of PostHog's own statistics, made with SciPy, for the same sums.
#![allow(clippy::unwrap_used)]

use app_experiments::statistics::{Before, Pair, Statistic, Sums, bayesian, frequentist};
use serde_json::Value;

fn number(value: &Value, name: &str) -> f64 {
    value[name].as_f64().unwrap()
}

fn sums(group: &Value, sum: &str, squares: &str) -> Sums {
    Sums {
        n: number(group, "n"),
        sum: number(group, sum),
        squares: number(group, squares),
    }
}

fn statistic(kind: &str, group: &Value) -> Statistic {
    match kind {
        "mean" => Statistic::Mean(sums(group, "sum", "sum_squares")),
        "proportion" => Statistic::Proportion {
            n: number(group, "n"),
            sum: number(group, "sum"),
        },
        _ => Statistic::Ratio {
            top: sums(group, "sum", "sum_squares"),
            bottom: sums(group, "den_sum", "den_sum_squares"),
            products: number(group, "products"),
        },
    }
}

#[test]
fn as_in_posthog() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("statistics.json")).unwrap();
    assert!(cases.len() > 500);
    for case in &cases {
        let kind = case["kind"].as_str().unwrap();
        let (test, control) = (&case["treatment"], &case["control"]);
        let (level, relative) = (number(case, "level"), case["difference"] == "RELATIVE");
        let before = |group: &Value| Before {
            values: sums(group, "cov_sum", "cov_sum_squares"),
            products: number(group, "cov_products"),
        };
        let pair = Pair::new(statistic(kind, test), statistic(kind, control));
        let pair = pair.and_then(|pair| match case["cuped"] == true {
            true => pair.adjusted(before(test), before(control)),
            false => Ok(pair),
        });
        let result = pair.and_then(|pair| {
            Ok(match case["method"] == "bayesian" {
                true => {
                    let result = bayesian(&pair, level, relative)?;
                    (result.chance_to_win, result.interval, result.significant)
                }
                false => {
                    let result = frequentist(&pair, level, relative, case["sequential"].as_f64())?;
                    (result.p_value, result.interval, result.significant)
                }
            })
        });
        let expected = &case["result"];
        let Ok((chance, interval, significant)) = result else {
            assert!(expected.is_null(), "{case}");
            continue;
        };
        assert!(!expected.is_null(), "{case}");
        let theirs = expected.get("chance").or(expected.get("p")).unwrap();
        // Theirs is `1 - cdf`, which has no more digits than this.
        let theirs = theirs.as_f64().unwrap();
        assert!((chance - theirs).abs() < 1e-11, "{chance} {case}");
        let width = interval.1 - interval.0;
        for (index, ours) in [interval.0, interval.1].into_iter().enumerate() {
            let theirs = expected["interval"][index].as_f64().unwrap();
            assert!((ours - theirs).abs() < 1e-9 * width, "{ours} {case}");
        }
        assert_eq!(expected["significant"], significant, "{case}");
    }
}
