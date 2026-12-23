//! Repeating dates of subscriptions, a small part of iCalendar's rules with the results of
//! `dateutil.rrule`, which PostHog uses. Unlike there, dates are those of the project's
//! time zone, so a report comes at the same time of the clock in summer and in winter.

use chrono::{DateTime, Datelike, Days, Months, NaiveDate, Utc, Weekday};
use chrono_tz::Tz;

use crate::schedule::at;

pub const FREQUENCIES: [&str; 4] = ["daily", "weekly", "monthly", "yearly"];
pub const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
/// Rules that never fit any day end here.
const LAST_YEAR: i32 = 2200;

pub struct Rule<'a> {
    pub frequency: &'a str,
    pub interval: u32,
    pub start: DateTime<Utc>,
    pub zone: Tz,
    pub until: Option<DateTime<Utc>>,
    pub count: Option<i32>,
    pub weekdays: Option<&'a [String]>,
    /// Which of the days of a month, from its end if negative.
    pub position: Option<i32>,
}

fn weekday(day: Weekday) -> &'static str {
    WEEKDAYS[day.num_days_from_monday() as usize]
}

impl Rule<'_> {
    fn fits(&self, date: NaiveDate) -> bool {
        self.weekdays
            .is_none_or(|days| days.iter().any(|day| day == weekday(date.weekday())))
    }

    /// The dates in the period that is `number` periods after the first, in order. `None`
    /// at the end of the calendar.
    fn period(&self, number: u32) -> Option<Vec<NaiveDate>> {
        let start = self.start.with_timezone(&self.zone).date_naive();
        let step = number.checked_mul(self.interval)?;
        let from = |first: NaiveDate, end: NaiveDate| {
            let days = first.iter_days().take_while(move |date| *date < end);
            days.filter(|date| self.fits(*date)).collect::<Vec<_>>()
        };
        let dates = match self.frequency {
            "daily" => {
                let date = start.checked_add_days(Days::new(step.into()))?;
                from(date, date.succ_opt()?)
            }
            "weekly" => {
                let monday = start - Days::new(start.weekday().num_days_from_monday().into());
                let monday = monday.checked_add_days(Days::new(u64::from(step) * 7))?;
                match self.weekdays {
                    Some(_) => from(monday, monday.checked_add_days(Days::new(7))?),
                    None => vec![start.checked_add_days(Days::new(u64::from(step) * 7))?],
                }
            }
            "monthly" => {
                let first = start.with_day(1)?.checked_add_months(Months::new(step))?;
                match self.weekdays {
                    Some(_) => {
                        let dates = from(first, first.checked_add_months(Months::new(1))?);
                        match self.position {
                            Some(position) if position != 0 => {
                                let index = match position {
                                    1.. => position as usize - 1,
                                    _ => dates.len().wrapping_sub(position.unsigned_abs() as usize),
                                };
                                dates.get(index).copied().into_iter().collect()
                            }
                            _ => dates,
                        }
                    }
                    // Months without that day are left out.
                    None => first.with_day(start.day()).into_iter().collect(),
                }
            }
            _ => {
                let year = start.year().checked_add(i32::try_from(step).ok()?)?;
                match self.weekdays {
                    Some(_) => from(
                        NaiveDate::from_ymd_opt(year, 1, 1)?,
                        NaiveDate::from_ymd_opt(year + 1, 1, 1)?,
                    ),
                    None => start.with_year(year).into_iter().collect(),
                }
            }
        };
        let last = dates.last().map_or(0, Datelike::year);
        (last <= LAST_YEAR).then_some(dates)
    }

    /// The first date after `time`.
    pub fn after(&self, time: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let mut found = 0;
        let time_of_day = self.start.with_timezone(&self.zone).time();
        // Years with leap days, days that fit no weekday: some periods have no date.
        for number in 0..100_000 {
            for date in self.period(number)? {
                let date = at(self.zone, date, time_of_day);
                if date < self.start {
                    continue;
                }
                if self.until.is_some_and(|until| date > until)
                    || self.count.is_some_and(|count| found >= count)
                {
                    return None;
                }
                found += 1;
                if date > time {
                    return Some(date);
                }
            }
        }
        None
    }

    /// For people, such as `sent every 2 weeks on monday and friday`.
    pub fn summary(&self) -> String {
        let unit = match self.frequency {
            "daily" => "day",
            "weekly" => "week",
            "monthly" => "month",
            _ => "year",
        };
        let mut text = match self.interval {
            1 => format!("sent every {unit}"),
            number => format!("sent every {number} {unit}s"),
        };
        if let Some(days) = self.weekdays.filter(|days| (1..7).contains(&days.len())) {
            let position = match (self.frequency, self.position) {
                ("monthly", Some(1)) => "the first ",
                ("monthly", Some(2)) => "the second ",
                ("monthly", Some(3)) => "the third ",
                ("monthly", Some(4)) => "the fourth ",
                ("monthly", Some(-1)) => "the last ",
                _ => "",
            };
            let days = match days {
                [day] => day.clone(),
                [first @ .., last] => format!("{} and {last}", first.join(", ")),
                [] => String::new(),
            };
            text = format!("{text} on {position}{days}");
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    /// The first dates from the start on.
    fn dates(rule: &Rule<'_>, count: usize) -> Vec<String> {
        let mut at = rule.start - chrono::Duration::seconds(1);
        let mut dates = vec![];
        while let Some(next) = rule.after(at).filter(|_| dates.len() < count) {
            dates.push(next.format("%y-%m-%d").to_string());
            at = next;
        }
        dates
    }

    fn rule<'a>(frequency: &'a str, interval: u32, days: Option<&'a [String]>) -> Rule<'a> {
        Rule {
            frequency,
            interval,
            // A Wednesday.
            start: time("2026-12-30T09:30:00Z"),
            zone: Tz::UTC,
            until: None,
            count: None,
            weekdays: days,
            position: None,
        }
    }

    #[test]
    fn dates_repeat() {
        let days = |names: &[&str]| {
            names
                .iter()
                .map(|&name| name.to_owned())
                .collect::<Vec<_>>()
        };
        let work = days(&["monday", "friday"]);
        assert_eq!(
            dates(&rule("daily", 2, None), 3),
            ["26-12-30", "27-01-01", "27-01-03"]
        );
        assert_eq!(
            dates(&rule("daily", 1, Some(&work)), 3),
            ["27-01-01", "27-01-04", "27-01-08"]
        );
        assert_eq!(dates(&rule("weekly", 1, None), 2), ["26-12-30", "27-01-06"]);
        assert_eq!(
            dates(&rule("weekly", 2, Some(&work)), 3),
            ["27-01-01", "27-01-11", "27-01-15"]
        );
        // February has no 30th.
        assert_eq!(
            dates(&rule("monthly", 1, None), 3),
            ["26-12-30", "27-01-30", "27-03-30"]
        );
        let position = Some(1);
        let first = Rule {
            position,
            ..rule("monthly", 1, Some(&work[..1]))
        };
        assert_eq!(dates(&first, 2), ["27-01-04", "27-02-01"]);
        let position = Some(-1);
        let last = Rule {
            position,
            ..rule("monthly", 1, Some(&work))
        };
        assert_eq!(dates(&last, 2), ["27-01-29", "27-02-26"]);
        assert_eq!(dates(&rule("yearly", 1, None), 2), ["26-12-30", "27-12-30"]);
        let start = time("2028-02-29T00:00:00Z");
        let leap = Rule {
            start,
            ..rule("yearly", 1, None)
        };
        assert_eq!(dates(&leap, 2), ["28-02-29", "32-02-29"]);
    }

    #[test]
    fn the_time_of_the_clock_stays_when_summer_time_begins_and_ends() {
        let times = |zone: Tz, start: &str, count: usize| {
            let start = time(start);
            let rule = Rule {
                start,
                zone,
                ..rule("daily", 1, None)
            };
            let mut at = start - chrono::Duration::seconds(1);
            let next = |_| {
                at = rule.after(at)?;
                Some(at.format("%m-%dT%H:%M").to_string())
            };
            (0..count).map_while(next).collect::<Vec<_>>()
        };
        // 9 o'clock in Berlin.
        assert_eq!(
            times(Tz::Europe__Berlin, "2026-03-28T08:00:00Z", 3),
            ["03-28T08:00", "03-29T07:00", "03-30T07:00"]
        );
        assert_eq!(
            times(Tz::Europe__Berlin, "2026-10-24T07:00:00Z", 3),
            ["10-24T07:00", "10-25T08:00", "10-26T08:00"]
        );
        // Half past two is skipped once, and comes twice in October. Each day has one.
        assert_eq!(
            times(Tz::Europe__Berlin, "2026-03-28T01:30:00Z", 3),
            ["03-28T01:30", "03-29T01:30", "03-30T00:30"]
        );
        assert_eq!(
            times(Tz::Europe__Berlin, "2026-10-24T00:30:00Z", 3),
            ["10-24T00:30", "10-25T00:30", "10-26T01:30"]
        );
        // It is Monday in Auckland while it still is Sunday in UTC.
        let monday = ["monday".to_owned()];
        let start = time("2026-12-27T20:00:00Z");
        let rule = Rule {
            start,
            zone: Tz::Pacific__Auckland,
            ..rule("weekly", 1, Some(&monday))
        };
        let next = rule.after(start - chrono::Duration::seconds(1));
        assert_eq!(next, Some(start));
    }

    #[test]
    fn dates_end() {
        let count = Rule {
            count: Some(2),
            ..rule("daily", 1, None)
        };
        assert_eq!(dates(&count, 9).len(), 2);
        let until = Some(time("2027-01-01T09:30:00Z"));
        assert_eq!(
            dates(
                &Rule {
                    until,
                    ..rule("daily", 1, None)
                },
                9
            )
            .len(),
            3
        );
        // Every seventh day is a Wednesday.
        let friday = ["friday".to_owned()];
        assert!(dates(&rule("daily", 7, Some(&friday)), 1).is_empty());
    }

    #[test]
    fn summaries() {
        let days = [
            "monday".to_owned(),
            "tuesday".to_owned(),
            "friday".to_owned(),
        ];
        assert_eq!(rule("daily", 1, None).summary(), "sent every day");
        assert_eq!(
            rule("weekly", 2, Some(&days)).summary(),
            "sent every 2 weeks on monday, tuesday and friday"
        );
        let position = Some(-1);
        let last = Rule {
            position,
            ..rule("monthly", 1, Some(&days[..1]))
        };
        assert_eq!(last.summary(), "sent every month on the last monday");
    }
}
