//! Intervals as numbers, for insights that ask how far apart two events are.

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use serde::Deserialize;
use serde_json::Value;

use super::range::{Bucket, DateInput, Interval, Range};
use crate::filters::wrong;
use crate::hogql::Error;
use crate::hogql::ast::{CompareOp, Expr};
use crate::hogql::build::*;

/// What these insights have in common.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Common {
    date_range: Option<DateInput>,
    interval: Option<Interval>,
    pub properties: Value,
    pub filter_test_accounts: Option<bool>,
    #[serde(rename = "aggregation_group_type_index")]
    group: Option<u8>,
}

impl Common {
    pub fn dates(&self) -> DateInput {
        self.date_range.clone().unwrap_or_default()
    }

    pub fn interval(&self) -> Interval {
        self.interval.unwrap_or_default()
    }

    pub fn group(&self) -> Result<Option<u8>, Error> {
        check_group(self.group)
    }

    /// Whom the insight counts: persons, or groups of one type.
    pub fn actor(&self) -> Result<Expr, Error> {
        Ok(match self.group()? {
            Some(group) => group_key(group),
            None => field(["person_id"]),
        })
    }
}

pub(super) fn check_group(group: Option<u8>) -> Result<Option<u8>, Error> {
    match group {
        Some(5..) => Err(wrong("Group types have the numbers 0 to 4.")),
        group => Ok(group),
    }
}

pub(super) fn group_key(group: u8) -> Expr {
    field([format!("$group_{group}")])
}

/// Events without a group of the type do not count.
pub(super) fn has_group(group: Option<u8>) -> Option<Expr> {
    group.map(|group| compare(CompareOp::NotEq, group_key(group), ""))
}

/// The operators that compare counts.
pub(super) fn count_operator(name: Option<&str>) -> Result<CompareOp, Error> {
    Ok(match name {
        Some("gte") => CompareOp::GtEq,
        Some("lte") => CompareOp::LtEq,
        Some("gt") => CompareOp::Gt,
        Some("lt") => CompareOp::Lt,
        None | Some("eq" | "exact") => CompareOp::Eq,
        Some(other) => return Err(wrong(format!("There is no operator `{other}` for counts."))),
    })
}

/// So many places fit into the bits of a number.
pub(super) const MAX_BITS: usize = 63;

/// The places in which an actor was, as bits of one number. Much faster than a list, and
/// 500,000 actors need a few MB. Places must be from 0 to below [`MAX_BITS`].
pub(super) fn bits(place: Expr, condition: Option<Expr>) -> Result<Expr, Error> {
    // A shift to the right of the highest bit, since a small number has too few bits to
    // shift it to the left.
    let bit = expr_template(
        "bitShiftRight(4611686018427387904, 62 - {place})",
        &[("place", place)],
    )?;
    Ok(match condition {
        Some(condition) => call("groupBitOrIf", [bit, condition]),
        None => call("groupBitOr", [bit]),
    })
}

/// The sorted list of the places in [`bits`], of which there are `count` at most.
pub(super) fn listed(bits: Expr, count: usize) -> Result<Expr, Error> {
    let count = Expr::from(count as i64);
    expr_template(
        "arrayFilter(i -> bitTest({bits}, i) = 1, range(0, {count}))",
        &[("bits", bits), ("count", count)],
    )
}

/// Whole numbers from ClickHouse.
pub(super) fn int(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

/// Intervals below a day have a fixed length.
fn seconds(interval: Interval) -> Option<i64> {
    match interval {
        Interval::Second => Some(1),
        Interval::Minute => Some(60),
        Interval::Hour => Some(3600),
        _ => None,
    }
}

impl Range {
    /// `day`, as in `dateDiff`.
    pub fn unit(&self) -> String {
        self.interval.name().to_lowercase()
    }

    /// The moment `count` intervals after `start`.
    pub fn moved(&self, start: NaiveDateTime, count: i32) -> DateTime<Utc> {
        match seconds(self.interval) {
            // Not through the local time, which an hour can have twice.
            Some(seconds) => self.moment(start) + Duration::seconds(seconds * i64::from(count)),
            None => self.moment(self.interval.shift(start, count)),
        }
    }

    pub fn started(&self, bucket: &Bucket) -> DateTime<Utc> {
        match seconds(self.interval) {
            Some(_) => DateTime::from_timestamp(bucket.key, 0).unwrap_or_default(),
            None => self.moment(bucket.start),
        }
    }

    /// How many intervals after `base`, which starts one, `time` is. Negative before it.
    pub fn place(&self, base: NaiveDateTime, time: Expr) -> Result<Expr, Error> {
        // `intDiv` rounds to zero, so it must not see negative numbers.
        const SHIFT: i64 = 1_000_000_000;
        let base = self.moment(base);
        let shifted = |units: &str, size: i64, values: &[(&str, Expr)]| {
            let text = format!("intDiv({units} + {}, {size}) - {SHIFT}", size * SHIFT);
            expr_template(&text, values)
        };
        if let Some(seconds) = seconds(self.interval) {
            let values = [("time", time), ("base", base.timestamp().into())];
            return shifted("toUnixTimestamp({time}) - {base}", seconds, &values);
        }
        match self.interval {
            Interval::Week => {
                let days = self.difference("day", base, time);
                shifted("{days}", 7, &[("days", days)])
            }
            _ => Ok(self.difference(&self.unit(), base, time)),
        }
    }

    /// The number of days, months or similar that begin after `from` and up to `to`, in
    /// the time zone of the project.
    pub fn difference(&self, unit: &str, from: impl Into<Expr>, to: impl Into<Expr>) -> Expr {
        let zone = self.clock.timezone.name();
        call(
            "dateDiff",
            [unit.into(), from.into(), to.into(), zone.into()],
        )
    }
}
