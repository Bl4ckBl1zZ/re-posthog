//! Dates in property filters: absolute, relative (`-7d`) and epoch seconds.

use chrono::{
    DateTime, Days, LocalResult, Months, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc,
};
use chrono_tz::Tz;
use serde_json::Value;

const FORMATS: [&str; 4] = [
    "%Y-%m-%d %H:%M:%S%.f",
    "%Y-%m-%dT%H:%M:%S%.f",
    "%Y-%m-%d %H:%M",
    "%Y-%m-%dT%H:%M",
];

/// A date in a property. Numbers are epoch seconds.
pub fn from_property(value: &Value, timezone: Tz, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    match value {
        Value::String(text) => match text.parse::<f64>() {
            Ok(seconds) => from_epoch(seconds),
            Err(_) => from_text(text, timezone, now),
        },
        Value::Number(number) => from_epoch(number.as_f64()?),
        _ => None,
    }
}

/// A date in a filter. Text without an offset is in `timezone`.
pub fn from_text(text: &str, timezone: Tz, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if let Some((number, unit)) = relative_parts(text) {
        let now = now.with_timezone(&timezone).naive_local();
        if let Some(date) = subtract(now, number, unit) {
            return to_utc(date, timezone);
        }
        // PostHog tries the other forms for a number it refuses, and none fits.
        return None;
    }
    if let Ok(date) = DateTime::parse_from_rfc3339(text) {
        return Some(date.with_timezone(&Utc));
    }
    if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return to_utc(date.and_hms_opt(0, 0, 0)?, timezone);
    }
    for format in FORMATS {
        if let Ok(date) = NaiveDateTime::parse_from_str(text, format) {
            return to_utc(date, timezone);
        }
    }
    dateparser::parse(text).ok()
}

fn from_epoch(seconds: f64) -> Option<DateTime<Utc>> {
    let nanos = ((seconds % 1.0) * 1e9).round() as u32;
    DateTime::from_timestamp(seconds.floor() as i64, nanos)
}

fn to_utc(date: NaiveDateTime, timezone: Tz) -> Option<DateTime<Utc>> {
    match timezone.from_local_datetime(&date) {
        LocalResult::Single(date) | LocalResult::Ambiguous(date, _) => {
            Some(date.with_timezone(&Utc))
        }
        LocalResult::None => None,
    }
}

/// `-7d` or `7d` as (7, 'd').
fn relative_parts(text: &str) -> Option<(u32, char)> {
    let text = text.strip_prefix('-').unwrap_or(text);
    let unit = text
        .chars()
        .next_back()
        .filter(|unit| "hdwmy".contains(*unit))?;
    let digits = &text[..text.len() - 1];
    let valid = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    // Saturating keeps a number that is too long recognised, and refused.
    valid.then(|| (digits.parse().unwrap_or(u32::MAX), unit))
}

fn subtract(now: NaiveDateTime, number: u32, unit: char) -> Option<NaiveDateTime> {
    if number >= 10_000 {
        return None;
    }
    match unit {
        'h' => now.checked_sub_signed(TimeDelta::hours(number.into())),
        'd' => now.checked_sub_days(Days::new(number.into())),
        'w' => now.checked_sub_days(Days::new(u64::from(number) * 7)),
        'm' => month_by_month(now, number, 1),
        'y' => month_by_month(now, number, 12),
        _ => None,
    }
}

/// Step by step, so that the 31st stays on the 28th after it passed a February.
fn month_by_month(now: NaiveDateTime, steps: u32, months: u32) -> Option<NaiveDateTime> {
    (0..steps).try_fold(now, |date, _| date.checked_sub_months(Months::new(months)))
}

/// Whether PostHog's API accepts this as the value of a date filter.
pub fn is_valid_filter(value: &Value) -> bool {
    match value {
        Value::String(text) => from_text(text, Tz::UTC, Utc::now()).is_some(),
        Value::Number(_) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As in PostHog, the hour that a clock change repeats is the first one, and the one
    /// that it skips is no date.
    #[test]
    fn clock_changes() {
        let read = |text: &str| {
            let date = from_text(text, Tz::Europe__Berlin, Utc::now());
            date.map(|date| date.to_rfc3339())
        };
        let first = "2025-10-26T00:30:00+00:00";
        assert_eq!(read("2025-10-26 02:30:00").as_deref(), Some(first));
        assert_eq!(read("2025-03-30 02:30:00"), None);
    }
}
