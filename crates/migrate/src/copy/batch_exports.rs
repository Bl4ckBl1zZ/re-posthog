//! Batch exports to S3. They stay switched off: both instances would write into the same
//! folder, and somebody has to look at the settings first.

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::row::Old;
use super::tables::{AUTHOR, Cx, Spec, TEAM, is_blank, one, side};
use super::write::{PLAIN, Row, Target};
use crate::progress::Severity::{Blocker, Info, Warning};

const PLACES: &str = "posthog_batchexportdestination";

pub const SPECS: &[Spec] = &[Spec {
    source: "posthog_batchexport",
    sides: &[side(PLACES, "id", "destination_id")],
    make: export,
    target: Target {
        entity: "batch_exports",
        table: "batch_exports",
        refs: &[TEAM, AUTHOR],
        // Sealed with a new nonce each time, and the time of the copy.
        quiet: &["credentials", "exported_until", "updated_at", "moved_note"],
        ..PLAIN
    },
}];

const CHECK: &str =
    "Check the bucket, the folder, the format and the access key, test it, then switch it on.";
const CHECK_TIMES: &str = "Check the bucket, the folder, the format and the access key, and test it. The time zone, the \
     hour and the first and last day did not come along: files are for whole hours or days in UTC. \
     Then switch it on, not before its first day, and switch it off after its last.";
const ELSEWHERE: &str =
    "Not copied: exports here only write events to S3, or to a store that works like it.";

/// The folders in front of the first one that has the date or something else in it.
fn folder(prefix: &str) -> String {
    let is_plain = |part: &&str| {
        let is_word = |c: char| c.is_ascii_alphanumeric() || "._-=".contains(c);
        part.chars().all(is_word) && ![".", ".."].contains(part)
    };
    let parts = prefix.split('/').filter(|part| !part.is_empty());
    parts.take_while(is_plain).collect::<Vec<_>>().join("/")
}

/// When it runs at the source, if that is something else than each hour or day in UTC. Exports
/// here have no such settings.
fn times(old: &Old, now: DateTime<Utc>) -> Option<String> {
    const DAY: i64 = 24 * 3600;
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    let mut parts = Vec::new();
    let interval = old.any_text(&["interval"]);
    let zone = old.text("timezone").unwrap_or("UTC");
    let offset = old.number("interval_offset").unwrap_or_default().max(0);
    // PostHog reads both for these only.
    if ["day", "week"].contains(&interval) && (zone != "UTC" || offset != 0) {
        let day = usize::try_from(offset / DAY).unwrap_or_default();
        let day = DAYS.get(day).filter(|_| interval == "week");
        let day = day.map_or(String::new(), |day| format!("{day} "));
        let (hour, minute) = (offset % DAY / 3600, offset % 3600 / 60);
        parts.push(format!("{day}{hour:02}:{minute:02} {zone}"));
    }
    let time = |time: DateTime<Utc>| time.format("%Y-%m-%d %H:%M UTC");
    if let Some(start) = old.moment("start_at").filter(|start| *start > now) {
        parts.push(format!("from {}", time(start)));
    }
    if let Some(end) = old.moment("end_at") {
        parts.push(format!("until {}", time(end)));
    }
    Some(parts.join(", ")).filter(|times| !times.is_empty())
}

