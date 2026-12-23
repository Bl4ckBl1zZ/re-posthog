//! The date range of an insight and the intervals in it.
//!
//! All rules are in local time of the team, as in PostHog: a day is a day, also if the
//! clock changes in it.

use chrono::{DateTime, Datelike, Days, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime};
use chrono::{Timelike as _, Utc};
use serde::Deserialize;

use crate::dates::{Clock, Precision, day};
use crate::hogql::ast::{CompareOp, Expr};
use crate::hogql::build::*;
use crate::hogql::local_time;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Interval {
    Second,
    Minute,
    Hour,
    #[default]
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

/// `dateRange` of a query.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct DateInput {
    #[serde(rename = "date_from")]
    pub date_from: Option<String>,
    #[serde(rename = "date_to")]
    pub date_to: Option<String>,
    pub explicit_date: Option<bool>,
    pub exclude_incomplete_periods: Option<bool>,
    pub days_of_week: Option<Vec<u32>>,
}

impl DateInput {
    pub fn is_all(&self) -> bool {
        self.date_from.as_deref() == Some("all")
    }

    fn is_explicit(&self) -> bool {
        self.explicit_date == Some(true)
    }

    fn whole_only(&self) -> bool {
        self.exclude_incomplete_periods == Some(true)
    }
}

/// Every hour of ten years.
const MAX_BUCKETS: usize = 100_000;
const MICRO: Duration = Duration::microseconds(1);

impl Interval {
    /// `Day`, as in `toStartOfDay`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Second => "Second",
            Self::Minute => "Minute",
            Self::Hour => "Hour",
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Quarter => "Quarter",
            Self::Year => "Year",
        }
    }

    pub fn start_of(self, time: Expr) -> Expr {
        call(&format!("toStartOf{}", self.name()), [time])
    }

    /// The same moment of a later interval, or of an earlier one.
    pub fn shift(self, time: NaiveDateTime, count: i32) -> NaiveDateTime {
        let months = |count: i32| match u32::try_from(count) {
            Ok(count) => time.checked_add_months(Months::new(count)),
            Err(_) => time.checked_sub_months(Months::new(count.unsigned_abs())),
        };
        let plus = |unit: Duration| time.checked_add_signed(unit * count);
        let moved = match self {
            Self::Second => plus(Duration::seconds(1)),
            Self::Minute => plus(Duration::minutes(1)),
            Self::Hour => plus(Duration::hours(1)),
            Self::Day => plus(Duration::days(1)),
            Self::Week => plus(Duration::weeks(1)),
            Self::Month => months(count),
            Self::Quarter => months(count.saturating_mul(3)),
            Self::Year => months(count.saturating_mul(12)),
        };
        moved.unwrap_or(time)
    }

    pub fn align(self, time: NaiveDateTime, week_starts_monday: bool) -> NaiveDateTime {
        let date = time.date();
        let at = |date: Option<NaiveDate>| date.map(|date| date.and_time(NaiveTime::MIN));
        let hour = |minute, second| date.and_hms_opt(time.hour(), minute, second);
        let start = match self {
            Self::Second => hour(time.minute(), time.second()),
            Self::Minute => hour(time.minute(), 0),
            Self::Hour => hour(0, 0),
            Self::Day => at(Some(date)),
            Self::Week => {
                let index = match week_starts_monday {
                    true => date.weekday().num_days_from_monday(),
                    false => date.weekday().num_days_from_sunday(),
                };
                at(date.checked_sub_days(Days::new(index.into())))
            }
            Self::Month => at(date.with_day(1)),
            Self::Quarter => at(date
                .with_day(1)
                .and_then(|date| date.with_month0(date.month0() / 3 * 3))),
            Self::Year => at(date.with_day(1).and_then(|date| date.with_month(1))),
        };
        start.unwrap_or(time)
    }
}

/// From the first to the last moment, both included.
#[derive(Debug, Clone)]
pub(crate) struct Range {
    pub clock: Clock,
    pub interval: Interval,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    /// Events count from the start of the first day, or of the interval if it is shorter.
    pub is_widened: bool,
    /// Monday is 1. `None` for all.
    pub days_of_week: Option<Vec<u32>>,
    /// Only the first and the last interval count, not what is between them.
    pub only_ends: bool,
}

/// One point on the axis of time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Bucket {
    /// Days or seconds.
    pub key: i64,
    pub start: NaiveDateTime,
}

