//! Dates as filters write them: `2024-01-31`, `-7d`, `mStart`.

use chrono::{
    DateTime, Datelike, Days, Duration, Months, NaiveDate, NaiveDateTime, NaiveTime, Utc,
};
use chrono_tz::Tz;

use crate::hogql::{local_time, parse_time};

/// The moment and the calendar that relative dates count from.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub now: DateTime<Utc>,
    pub timezone: Tz,
    pub week_starts_monday: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precision {
    /// A time that was written out.
    Exact,
    /// Hours, minutes or seconds ago.
    Rolling,
    /// A day: `2024-01-31`, `-7d`, `mStart`.
    Day,
}

/// Limits of a date range. `None` is no limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DateRange {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// `to` is the last moment of a day, and belongs to the range.
    pub to_inclusive: bool,
}

impl Clock {
    fn local(&self, time: DateTime<Utc>) -> NaiveDateTime {
        time.with_timezone(&self.timezone).naive_local()
    }

    /// Reads one date. As in PostHog, relative dates keep the current time of day.
    pub fn parse(&self, text: &str) -> Option<(DateTime<Utc>, Precision)> {
        // Outside of this ClickHouse has no times.
        let is_known = |time: &DateTime<Utc>| (1900..2299).contains(&time.year());
        self.read(text).filter(|(time, _)| is_known(time))
    }

    fn read(&self, text: &str) -> Option<(DateTime<Utc>, Precision)> {
        let text = match text.trim() {
            "today" => "dStart",
            text => text,
        };
        if let Some(date) = day(text) {
            let start = local_time(date.and_time(NaiveTime::MIN), self.timezone)?;
            return Some((start, Precision::Day));
        }
        if let Some(time) = parse_time(text, self.timezone) {
            return Some((time, Precision::Exact));
        }
        let rest = text.strip_prefix('-').unwrap_or(text);
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (number, rest) = rest.split_at(digits);
        let number: u32 = match number {
            "" => 0,
            number => number.parse().ok()?,
        };
        let mut letters = rest.chars();
        let unit = match letters.next()? {
            // Months are `m`, minutes are `M`.
            'M' => 'M',
            other => other.to_ascii_lowercase(),
        };
        let position = letters.as_str();
        if !["", "Start", "End"].contains(&position) || (digits == 0 && position.is_empty()) {
            return None;
        }
        let ago = |unit: fn(i64) -> Option<Duration>| {
            self.now.checked_sub_signed(unit(i64::from(number))?)
        };
        let exact = match unit {
            'h' => ago(Duration::try_hours)?,
            'M' => ago(Duration::try_minutes)?,
            's' => ago(Duration::try_seconds)?,
            _ => {
                let now = self.local(self.now);
                let date = self.days_ago(now.date(), unit, number, position)?;
                let time = local_time(date.and_time(now.time()), self.timezone)?;
                return Some((time, Precision::Day));
            }
        };
        Some((exact, Precision::Rolling))
    }

    fn days_ago(&self, today: NaiveDate, unit: char, number: u32, at: &str) -> Option<NaiveDate> {
        let months = |count: u32| today.checked_sub_months(Months::new(count));
        let last =
            |first: NaiveDate, months| first.checked_add_months(Months::new(months))?.pred_opt();
        match unit {
            'd' => today.checked_sub_days(Days::new(number.into())),
            'w' => {
                let day = today.checked_sub_days(Days::new(u64::from(number) * 7))?;
                let index = match self.week_starts_monday {
                    true => today.weekday().num_days_from_monday(),
                    false => today.weekday().num_days_from_sunday(),
                };
                match at {
                    "Start" => day.checked_sub_days(Days::new(index.into())),
                    "End" => day.checked_add_days(Days::new((6 - index).into())),
                    _ => Some(day),
                }
            }
            'm' | 'q' | 'y' => {
                let (count, first): (u32, fn(NaiveDate) -> Option<NaiveDate>) = match unit {
                    'm' => (1, |date| date.with_day(1)),
                    'q' => (3, |date| {
                        date.with_day(1)?.with_month0(date.month0() / 3 * 3)
                    }),
                    _ => (12, |date| date.with_day(1)?.with_month(1)),
                };
                let day = months(number.checked_mul(count)?)?;
                match at {
                    "Start" => first(day),
                    "End" => last(first(day)?, count),
                    _ => Some(day),
                }
            }
            _ => None,
        }
    }

