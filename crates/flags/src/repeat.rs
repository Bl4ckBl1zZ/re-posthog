//! When a scheduled change comes again. The times are those of PostHog, so that a schedule
//! goes on in the same way after a move.

use chrono::{DateTime, Months, TimeDelta, Utc};
use chrono_tz::Tz;
use croner::Cron;
use croner::parser::{CronParser, Seconds, Year};

/// After a long pause. Then the next time is counted from now.
const MAX_MISSED: usize = 1000;
pub const INTERVALS: [&str; 4] = ["daily", "weekly", "monthly", "yearly"];

pub enum Repeat {
    /// One of [`INTERVALS`].
    Every(String),
    Cron(Box<Cron>, Tz),
}

/// Five fields, such as `0 9 * * 1-5`.
pub fn parse(expression: &str) -> Option<Cron> {
    if expression.split_whitespace().count() != 5 {
        return None;
    }
    let parser = CronParser::builder()
        .seconds(Seconds::Disallowed)
        .year(Year::Disallowed)
        .build();
    let cron = parser.parse(expression).ok()?;
    // Such as the 31st of February.
    cron.find_next_occurrence(&Utc::now(), false).ok()?;
    Some(cron)
}

impl Repeat {
    /// `None` if it does not repeat, or not in a way that we know.
    pub fn new(
        interval: Option<String>,
        cron: Option<String>,
        timezone: Option<&str>,
    ) -> Option<Self> {
        if let Some(cron) = cron {
            let timezone = timezone.and_then(|name| name.parse().ok());
            return Some(Self::Cron(
                Box::new(parse(&cron)?),
                timezone.unwrap_or(Tz::UTC),
            ));
        }
        interval
            .filter(|interval| INTERVALS.contains(&interval.as_str()))
            .map(Self::Every)
    }

    fn after(&self, time: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            Self::Cron(cron, timezone) => {
                let next = cron.find_next_occurrence(&time.with_timezone(timezone), false);
                Some(next.ok()?.to_utc())
            }
            Self::Every(interval) => match interval.as_str() {
                "daily" => time.checked_add_signed(TimeDelta::days(1)),
                "weekly" => time.checked_add_signed(TimeDelta::weeks(1)),
                // The 31st becomes the last day of a shorter month.
                "monthly" => time.checked_add_months(Months::new(1)),
                _ => time.checked_add_months(Months::new(12)),
            },
        }
    }

    /// The first time after `now`. Times that were missed are left out.
    pub fn next(&self, last: DateTime<Utc>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let mut next = self.after(last)?;
        for _ in 0..MAX_MISSED {
            if next > now {
                return Some(next);
            }
            next = self.after(next)?;
        }
        self.after(now)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn next(interval: &str, cron: &str, last: &str, now: &str) -> String {
        let text = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
        let repeat = Repeat::new(text(interval), text(cron), Some("Europe/Berlin")).unwrap();
        let next = repeat.next(last.parse().unwrap(), now.parse().unwrap());
        next.unwrap().format("%Y-%m-%dT%H:%M").to_string()
    }

    #[test]
    fn times() {
        let (jan, feb) = ("2026-01-31T08:00:00Z", "2026-02-28T07:00:00Z");
        assert_eq!(next("daily", "", jan, jan), "2026-02-01T08:00");
        assert_eq!(next("weekly", "", jan, jan), "2026-02-07T08:00");
        assert_eq!(next("monthly", "", jan, jan), "2026-02-28T08:00");
        assert_eq!(
            next("yearly", "", "2024-02-29T08:00:00Z", jan),
            "2026-02-28T08:00"
        );
        // What was missed is left out, also after a very long time.
        assert_eq!(next("daily", "", jan, feb), "2026-02-28T08:00");
        assert_eq!(
            next("daily", "", "2020-01-01T08:00:00Z", feb),
            "2026-03-01T07:00"
        );
        // Nine o'clock stays nine o'clock when the clocks change on 29 March.
        let weekdays = "0 9 * * 1-5";
        assert_eq!(
            next("", weekdays, "2026-03-27T08:00:00Z", feb),
            "2026-03-30T07:00"
        );
        // One of the two days is enough.
        assert_eq!(
            next("", "0 0 13 * 5", "2026-02-01T00:00:00Z", jan),
            "2026-02-05T23:00"
        );
        assert_eq!(next("", "*/15 * * * 0", jan, jan), "2026-01-31T23:00");
        assert_eq!(next("", "0 9 * JAN MON", jan, jan), "2027-01-04T08:00");
    }

    #[test]
    fn expressions() {
        for good in ["0 9 * * 1-5", "*/5 * * * *", "0 0 1,15 * 7", " 0  0 L * * "] {
            assert!(parse(good).is_some(), "{good}");
        }
        for bad in [
            "",
            "* * * *",
            "0 0 9 * * 1",
            "60 * * * *",
            "0 0 31 2 *",
            "@daily",
            "a b c d e",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }
}