enum Text {
    /// `2024-01-31`, with or without a time.
    Fixed(NaiveDateTime),
    Hours(NaiveDateTime),
    /// Relative, with the time of day of now.
    Relative(NaiveDateTime),
}

fn local(clock: &Clock, time: DateTime<Utc>) -> NaiveDateTime {
    time.with_timezone(&clock.timezone).naive_local()
}

fn read(clock: &Clock, text: &str) -> Result<Text, String> {
    let (time, precision) = clock
        .parse(text)
        .ok_or_else(|| format!("`{text}` is not a date."))?;
    let time = local(clock, time);
    Ok(match precision {
        Precision::Exact => Text::Fixed(time),
        Precision::Day if day(text.trim()).is_some() => Text::Fixed(time),
        Precision::Rolling if text.to_ascii_lowercase().contains('h') => Text::Hours(time),
        _ => Text::Relative(time),
    })
}

fn start_of_day(time: NaiveDateTime) -> NaiveDateTime {
    time.date().and_time(NaiveTime::MIN)
}

fn end_of_day(time: NaiveDateTime) -> NaiveDateTime {
    start_of_day(time) + Duration::days(1) - MICRO
}

impl Range {
    /// `earliest` is the time of the first event, for `all`.
    pub fn new(
        clock: Clock,
        input: &DateInput,
        interval: Interval,
        earliest: Option<DateTime<Utc>>,
    ) -> Result<Self, String> {
        let now = local(&clock, clock.now);
        let explicit = input.is_explicit();
        let mut is_widened = !explicit;
        let from = match input.date_from.as_deref() {
            Some("all") => earliest.map_or(now - Duration::weeks(1), |time| local(&clock, time)),
            None | Some("") => start_of_day(now) - Duration::days(7),
            Some(text) => {
                let (time, is_hours) = match read(&clock, text)? {
                    Text::Fixed(time) => (time, None),
                    Text::Hours(time) => (time, Some(true)),
                    Text::Relative(time) => (time, Some(false)),
                };
                is_widened &= match is_hours {
                    None => true,
                    Some(is_hours) => {
                        interval > Interval::Day || (interval == Interval::Day && !is_hours)
                    }
                };
                match is_hours {
                    Some(_) if explicit || interval < Interval::Hour => time,
                    Some(true) => Interval::Hour.align(time, false),
                    Some(false) => start_of_day(time),
                    None => time,
                }
            }
        };
        let (to, is_relative) = match input.date_to.as_deref() {
            None | Some("") => (now, true),
            Some(text) => match read(&clock, text)? {
                Text::Fixed(time) => (time, false),
                Text::Hours(time) | Text::Relative(time) => (time, true),
            },
        };
        let to = match interval {
            _ if explicit => to,
            Interval::Hour | Interval::Minute | Interval::Second if !is_relative => to,
            Interval::Hour | Interval::Minute | Interval::Second => {
                interval.shift(interval.align(to, false), 1) - MICRO
            }
            _ => end_of_day(to),
        };
        let mut range = Self {
            clock,
            interval,
            from,
            to,
            is_widened,
            days_of_week: None,
            only_ends: false,
        };
        let mut days = input.days_of_week.clone().unwrap_or_default();
        days.sort_unstable();
        days.dedup();
        if !days.is_empty() && days.len() < 7 {
            range.days_of_week = Some(days);
        }
        if input.whole_only() {
            range.leave_out_partial(now);
        }
        Ok(range)
    }

    /// Without the intervals that are only partly in the range, unless none is left.
    fn leave_out_partial(&mut self, now: NaiveDateTime) {
        let (from, to) = (self.from, self.to);
        let current = self.align(now);
        if to >= current && current - MICRO >= from {
            self.to = current - MICRO;
        }
        let first = self.align(from);
        if first < from {
            let next = self.interval.shift(first, 1);
            if next <= self.to {
                self.from = next;
            }
        }
    }

    pub fn align(&self, time: NaiveDateTime) -> NaiveDateTime {
        self.interval.align(time, self.clock.week_starts_monday)
    }