    pub fn start_of_day(&self, time: DateTime<Utc>) -> Option<DateTime<Utc>> {
        local_time(
            self.local(time).date().and_time(NaiveTime::MIN),
            self.timezone,
        )
    }

    pub fn end_of_day(&self, time: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let next = self.local(time).date().succ_opt()?;
        let next = local_time(next.and_time(NaiveTime::MIN), self.timezone)?;
        next.checked_sub_signed(Duration::microseconds(1))
    }

    /// The range of `date_from` and `date_to`. Days are whole days. Without an end,
    /// it is today, so that events from the future stay out; unless there is no
    /// start either, or it is hours ago. The error is the text that is not a date.
    pub fn range(
        &self,
        from: Option<&str>,
        to: Option<&str>,
        explicit: bool,
    ) -> Result<DateRange, String> {
        let parse = |text: &str| self.parse(text).ok_or_else(|| text.to_owned());
        let from = match from.filter(|text| *text != "all") {
            None => None,
            Some(text) => Some(match parse(text)? {
                (time, Precision::Day) => (self.start_of_day(time), Precision::Day),
                (time, exact) => (Some(time), exact),
            }),
        };
        let to = match to {
            Some(text) => Some(parse(text)?),
            None => match from {
                Some((_, Precision::Rolling)) => None,
                Some(_) => Some((self.now, Precision::Day)),
                None => None,
            },
        };
        let mut range = DateRange {
            from: from.and_then(|(time, _)| time),
            ..DateRange::default()
        };
        match to {
            None => {}
            Some((time, Precision::Day)) if !explicit => {
                range.to = self.end_of_day(time);
                range.to_inclusive = true;
            }
            Some((time, _)) => range.to = Some(time),
        }
        Ok(range)
    }
}

impl Clock {
    /// The range that starts at `text` before this one, such as `-1y`, and is as long.
    pub fn compared_to(&self, range: &DateRange, text: &str, friendly: bool) -> Option<DateRange> {
        let start = range.from?;
        let end = match range.to_inclusive {
            true => range.to?.checked_add_signed(Duration::microseconds(1))?,
            false => range.to.unwrap_or(self.now),
        };
        let text = match (friendly, text.trim()) {
            // The same days of the week.
            (true, "-1m") => "-4w",
            (true, "-1y") => "-52w",
            (_, text) => text,
        };
        let clock = Clock {
            now: start,
            ..*self
        };
        let from = clock.parse(text)?.0;
        let to = self.local(from) + (self.local(end) - self.local(start));
        Some(DateRange {
            from: Some(from),
            to: Some(local_time(to, self.timezone)?),
            to_inclusive: false,
        })
    }

