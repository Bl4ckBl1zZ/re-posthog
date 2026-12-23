//! Spreads responses over time: an even share of the limit for each day.

use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};

use crate::record::Survey;

pub struct Pace {
    start: DateTime<Utc>,
    /// Of one interval.
    days: i64,
    limit: i64,
}

/// What counts at one moment.
#[derive(Debug, PartialEq)]
pub struct Today {
    /// The interval began then, and responses count from there.
    pub since: DateTime<Utc>,
    /// Responses since then that are enough until the end of the day.
    pub enough: i64,
    pub next_day: DateTime<Utc>,
}

/// How many days `count` intervals have. A month has 30, as in PostHog.
pub fn days(kind: &str, count: i32) -> i64 {
    let one = match kind {
        "day" => 1,
        "month" => 30,
        _ => 7,
    };
    i64::from(count) * one
}

impl Pace {
    pub fn of(survey: &Survey) -> Option<Self> {
        let kind = survey.response_sampling_interval_type.as_deref()?;
        Some(Self {
            start: survey.response_sampling_start_date?,
            days: days(kind, survey.response_sampling_interval?),
            limit: survey.response_sampling_limit?.into(),
        })
    }

    /// The share up to the end of a day of the interval, counted from 0. The first days get
    /// what cannot be divided.
    fn enough(&self, day: i64) -> i64 {
        self.limit / self.days * (day + 1) + (self.limit % self.days).min(day + 1)
    }

    /// None before the start.
    pub fn at(&self, now: DateTime<Utc>) -> Option<Today> {
        let day = (now >= self.start).then(|| (now - self.start).num_days())?;
        let in_interval = day % self.days;
        Some(Today {
            since: self.start + Duration::days(day - in_interval),
            enough: self.enough(in_interval),
            next_day: self.start + Duration::days(day + 1),
        })
    }

    /// The plan of the first interval, as PostHog stores it: a text with JSON.
    pub fn daily_limits(&self) -> String {
        let day = |day: i64| -> Value {
            let part = 100.0 * (day + 1) as f64 / self.days as f64;
            json!({
                "date": self.start + Duration::days(day),
                "daily_response_limit": self.enough(day),
                "rollout_percentage": (part * 100.0).round() / 100.0,
            })
        };
        Value::from_iter((0..self.days).map(day)).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shares_of_a_week() {
        let start: DateTime<Utc> = "2026-01-05T09:00:00Z".parse().unwrap();
        let pace = Pace {
            start,
            days: 7,
            limit: 10,
        };
        assert_eq!(pace.at(start - Duration::seconds(1)), None);
        let enough = |hours| pace.at(start + Duration::hours(hours)).unwrap().enough;
        assert_eq!([0, 23, 24, 48, 72, 167].map(enough), [2, 2, 4, 6, 7, 10]);
        // The next week begins again.
        let next = pace.at(start + Duration::days(8)).unwrap();
        assert_eq!(next.since, start + Duration::days(7));
        assert_eq!((next.enough, next.next_day), (4, start + Duration::days(9)));
        let few = Pace { limit: 2, ..pace };
        assert_eq!([0, 1, 2, 6].map(|day| few.enough(day)), [1, 2, 2, 2]);
    }
}