    /// The range before it, or the one that long ago. `is_whole`: also what is still to
    /// come of the current day or month, for charts.
    pub fn compared(
        &self,
        input: &DateInput,
        compare_to: Option<&str>,
        friendly: bool,
        is_whole: bool,
    ) -> Result<Self, String> {
        let from_text = input.date_from.as_deref().filter(|text| !text.is_empty());
        let has_end = input
            .date_to
            .as_deref()
            .is_some_and(|text| !text.is_empty());
        let explicit = input.is_explicit();
        let relative = |text: &str| match read(&self.clock, text) {
            Ok(Text::Fixed(_)) | Err(_) => None,
            Ok(Text::Hours(_)) => Some(true),
            Ok(Text::Relative(_)) => Some(text.contains('M') || text.ends_with('s')),
        };
        // Up to the end of today, so that the other line does not stop in the middle.
        let mut to = self.to;
        let is_short = self.interval < Interval::Day;
        if is_whole && is_short && !explicit && !has_end && !input.is_all() {
            let is_rolling = from_text.map_or(Some(false), relative);
            if is_rolling == Some(false) {
                to = end_of_day(to);
            }
        }
        let made = |from, to| {
            Ok(Self {
                from,
                to,
                ..self.clone()
            })
        };
        if let Some(text) = compare_to.filter(|text| !text.is_empty()) {
            let now = local_time(self.from, self.clock.timezone).unwrap_or(self.clock.now);
            let clock = Clock { now, ..self.clock };
            let friendly_text = match (friendly, text) {
                (true, "-1m") => "-4w",
                (true, "-1y") => "-52w",
                _ => text,
            };
            let (Text::Fixed(from) | Text::Hours(from) | Text::Relative(from)) =
                read(&clock, friendly_text)?;
            return made(from, from + (to - self.from));
        }
        let unit = match from_text {
            Some("wStart") => Some(Interval::Week),
            Some("mStart") => Some(Interval::Month),
            Some("qStart") => Some(Interval::Quarter),
            Some("yStart") => Some(Interval::Year),
            _ => None,
        };
        if let (Some(unit), false) = (unit, has_end) {
            let end = match is_whole {
                true => self.from - MICRO,
                false => unit.shift(self.to, -1),
            };
            return made(unit.shift(self.from, -1), end);
        }
        let length = to - self.from;
        if input.is_all() {
            let end = self.from - MICRO;
            return made(end - length, end);
        }
        if is_short && self.interval != Interval::Hour {
            return made(self.from - length, self.from);
        }
        // The same time of day as now, so that days are compared with days.
        let mut from = (self.from - length).date().and_time(self.from.time());
        let at = |time: NaiveDateTime, like: NaiveDateTime| time.date().and_time(like.time());
        if self.interval == Interval::Hour {
            let end = from + length;
            let end = end.date().and_hms_micro_opt(
                end.hour(),
                to.minute(),
                to.second(),
                to.and_utc().timestamp_subsec_micros(),
            );
            return made(from, end.unwrap_or(self.from));
        }
        // "Seven days" and today are eight. They are compared with the eight days that
        // begin a week earlier, so that weekdays meet.
        let count = from_text.unwrap_or("-7d").trim().trim_start_matches('-');
        let count = count.strip_suffix('d').and_then(|n| n.parse::<u32>().ok());
        let is_weeks = count.is_some_and(|days| days > 0 && days % 7 == 0);
        let fixed_end = !has_end || input.date_to.as_deref().and_then(relative).is_none();
        if self.interval == Interval::Day && is_weeks && fixed_end && !input.whole_only() {
            from += Duration::days(1);
        }
        made(from, at(from + length, to))
    }

    /// A local time as a moment.
    pub fn moment(&self, time: NaiveDateTime) -> DateTime<Utc> {
        local_time(time, self.clock.timezone).unwrap_or_else(|| time.and_utc())
    }

    pub fn start(&self) -> DateTime<Utc> {
        self.moment(self.from)
    }

    pub fn end(&self) -> DateTime<Utc> {
        self.moment(self.to)
    }

    /// The first moment from which events count.
    pub fn first(&self) -> NaiveDateTime {
        match self.is_widened {
            true if self.interval > Interval::Day => start_of_day(self.from),
            true => self.align(self.from),
            false => self.from,
        }
    }

    /// The conditions on the time of an event.
    pub fn conditions(&self, time: &Expr) -> Vec<Expr> {
        let mut all = vec![
            compare(CompareOp::GtEq, time.clone(), self.moment(self.first())),
            compare(CompareOp::LtEq, time.clone(), self.end()),
        ];
        all.extend(self.gaps(time));
        all
    }