    /// The range of the same length before `range`, which came from the same texts. For
    /// `mStart` and similar, the same part of the month before. `None` without a start.
    pub fn previous(
        &self,
        from: Option<&str>,
        to: Option<&str>,
        explicit: bool,
        range: &DateRange,
    ) -> Option<DateRange> {
        let start = range.from?;
        // Ends are not part of the result.
        let after = |end: DateTime<Utc>| match range.to_inclusive {
            true => end.checked_add_signed(Duration::microseconds(1)),
            false => Some(end),
        };
        let end = after(range.to.unwrap_or(self.now))?;
        let result = |from, to| DateRange {
            from: Some(from),
            to: Some(to),
            to_inclusive: false,
        };
        let text = from?.trim();
        let relative = |text: &str| self.parse(text).map(|(_, precision)| precision);
        let days = relative(text) == Some(Precision::Day) && day(text).is_none();
        if explicit || !days {
            return Some(result(start.checked_sub_signed(end - start)?, start));
        }
        let shift = |time: DateTime<Utc>,
                     move_by: &dyn Fn(NaiveDateTime) -> Option<NaiveDateTime>| {
            local_time(move_by(self.local(time))?, self.timezone)
        };
        let months = match text {
            "mStart" => Some(1),
            "qStart" => Some(3),
            "yStart" => Some(12),
            _ => None,
        };
        let back = |time: NaiveDateTime| match months {
            Some(months) => time.checked_sub_months(Months::new(months)),
            None => time.checked_sub_days(Days::new(7)),
        };
        if to.is_none() && (months.is_some() || text == "wStart") {
            let last = end.checked_sub_signed(Duration::microseconds(1))?;
            let last = shift(last, &back)?.checked_add_signed(Duration::microseconds(1))?;
            return Some(result(shift(start, &back)?, last));
        }
        let length = (self.local(end) - self.local(start)).num_days().max(1);
        // Seven days and today are eight. PostHog compares them with the eight days that
        // begin a week earlier, so that weekdays meet.
        let count = text
            .strip_prefix('-')
            .and_then(|text| text.strip_suffix('d'));
        let weeks = count.and_then(|count| count.parse::<i64>().ok());
        let weeks = weeks.is_some_and(|days| days > 0 && days % 7 == 0);
        let fixed_end = to.is_none_or(|to| day(to.trim()).is_some());
        let step = length - i64::from(weeks && fixed_end);
        let step = Days::new(u64::try_from(step).ok()?);
        let back = |time: NaiveDateTime| time.checked_sub_days(step);
        Some(result(shift(start, &back)?, shift(end, &back)?))
    }
}

