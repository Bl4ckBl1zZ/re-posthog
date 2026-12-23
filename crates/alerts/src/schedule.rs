//! When an alert is checked next, in PostHog's rules: daily at 1, weekly on Monday at 3
//! and monthly on the first at 4 o'clock of the project, unless it has a time of its own.

use chrono::{DateTime, Datelike, Days, Duration, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde_json::{Value, json};
use uuid::Uuid;

const DAY: u32 = 1440;
const MAX_WINDOWS: usize = 5;
const MIN_WINDOW: u32 = 30;

pub const INTERVALS: [&str; 6] = [
    "real_time",
    "every_15_minutes",
    "hourly",
    "daily",
    "weekly",
    "monthly",
];

pub struct Schedule<'a> {
    pub alert: Uuid,
    pub interval: &'a str,
    pub zone: Tz,
    /// Minute of the day.
    pub start: Option<u32>,
    pub skip_weekend: bool,
    pub quiet: Vec<(u32, u32)>,
}

pub fn zone(name: &str) -> Tz {
    name.parse().unwrap_or(Tz::UTC)
}

/// A time of the clock on the wall. One that the clock skips becomes the hour after, and
/// of one that comes twice it is the first.
pub fn at(zone: Tz, date: NaiveDate, time: NaiveTime) -> DateTime<Utc> {
    let local = date.and_time(time);
    let found = zone.from_local_datetime(&local).earliest();
    let found = found.or_else(|| {
        zone.from_local_datetime(&(local + Duration::hours(1)))
            .earliest()
    });
    found.map_or_else(|| local.and_utc(), |time| time.to_utc())
}

fn time_of(minute: u32) -> NaiveTime {
    NaiveTime::from_num_seconds_from_midnight_opt(minute * 60, 0).unwrap_or_default()
}

impl Schedule<'_> {
    /// Alerts with the same interval do not all run in the same minute.
    fn offset(&self) -> u32 {
        let width = match self.interval {
            "real_time" => 1,
            "every_15_minutes" => 5,
            "hourly" => 10,
            _ => 30,
        };
        (self.alert.as_u128() % width) as u32
    }

    fn is_weekend(&self, time: DateTime<Utc>) -> bool {
        self.skip_weekend
            && time
                .with_timezone(&self.zone)
                .weekday()
                .number_from_monday()
                > 5
    }

    fn is_quiet(&self, time: DateTime<Utc>) -> bool {
        let local = time.with_timezone(&self.zone);
        let minute = local.hour() * 60 + local.minute();
        self.quiet.iter().any(|&(start, end)| {
            if start < end {
                (start..end).contains(&minute)
            } else {
                minute >= start || minute < end
            }
        })
    }

    pub fn is_blocked(&self, time: DateTime<Utc>) -> bool {
        self.is_weekend(time) || self.is_quiet(time)
    }

    /// Always after `now`. `last` is when the check that has just run was due.
    pub fn next(&self, now: DateTime<Utc>, last: DateTime<Utc>) -> DateTime<Utc> {
        let candidate = self.regular(now, last);
        if !self.is_blocked(candidate) {
            return candidate;
        }
        // The first free minute. Quiet times leave some of each day.
        let mut time = candidate;
        for _ in 0..DAY * 4 {
            time += Duration::minutes(1);
            if !self.is_blocked(time) {
                let spread = time + Duration::minutes(i64::from(self.offset()));
                return match self.start.is_some() || self.is_blocked(spread) {
                    true => time,
                    false => spread,
                };
            }
        }
        now + Duration::days(1)
    }

    fn regular(&self, now: DateTime<Utc>, last: DateTime<Utc>) -> DateTime<Utc> {
        let local = now.with_timezone(&self.zone);
        let today = local.date_naive();
        let minutes = match self.interval {
            "real_time" => {
                let mut next = last + Duration::minutes(2);
                if next <= now {
                    next = now + Duration::minutes(2);
                }
                return next;
            }
            "every_15_minutes" => Some(15),
            "hourly" => Some(60),
            _ => None,
        };
        if let Some(minutes) = minutes {
            // Counted from midnight of the project, plus the minute that was chosen.
            let shift = self.start.unwrap_or(self.offset()) % minutes;
            let minute = local.hour() * 60 + local.minute();
            let wait = minutes - (minute + minutes - shift) % minutes;
            let start = now - Duration::seconds(i64::from(now.second()));
            let start = start.with_nanosecond(0).unwrap_or(start);
            return start + Duration::minutes(i64::from(wait));
        }
        let on = |date, hour: u32| {
            let minute = self.start.unwrap_or(hour * 60 + self.offset());
            at(self.zone, date, time_of(minute))
        };
        let later = |days: u32| {
            today
                .checked_add_days(Days::new(u64::from(days)))
                .unwrap_or(today)
        };
        match self.interval {
            "weekly" => {
                let since_monday = local.weekday().num_days_from_monday();
                let this = on(today - Duration::days(i64::from(since_monday)), 3);
                if self.start.is_some() && this > now {
                    return this;
                }
                on(later(7 - since_monday), 3)
            }
            "monthly" => {
                let (year, month) = (today.year(), today.month());
                let first = |year, month| NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(today);
                let this = on(first(year, month), 4);
                if self.start.is_some() && this > now {
                    return this;
                }
                on(first(year + i32::from(month == 12), month % 12 + 1), 4)
            }
            _ => {
                let this = on(today, 1);
                if self.start.is_some() && this > now {
                    return this;
                }
                on(later(1), 1)
            }
        }
    }
}

