//! Time of an event. It is part of the event key, so it must be what PostHog makes of
//! the same request. The same crates read the text for that reason.

use chrono::{DateTime, Datelike as _, TimeDelta, Utc};
use time::OffsetDateTime;
use time::format_description::well_known::Iso8601;

/// `sent_at` of a batch or a recording.
pub fn parse_sent_at(text: &str) -> Option<DateTime<Utc>> {
    let time = OffsetDateTime::parse(text, &Iso8601::DEFAULT).ok()?;
    DateTime::from_timestamp(time.unix_timestamp(), time.nanosecond())
}

/// `sent_at` in a query, in milliseconds. Older SDKs send seconds, which are ignored.
pub fn sent_at_from_millis(millis: i64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(millis).filter(|time| (2021..=9999).contains(&time.year()))
}

/// Replaces times far in the future.
pub fn clamp(time: DateTime<Utc>, now: DateTime<Utc>) -> DateTime<Utc> {
    if (time - now).num_milliseconds() > 23 * 3600 * 1000 {
        now
    } else {
        time
    }
}

pub struct Times<'a> {
    pub timestamp: Option<&'a str>,
    /// Age of the event in milliseconds.
    pub offset: Option<i64>,
    pub sent_at: Option<DateTime<Utc>>,
    pub now: DateTime<Utc>,
}

impl Times<'_> {
    pub fn resolve(&self) -> DateTime<Utc> {
        let parsed = self.timestamp.and_then(parse);
        let mut time = match (parsed, self.sent_at) {
            // Without the difference between the clocks of client and server.
            (Some(time), Some(sent_at)) => {
                let corrected = self.now.checked_add_signed(time - sent_at);
                corrected.unwrap_or(DateTime::UNIX_EPOCH)
            }
            (Some(time), None) => time,
            (None, _) => self.now,
        };
        let age = self.offset.and_then(TimeDelta::try_milliseconds);
        if let Some(offset) = age.and_then(|age| self.now.checked_sub_signed(age)) {
            time = offset;
        }
        let time = clamp(time, self.now);
        if (0..=9999).contains(&time.year()) {
            time
        } else {
            DateTime::UNIX_EPOCH
        }
    }
}

/// Text without a zone is UTC.
fn parse(text: &str) -> Option<DateTime<Utc>> {
    let mut text = std::borrow::Cow::Borrowed(text);
    if has_short_zone(text.as_bytes()) {
        text.to_mut().push_str(":00");
    }
    if let Ok(time) = DateTime::parse_from_rfc3339(&text) {
        return Some(time.to_utc());
    }
    if let Ok(time) = dateparser::parse_with_timezone(&text, &Utc) {
        return Some(time);
    }
    let civil: jiff::civil::DateTime = text.parse().ok()?;
    let time = civil.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp();
    let nanos = u32::try_from(time.subsec_nanosecond()).ok()?;
    DateTime::from_timestamp(time.as_second(), nanos)
}

/// `2025-07-01T12:00:00.123+02`
fn has_short_zone(text: &[u8]) -> bool {
    let digits = |bytes: &[u8]| bytes.iter().all(u8::is_ascii_digit);
    let Some((start, rest)) = text.split_at_checked(19) else {
        return false;
    };
    let date = start.iter().zip(b"0000-00-00T00:00:00");
    let is_date = date.into_iter().all(|(byte, pattern)| match pattern {
        b'0' => byte.is_ascii_digit(),
        _ => byte == pattern,
    });
    let Some((fraction, [b'+' | b'-', zone @ ..])) = rest.split_at_checked(rest.len().max(3) - 3)
    else {
        return false;
    };
    let is_fraction = match fraction {
        [] => true,
        [b'.', number @ ..] => (1..=9).contains(&number.len()) && digits(number),
        _ => false,
    };
    is_date && is_fraction && zone.len() == 2 && digits(zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn resolve(text: &str, sent_at: Option<&str>) -> DateTime<Utc> {
        let now = at("2025-07-01T12:00:00Z");
        let sent_at = sent_at.map(at);
        Times {
            timestamp: Some(text),
            offset: None,
            sent_at,
            now,
        }
        .resolve()
    }

    #[test]
    fn formats() {
        for text in [
            "2025-07-01T10:00:00Z",
            "2025-07-01T12:00:00.000+02",
            "2025-07-01T07:30:00-02:30",
            "2025-07-01T10:00:00",
            "2025-07-01 10:00:00",
            "1751364000",
            "1751364000000",
            "Tue, 1 Jul 2025 12:00:00 +0200",
        ] {
            assert_eq!(resolve(text, None), at("2025-07-01T10:00:00Z"), "{text}");
        }
        for text in ["", "ü", "+02", "tomorrow", "9999999999999999999999"] {
            assert_eq!(resolve(text, None), at("2025-07-01T12:00:00Z"), "{text}");
        }
    }

    #[test]
    fn extreme_values() {
        let offset = |offset| Times {
            timestamp: None,
            offset: Some(offset),
            sent_at: None,
            now: at("2025-07-01T12:00:00Z"),
        };
        for value in [i64::MIN, i64::MAX, -1, 0, 1 << 50] {
            offset(value).resolve();
        }
        assert_eq!(offset(i64::MAX).resolve(), at("2025-07-01T12:00:00Z"));
        let far = resolve("0000-01-01T00:00:00Z", Some("9999-12-31T23:59:59Z"));
        assert_eq!(far, DateTime::UNIX_EPOCH);
        let far = resolve("9999-12-31T23:59:59Z", Some("0000-01-01T00:00:00Z"));
        assert_eq!(far, at("2025-07-01T12:00:00Z"));
    }
}