/// `2024-01-31`, also without the zeros.
pub(crate) fn day(text: &str) -> Option<NaiveDate> {
    let short = text.len() <= 10 && text.bytes().all(|c| c.is_ascii_digit() || c == b'-');
    let long = text.get(4..5) == Some("-");
    (short && long).then(|| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(timezone: Tz) -> Clock {
        Clock {
            // A Wednesday.
            now: DateTime::UNIX_EPOCH + Duration::seconds(1_715_772_600),
            timezone,
            week_starts_monday: true,
        }
    }

    #[test]
    fn periods_to_compare_with() {
        let clock = clock(Tz::Europe__Berlin);
        let range = clock.range(Some("2024-04-01"), Some("2024-04-02"), false);
        let range = range.unwrap();
        for (text, friendly, expected) in [
            // Winter time ended on 31 March.
            ("-1w", false, "2024-03-24 23:00 2024-03-26 23:00"),
            ("-1m", false, "2024-02-29 23:00 2024-03-02 23:00"),
            ("-1m", true, "2024-03-03 23:00 2024-03-05 23:00"),
            ("-1y", false, "2023-03-31 22:00 2023-04-02 22:00"),
        ] {
            let found = clock.compared_to(&range, text, friendly).unwrap();
            let [from, to] = [found.from, found.to].map(|time| time.unwrap().format("%F %H:%M"));
            assert_eq!(format!("{from} {to}"), expected, "{text}");
        }
        assert_eq!(clock.compared_to(&range, "soon", false), None);
        assert_eq!(clock.compared_to(&DateRange::default(), "-1w", false), None);
    }

    #[test]
    fn previous_periods() {
        // Wednesday, 2024-05-15 11:30.
        let clock = clock(Tz::UTC);
        for (from, to, expected) in [
            (Some("-7d"), None, "2024-05-01 00:00:00 2024-05-09 00:00:00"),
            (Some("-3d"), None, "2024-05-08 00:00:00 2024-05-12 00:00:00"),
            (Some("-2h"), None, "2024-05-15 07:30:00 2024-05-15 09:30:00"),
            (
                Some("wStart"),
                None,
                "2024-05-06 00:00:00 2024-05-09 00:00:00",
            ),
            (
                Some("mStart"),
                None,
                "2024-04-01 00:00:00 2024-04-16 00:00:00",
            ),
            (
                Some("yStart"),
                None,
                "2023-01-01 00:00:00 2023-05-16 00:00:00",
            ),
            (
                Some("2024-05-03"),
                Some("2024-05-04"),
                "2024-05-01 00:00:00 2024-05-03 00:00:00",
            ),
            (
                Some("-1mStart"),
                Some("-1mEnd"),
                "2024-03-02 00:00:00 2024-04-01 00:00:00",
            ),
            (Some("all"), None, "none"),
            (None, Some("2024-05-04"), "none"),
        ] {
            let range = clock.range(from, to, false).unwrap();
            let found = match clock.previous(from, to, false, &range) {
                Some(DateRange {
                    from: Some(from),
                    to: Some(to),
                    to_inclusive: false,
                }) => {
                    format!("{} {}", from.format("%F %T"), to.format("%F %T"))
                }
                other => {
                    assert_eq!(other, None);
                    "none".to_owned()
                }
            };
            assert_eq!(found, expected, "{from:?} {to:?}");
        }
    }

    #[test]
    fn dates() {
        let clock = clock(Tz::UTC);
        assert_eq!(clock.now.to_string(), "2024-05-15 11:30:00 UTC");
        for (text, expected) in [
            ("2024-01-31", "2024-01-31 00:00:00"),
            ("2024-1-3", "2024-01-03 00:00:00"),
            ("2024-01-31T10:00", "2024-01-31 10:00:00"),
            ("2024-01-31T10:00:00+02:00", "2024-01-31 08:00:00"),
            ("-7d", "2024-05-08 11:30:00"),
            ("-0d", "2024-05-15 11:30:00"),
            ("-3m", "2024-02-15 11:30:00"),
            ("-1q", "2024-02-15 11:30:00"),
            ("-1y", "2023-05-15 11:30:00"),
            ("-2h", "2024-05-15 09:30:00"),
            ("-10M", "2024-05-15 11:20:00"),
            ("dStart", "2024-05-15 11:30:00"),
            ("wStart", "2024-05-13 11:30:00"),
            ("-1wEnd", "2024-05-12 11:30:00"),
            ("mStart", "2024-05-01 11:30:00"),
            ("-1mStart", "2024-04-01 11:30:00"),
            ("-1mEnd", "2024-04-30 11:30:00"),
            ("qStart", "2024-04-01 11:30:00"),
            ("yStart", "2024-01-01 11:30:00"),
            ("-1yEnd", "2023-12-31 11:30:00"),
        ] {
            let found = clock.parse(text).map(|(time, _)| time.to_string());
            assert_eq!(found, Some(format!("{expected} UTC")), "{text}");
        }
        for text in [
            "",
            "d",
            "yesterday",
            "-7x",
            "7days",
            "2024-13-01",
            "-99999999999d",
            "-4294967295y",
            "+262000-01-01T00:00:00Z",
            "0000-01-01",
        ] {
            assert_eq!(clock.parse(text), None, "{text}");
        }
    }

    #[test]
    fn ranges() {
        let berlin = clock(Tz::Europe__Berlin);
        let range = |from, to, explicit| {
            let range = berlin
                .range(from, to, explicit)
                .map_err(|text| panic!("{text}"));
            let DateRange {
                from,
                to,
                to_inclusive,
            } = range.unwrap_or_default();
            let text =
                |time: Option<DateTime<Utc>>| time.map(|t| t.format("%m-%d %H:%M:%S").to_string());
            (text(from), text(to), to_inclusive)
        };
        let some = |text: &str| Some(text.to_owned());
        let today = some("05-15 21:59:59");
        assert_eq!(
            range(Some("-7d"), None, false),
            (some("05-07 22:00:00"), today.clone(), true)
        );
        assert_eq!(
            range(Some("mStart"), Some("-1d"), false),
            (some("04-30 22:00:00"), some("05-14 21:59:59"), true)
        );
        assert_eq!(range(Some("all"), None, false), (None, None, false));
        assert_eq!(
            range(Some("-3h"), None, false),
            (some("05-15 08:30:00"), None, false)
        );
        assert_eq!(
            range(None, Some("2024-05-01"), true),
            (None, some("04-30 22:00:00"), false)
        );
        assert_eq!(
            range(None, Some("2024-05-01T08:00:00"), false),
            (None, some("05-01 06:00:00"), false)
        );
        assert_eq!(
            range(Some("2024-05-01T08:00:00"), None, false),
            (some("05-01 06:00:00"), today, true)
        );
        assert_eq!(berlin.range(Some("soon"), None, false), Err("soon".into()));
    }
}
