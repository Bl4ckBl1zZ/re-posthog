//! Batch exports to S3. They stay switched off: both instances would write into the same
//! folder, and somebody has to look at the settings first.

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
        quiet: &["credentials", "exported_until", "updated_at"],
        ..PLAIN
    },
}];

/// The folders in front of the first one that has the date or something else in it.
fn folder(prefix: &str) -> String {
    let is_plain = |part: &&str| {
        let is_word = |c: char| c.is_ascii_alphanumeric() || "._-=".contains(c);
        part.chars().all(is_word) && ![".", ".."].contains(part)
    };
    let parts = prefix.split('/').filter(|part| !part.is_empty());
    parts.take_while(is_plain).collect::<Vec<_>>().join("/")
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
        return Vec::new();
    }
    if !["", "events"].contains(&old.any_text(&["model"])) {
        note(severity, "export something else than events. Not copied");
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
        "disabled_reason": "Copied from PostHog. Check the bucket and the folder, then switch it on",
        // The old instance has exported what came before.
        "exported_until": cx.env.now,
        "created_by": old.get("last_modified_by_id"),
        "created_at": old.time(&["created_at"]),
        "updated_at": old.time(&["last_updated_at", "created_at"]),
    }))
}

#[cfg(test)]
mod tests {
    use super::folder;

    #[test]
    fn folders_with_dates_are_left_out() {
        assert_eq!(folder("/data/events/{year}/{month}/"), "data/events");
        assert_eq!(folder("a b/c"), "");
        assert_eq!(folder("../x"), "");
        assert_eq!(folder("posthog"), "posthog");
    }
}