    /// The conditions that leave out parts of the range.
    pub fn gaps(&self, time: &Expr) -> Vec<Expr> {
        let mut all = vec![];
        if let Some(days) = &self.days_of_week {
            let days = days.iter().map(|day| i64::from(*day).into());
            all.push(is_in(call("toDayOfWeek", [time.clone()]), days));
        }
        if self.only_ends {
            let first_end = self.interval.shift(self.align(self.from), 1);
            let last = self.align(self.to);
            all.push(or([
                compare(CompareOp::Lt, time.clone(), self.moment(first_end)),
                compare(CompareOp::GtEq, time.clone(), self.moment(last)),
            ]));
        }
        all
    }

    pub fn buckets(&self) -> Result<Vec<Bucket>, String> {
        let (first, last) = (self.align(self.from), self.align(self.to));
        let mut buckets = vec![];
        let is_day = self.interval >= Interval::Day;
        let (mut time, end) = (self.moment(first), self.moment(last));
        for index in 0.. {
            let start = match is_day {
                true => self.interval.shift(first, index),
                false => local(&self.clock, time),
            };
            if (is_day && start > last) || (!is_day && time > end) {
                break;
            }
            let key = match is_day {
                true => i64::from(start.num_days_from_ce()),
                false => time.timestamp(),
            };
            buckets.push(Bucket { key, start });
            if buckets.len() > MAX_BUCKETS {
                return Err(
                    "There are too many intervals. Choose longer ones or a shorter range.".into(),
                );
            }
            time += match self.interval {
                Interval::Second => Duration::seconds(1),
                Interval::Minute => Duration::minutes(1),
                _ => Duration::hours(1),
            };
        }
        // Longer intervals have some of the wanted days.
        if let (Interval::Day, Some(days)) = (self.interval, &self.days_of_week) {
            buckets.retain(|b| days.contains(&b.start.weekday().number_from_monday()));
        }
        Ok(buckets)
    }

    /// The key of the bucket that a query gives as text.
    pub fn key(&self, text: &str) -> Option<i64> {
        match self.interval >= Interval::Day {
            true => {
                let date = NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok()?;
                Some(date.num_days_from_ce().into())
            }
            false => Some(DateTime::parse_from_rfc3339(text).ok()?.timestamp()),
        }
    }

    /// `2024-01-31`, with the time for short intervals.
    pub fn day(&self, bucket: &Bucket) -> String {
        let format = match self.interval < Interval::Day {
            true => "%Y-%m-%d %H:%M:%S",
            false => "%Y-%m-%d",
        };
        bucket.start.format(format).to_string()
    }