fn export(cx: &mut Cx<'_>, old: &Old) -> Vec<Row> {
    if old.is("deleted") {
        return Vec::new();
    }
    let id = old.id("id");
    let place = cx.side(PLACES, "id", old).first();
    let kind = place
        .map_or("", |place| place.any_text(&["type"]))
        .to_owned();
    let config = place.map(|place| cx.env.field_keys.open_json(place.get("config")));
    let severity = if old.is("paused") { Info } else { Warning };
    // Only names that PostHog has, never what a fork or somebody has written.
    let item = match kind.as_str() {
        name @ ("S3" | "AwsS3" | "S3Compatible" | "Snowflake" | "Postgres" | "Redshift"
        | "BigQuery" | "Databricks" | "AzureBlob" | "Workflows" | "HTTP" | "NoOp"
        | "FileDownload") => name,
        _ => "unknown",
    };
    let mut note = |severity, reason| cx.notes.add(severity, item, reason, &id);
    if !["S3", "AwsS3", "S3Compatible"].contains(&item) {
        let reason = "export to a place that the new instance does not have. Not copied";
        note(severity, reason);
        if !old.is("paused") {
            cx.todo(old, old.any_text(&["name"]), item, ELSEWHERE);
        }
        return Vec::new();
    }
    if !["", "events"].contains(&old.any_text(&["model"])) {
        note(severity, "export something else than events. Not copied");
        if !old.is("paused") {
            cx.todo(old, old.any_text(&["name"]), "", ELSEWHERE);
        }
        return Vec::new();
    }
    let config = match config {
        Some(Ok(config)) => config,
        _ => {
            note(Blocker, "have settings that no given key opens. Not copied");
            return Vec::new();
        }
    };
    let word = |name: &str| config[name].as_str().unwrap_or_default().trim().to_owned();
    note(
        severity,
        "stay switched off, also after the migration, so that not both instances write into the \
         same bucket. Look at the folder and the format, then switch them on",
    );
    let (key, secret) = (word("aws_access_key_id"), word("aws_secret_access_key"));
    let credentials = if key.is_empty() || secret.is_empty() {
        note(
            severity,
            "use an access key that is stored elsewhere. Enter it at the new instance, and the \
             address if it is not Amazon",
        );
        String::new()
    } else {
        let keys = json!({"access_key_id": key, "secret_access_key": secret});
        let purpose = format!("batch_export:{id}");
        cx.env.secrets.seal_text(&purpose, &keys.to_string())
    };
    if !is_blank(old.get("filters")) {
        note(
            severity,
            "only export some events by their properties. Here they export all of them",
        );
    }
    let times = times(old, cx.env.now);
    if times.is_some() {
        note(
            severity,
            "run at an hour of their own, in a time zone, or only from or until a day. That is not \
             copied: here they run for whole hours or days in UTC, until somebody switches them off",
        );
    }
    let has_key = !credentials.is_empty();
    let interval = match old.any_text(&["interval"]) {
        "day" => "day",
        "week" => {
            note(Info, "export once a week. Here it is once a day");
            "day"
        }
        "hour" => "hour",
        _ => {
            note(Info, "export every few minutes. Here it is once an hour");
            "hour"
        }
    };
    let names = |name: &str| {
        let names = config[name].as_array().into_iter().flatten();
        names
            .filter(|name| name.is_string())
            .cloned()
            .collect::<Vec<Value>>()
    };
    let times_here = times.as_ref().map_or(String::new(), |times| {
        format!(
            " At the old instance it ran at other times ({times}). Here it runs for whole hours or \
             days in UTC, from when it is switched on until it is switched off."
        )
    });
    let note_here = format!(
        "{}{times_here} {}",
        if has_key {
            "The old instance may still write into this bucket."
        } else {
            "Its access key was not stored with it: enter one, and the address if it is not Amazon."
        },
        "Its files here have other names and columns than those of PostHog. Check the folder and \
         the format, test it, then switch it on. It goes on where the move began."
    );
    if !old.is("paused") {
        let bucket = word("bucket_name");
        let (detail, todo) = match times {
            Some(times) => (format!("{bucket}, {times}"), CHECK_TIMES),
            None => (bucket, CHECK),
        };
        cx.todo(old, old.any_text(&["name"]), &detail, todo);
    }
    let region = Some(word("region")).filter(|region| !region.is_empty());
    one(json!({
        "id": id,
        "team_id": old.get("team_id"),
        "name": old.text("name").unwrap_or("Untitled"),
        "interval": interval,
        "format": if word("file_format").eq_ignore_ascii_case("parquet") { "parquet" } else { "jsonl" },
        "bucket": word("bucket_name"),
        "region": region.unwrap_or_else(|| "us-east-1".to_owned()),
        "endpoint": Some(word("endpoint_url")).filter(|url| !url.is_empty()),
        "prefix": folder(&word("prefix")),
        "credentials": credentials,
        "include_events": names("include_events"),
        "exclude_events": names("exclude_events"),
        "enabled": false,
        "moved_note": note_here,
        // The old instance has exported what came before.
        "exported_until": cx.env.now,
        "created_by": old.get("last_modified_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["last_updated_at", "created_at"]),
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::row::Old;
    use super::{folder, times};

    #[test]
    fn times_that_exports_here_do_not_have() {
        let now = "2026-06-01T00:00:00Z".parse().unwrap();
        let of = |old: Value| times(&Old(old.as_object().unwrap().clone()), now);
        assert_eq!(of(json!({"interval": "day"})), None);
        let plain = json!({"interval": "day", "timezone": "UTC", "interval_offset": 0,
            "start_at": "2025-01-01T00:00:00Z", "end_at": null});
        assert_eq!(of(plain), None);
        // PostHog does not read the zone of these.
        let hour = json!({"interval": "hour", "timezone": "Europe/Berlin", "interval_offset": 60});
        assert_eq!(of(hour), None);
        let day = json!({"interval": "day", "timezone": "Europe/Berlin", "interval_offset": 10800});
        assert_eq!(of(day).unwrap(), "03:00 Europe/Berlin");
        let week = json!({"interval": "week", "timezone": "UTC", "interval_offset": 90000,
            "start_at": "2026-07-01T00:00:00+00:00", "end_at": "2026-08-01T12:00:00+00:00"});
        assert_eq!(
            of(week).unwrap(),
            "Monday 01:00 UTC, from 2026-07-01 00:00 UTC, until 2026-08-01 12:00 UTC"
        );
    }

    #[test]
    fn folders_with_dates_are_left_out() {
        assert_eq!(folder("/data/events/{year}/{month}/"), "data/events");
        assert_eq!(folder("a b/c"), "");
        assert_eq!(folder("../x"), "");
        assert_eq!(folder("posthog"), "posthog");
    }
}