/// `HH:MM` as the minute of the day.
pub fn minute(text: &str) -> Option<u32> {
    let (hours, minutes) = text.trim().split_once(':')?;
    let number = |text: &str| -> Option<u32> {
        let ok = (1..=2).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
        ok.then(|| text.parse().ok()).flatten()
    };
    let (hours, minutes) = (number(hours)?, number(minutes)?);
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

pub fn clock(minute: u32) -> String {
    format!("{:02}:{:02}", minute / 60 % 24, minute % 60)
}

/// The quiet times of a stored or given `schedule_restriction`.
pub fn windows(value: &Value) -> Result<Vec<(u32, u32)>, String> {
    if value.is_null() || value.as_object().is_some_and(serde_json::Map::is_empty) {
        return Ok(vec![]);
    }
    let list = value.get("blocked_windows").and_then(Value::as_array);
    let list = list.ok_or("It must have a list of blocked_windows.")?;
    if list.len() > MAX_WINDOWS {
        return Err(format!("At most {MAX_WINDOWS} quiet times are allowed."));
    }
    let mut windows = vec![];
    let mut covered = vec![false; DAY as usize];
    for window in list {
        let time = |name| window.get(name).and_then(Value::as_str).and_then(minute);
        let (Some(start), Some(end)) = (time("start"), time("end")) else {
            return Err("Each quiet time needs a start and an end as HH:MM.".into());
        };
        let length = (end + DAY - start) % DAY;
        if length < MIN_WINDOW {
            return Err(format!(
                "A quiet time must have at least {MIN_WINDOW} minutes."
            ));
        }
        for minute in 0..length {
            covered[((start + minute) % DAY) as usize] = true;
        }
        windows.push((start, end));
    }
    if covered.iter().all(|covered| *covered) {
        return Err("Leave at least one time of the day free.".into());
    }
    Ok(windows)
}

/// What is stored for them.
pub fn restriction(windows: &[(u32, u32)]) -> Option<Value> {
    if windows.is_empty() {
        return None;
    }
    let windows = windows
        .iter()
        .map(|&(start, end)| json!({"start": clock(start), "end": clock(end)}));
    Some(json!({"blocked_windows": windows.collect::<Vec<_>>()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    fn schedule(interval: &str) -> Schedule<'_> {
        Schedule {
            alert: Uuid::from_u128(0),
            interval,
            zone: Tz::Europe__Berlin,
            start: None,
            skip_weekend: false,
            quiet: vec![],
        }
    }

    #[test]
    fn regular_times_are_those_of_the_project() {
        // A Wednesday, 13:20:30 in Berlin.
        let now = time("2026-12-23T12:20:30Z");
        for (interval, expected) in [
            ("real_time", "2026-12-23T12:22:30Z"),
            ("every_15_minutes", "2026-12-23T12:30:00Z"),
            ("hourly", "2026-12-23T13:00:00Z"),
            ("daily", "2026-12-24T00:00:00Z"),
            ("weekly", "2026-12-28T02:00:00Z"),
            ("monthly", "2027-01-01T03:00:00Z"),
        ] {
            assert_eq!(
                schedule(interval).next(now, now),
                time(expected),
                "{interval}"
            );
        }
    }

    #[test]
    fn a_chosen_time_can_still_come_today() {
        let now = time("2026-12-23T12:20:30Z");
        let next = |interval, start| {
            let start = minute(start);
            let schedule = Schedule {
                start,
                ..schedule(interval)
            };
            schedule.next(now, now)
        };
        assert_eq!(next("daily", "18:05"), time("2026-12-23T17:05:00Z"));
        assert_eq!(next("daily", "13:20"), time("2026-12-24T12:20:00Z"));
        assert_eq!(next("hourly", "09:40"), time("2026-12-23T12:40:00Z"));
        assert_eq!(next("weekly", "09:00"), time("2026-12-28T08:00:00Z"));
    }

    #[test]
    fn missed_checks_are_not_made_up_for() {
        let now = time("2026-12-23T12:20:00Z");
        let next = schedule("real_time").next(now, time("2026-12-20T00:00:00Z"));
        assert_eq!(next, time("2026-12-23T12:22:00Z"));
    }

    #[test]
    fn quiet_times_and_weekends_are_left_out() {
        let night = json!({"blocked_windows": [{"start": "22:00", "end": "06:30"}]});
        let quiet = windows(&night).unwrap();
        assert_eq!(restriction(&quiet).unwrap(), night);
        let nightly = Schedule {
            quiet,
            ..schedule("hourly")
        };
        let next = nightly.next(time("2026-12-23T20:30:00Z"), time("2026-12-23T20:00:00Z"));
        assert_eq!(next, time("2026-12-24T05:30:00Z"));
        // Friday evening.
        let weekdays = Schedule {
            skip_weekend: true,
            ..schedule("daily")
        };
        let next = weekdays.next(time("2026-12-25T18:00:00Z"), time("2026-12-25T00:00:00Z"));
        assert_eq!(next, time("2026-12-27T23:00:00Z"));
    }

    #[test]
    fn the_hour_that_summer_time_skips_is_no_problem() {
        let schedule = Schedule {
            start: minute("02:30"),
            ..schedule("daily")
        };
        let next = schedule.next(time("2026-03-28T12:00:00Z"), time("2026-03-28T01:30:00Z"));
        assert_eq!(next, time("2026-03-29T01:30:00Z"));
    }

    #[test]
    fn bad_quiet_times() {
        let window = |start: &str, end: &str| json!({"start": start, "end": end});
        for bad in [
            json!([]),
            json!({"other": 1}),
            json!({"blocked_windows": [window("10:00", "10:00")]}),
            json!({"blocked_windows": [window("10:00", "10:10")]}),
            json!({"blocked_windows": [window("25:00", "10:10")]}),
            json!({"blocked_windows": [{"start": "10:00"}]}),
            json!({"blocked_windows": [window("00:00", "12:00"), window("12:00", "00:00")]}),
        ] {
            assert!(windows(&bad).is_err(), "{bad}");
        }
        assert!(windows(&json!({"blocked_windows": []})).unwrap().is_empty());
    }
}