    /// For people, in English as in PostHog.
    pub fn label(&self, bucket: &Bucket) -> String {
        let start = bucket.start;
        let format = match self.interval {
            Interval::Week => {
                let first = start.date().max(self.from.date());
                let last = (start.date() + Duration::days(6)).min(self.to.date());
                let last = last.max(first);
                let text = |date: NaiveDate, format: &str| date.format(format).to_string();
                return if first == last {
                    text(first, "%-d-%b-%Y")
                } else if first.year() != last.year() {
                    format!("{} – {}", text(first, "%-d-%b-%Y"), text(last, "%-d-%b-%Y"))
                } else if first.month() != last.month() {
                    format!("{} – {}", text(first, "%-d-%b"), text(last, "%-d-%b"))
                } else {
                    format!("{}–{}", text(first, "%-d"), text(last, "%-d %b"))
                };
            }
            Interval::Hour | Interval::Minute => "%-d-%b %H:%M",
            Interval::Month => "%b %Y",
            _ => "%-d-%b-%Y",
        };
        start.format(format).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::Tz;
    use serde_json::json;

    /// Wednesday, 2024-05-15 11:30 UTC.
    fn range(tz: Tz, input: serde_json::Value, interval: Interval) -> Range {
        let clock = Clock {
            now: DateTime::UNIX_EPOCH + Duration::seconds(1_715_772_600),
            timezone: tz,
            week_starts_monday: false,
        };
        let input = DateInput::deserialize(input).unwrap_or_default();
        Range::new(clock, &input, interval, None).unwrap_or_else(|e| panic!("{e}"))
    }

    fn text(range: &Range) -> String {
        let (from, to) = (range.from, range.to);
        format!("{} {}", from.format("%F %T"), to.format("%F %T"))
    }

    #[test]
    fn ranges() {
        use Interval::*;
        for (input, interval, expected) in [
            (json!({}), Day, "2024-05-08 00:00:00 2024-05-15 23:59:59"),
            (
                json!({"date_from": "-7d"}),
                Hour,
                "2024-05-08 00:00:00 2024-05-15 11:59:59",
            ),
            (
                json!({"date_from": "-24h"}),
                Hour,
                "2024-05-14 11:00:00 2024-05-15 11:59:59",
            ),
            (
                json!({"date_from": "-1h"}),
                Minute,
                "2024-05-15 10:30:00 2024-05-15 11:30:59",
            ),
            (
                json!({"date_from": "-24h"}),
                Day,
                "2024-05-14 11:00:00 2024-05-15 23:59:59",
            ),
            (
                json!({"date_from": "2024-05-01", "date_to": "2024-05-03"}),
                Day,
                "2024-05-01 00:00:00 2024-05-03 23:59:59",
            ),
            (
                json!({"date_from": "2024-05-01", "date_to": "2024-05-03"}),
                Hour,
                "2024-05-01 00:00:00 2024-05-03 00:00:00",
            ),
            (
                json!({"date_from": "2024-05-01T08:00:00", "date_to": "2024-05-03T09:00:00", "explicitDate": true}),
                Day,
                "2024-05-01 08:00:00 2024-05-03 09:00:00",
            ),
            (
                json!({"date_from": "-7d", "excludeIncompletePeriods": true}),
                Day,
                "2024-05-08 00:00:00 2024-05-14 23:59:59",
            ),
            (
                json!({"date_from": "-30d", "excludeIncompletePeriods": true}),
                Week,
                "2024-04-21 00:00:00 2024-05-11 23:59:59",
            ),
        ] {
            assert_eq!(
                text(&range(Tz::UTC, input.clone(), interval)),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn comparisons() {
        use Interval::*;
        for (input, interval, to, expected) in [
            (
                json!({"date_from": "-7d"}),
                Day,
                None,
                "2024-05-01 00:00:00 2024-05-08 23:59:59",
            ),
            (
                json!({"date_from": "-7d"}),
                Hour,
                None,
                "2024-04-30 00:00:00 2024-05-07 23:59:59",
            ),
            (
                json!({"date_from": "-24h"}),
                Hour,
                None,
                "2024-05-13 11:00:00 2024-05-14 11:59:59",
            ),
            (
                json!({"date_from": "mStart"}),
                Day,
                None,
                "2024-04-01 00:00:00 2024-04-30 23:59:59",
            ),
            (
                json!({"date_from": "-7d"}),
                Day,
                Some("-1y"),
                "2023-05-08 00:00:00 2023-05-15 23:59:59",
            ),
            (
                json!({"date_from": "2024-05-03", "date_to": "2024-05-04"}),
                Day,
                None,
                "2024-05-01 00:00:00 2024-05-02 23:59:59",
            ),
        ] {
            let current = range(Tz::UTC, input.clone(), interval);
            let given = DateInput::deserialize(&input).unwrap_or_default();
            let found = current
                .compared(&given, to, false, true)
                .map(|range| text(&range));
            assert_eq!(found.as_deref(), Ok(expected), "{input}");
        }
    }

    #[test]
    fn axis() {
        // The clock goes from 02:00 to 03:00 on 2024-03-31 in Berlin.
        let day = json!({"date_from": "2024-03-31", "date_to": "2024-03-31T23:59:59"});
        let hours = range(Tz::Europe__Berlin, day, Interval::Hour);
        let days: Vec<_> = hours.buckets().unwrap_or_default();
        let days: Vec<_> = days.iter().map(|bucket| hours.day(bucket)).collect();
        assert_eq!(days.len(), 23);
        assert_eq!(days[1..3], ["2024-03-31 01:00:00", "2024-03-31 03:00:00"]);
        let weeks = json!({"date_from": "2023-12-27", "date_to": "2024-01-10"});
        let weeks = range(Tz::UTC, weeks, Interval::Week);
        let labels: Vec<_> = weeks.buckets().unwrap_or_default();
        let labels: Vec<_> = labels.iter().map(|bucket| weeks.label(bucket)).collect();
        assert_eq!(
            labels,
            ["27–30 Dec", "31-Dec-2023 – 6-Jan-2024", "7–10 Jan"]
        );
    }
}
