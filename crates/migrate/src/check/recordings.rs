//! Recordings: the index in ClickHouse, and in which store their blocks are. 5.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::events::partitions;
use super::{CheckError, Ctx, answer};
use crate::report::{Section, bytes};
use crate::schema::ChTable;
use crate::source::objects::Listing;

/// Limits of one listing.
const MOST_OBJECTS: usize = 2_000_000;
const LISTING_TIME: Duration = Duration::from_secs(180);
/// Blocks that are fetched and decoded, per month and store.
const SAMPLES: usize = 2;
const LARGEST_SAMPLE: u64 = 8 << 20;

const PREFIXES: [&str; 2] = ["session_recordings", "session_recordings_lts"];

/// An object named by block urls, with the number of its blocks.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Referenced {
    /// `<bucket>/<key>`
    object: String,
    blocks: i64,
    /// Last byte that a block needs.
    last: u64,
    month: u32,
    sample: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Sessions {
    team: i64,
    month: u32,
    sessions: i64,
    without_blocks: i64,
    broken: i64,
    deleted: i64,
    expired: i64,
}

/// Splits `s3://<bucket>/<key>?range=bytes=<start>-<end>`.
pub fn parse_url(url: &str) -> Option<(&str, &str, std::ops::Range<u64>)> {
    let (path, query) = url.strip_prefix("s3://")?.split_once('?')?;
    let (bucket, key) = path.split_once('/')?;
    let (start, end) = query.strip_prefix("range=bytes=")?.split_once('-')?;
    let (start, end): (u64, u64) = (start.parse().ok()?, end.parse().ok()?);
    (start <= end && !key.is_empty())
        .then(|| (bucket, key, start..end.checked_add(1).unwrap_or(end)))
}

/// Unpacks a block and counts its events. A block is raw Snappy with JSON lines
/// `["<window>", {<event>}]`.
pub fn decode_block(data: &[u8]) -> Result<usize, &'static str> {
    const LARGEST: usize = 512 << 20;
    let size = snap::raw::decompress_len(data).map_err(|_| "is not Snappy")?;
    if size > LARGEST {
        return Err("is too large");
    }
    let text = snap::raw::Decoder::new()
        .decompress_vec(data)
        .map_err(|_| "is not Snappy")?;
    let mut events = 0;
    for line in text
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let line: (String, serde_json::Map<String, Value>) =
            serde_json::from_slice(line).map_err(|_| "is not the known JSON")?;
        if !line.1.contains_key("timestamp") {
            return Err("is not the known JSON");
        }
        events += 1;
    }
    Ok(events)
}

pub async fn recordings(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    pinned(ctx, section).await?;
    let Some(index) = ctx.schema.clickhouse.data("session_replay_events") else {
        section.fact("recordings", "the source has no index of recordings");
        return Ok(());
    };
    let v2 = index.has("block_urls");
    if !v2 {
        section.fact("recordings", "from before the format v2: no block urls");
    }
    let (sessions, objects) = read_index(ctx, section, index).await?;
    let total: i64 = sessions.iter().map(|month| month.sessions).sum();
    section.fact("sessions", total);
    let mut by_month: BTreeMap<(i64, u32), [i64; 5]> = BTreeMap::new();
    for row in &sessions {
        let sum = by_month.entry((row.team, row.month)).or_default();
        let add = [
            row.sessions,
            row.without_blocks,
            row.broken,
            row.deleted,
            row.expired,
        ];
        for (sum, add) in sum.iter_mut().zip(add) {
            *sum += add;
        }
    }
    let rows = by_month.iter().map(|((team, month), counts)| {
        let mut row = vec![
            json!(team),
            json!(format!("{:04}-{:02}", month / 100, month % 100)),
        ];
        row.extend(counts.iter().map(|count| json!(count)));
        row
    });
    let columns = [
        "environment",
        "month",
        "sessions",
        "without blocks",
        "broken lists",
        "deleted",
        "expired",
    ];
    section.table("Recordings", &columns, rows.collect());
    let sum = |at: usize| by_month.values().map(|counts| counts[at]).sum::<i64>();
    section.skip("recordings", "deleted at the source", sum(3));
    section.skip("recordings", "older than their retention", sum(4));
    let reason =
        "sessions whose lists of blocks have different lengths. They are copied as incomplete";
    section.warn("recordings", "", reason, sum(2));

    if ctx.source.stores.is_empty() {
        if total > 0 {
            section.unanswered("where the recordings are", &"no object store is configured");
        }
        return Ok(());
    }
    let listings = list_stores(ctx, section).await?;
    without_blocks(section, &listings, sum(1));
    find_blocks(ctx, section, &objects, &listings).await
}

/// Reads sessions and referenced objects, a few partitions at a time.
async fn read_index(
    ctx: &Ctx<'_>,
    section: &mut Section,
    index: &ChTable,
) -> Result<(Vec<Sessions>, Vec<Referenced>), CheckError> {
    let path = index.path();
    // A delete is a row of its own, often weeks later: never limit it to a date.
    let deleted = if index.has("is_deleted") {
        format!("SELECT team_id, session_id FROM {path} WHERE is_deleted = 1")
    } else {
        "SELECT toInt64(0), ''  WHERE 0".to_owned()
    };
    let retention = if index.has("retention_period_days") {
        "coalesce(max(retention_period_days), 30)"
    } else {
        "30"
    };
    let (blocks, lists) = if index.has("block_urls") {
        (
            "sum(length(arrayFilter(url -> url != '', block_urls)))",
            "max(length(block_urls) != length(block_first_timestamps) \
             OR length(block_urls) != length(block_last_timestamps))",
        )
    } else {
        ("toUInt64(0)", "toUInt8(0)")
    };
    let mut sessions = Vec::new();
    let mut objects = Vec::new();
    for batch in partitions(ctx, index).await? {
        // A session that crosses the border of a batch counts in both. That is a day
        // in months, so it does not matter for an overview.
        let sql = format!(
            "SELECT team_id AS team, toYYYYMM(start) AS month, countIf(NOT only_delete) AS sessions, \
             countIf(NOT only_delete AND blocks = 0 AND NOT gone) AS without_blocks, \
             countIf(broken AND NOT gone) AS broken, countIf(gone AND NOT only_delete) AS deleted, \
             countIf(NOT gone AND toDate(start) + days < today()) AS expired \
             FROM (SELECT team_id, session_id, min(min_first_timestamp) AS start, \
               {blocks} AS blocks, {lists} AS broken, {retention} AS days, \
               max(distinct_id) = '' AND blocks = 0 AS only_delete, \
               (team_id, session_id) IN ({deleted}) AS gone \
               FROM {path} WHERE _partition_id IN {{partitions:Array(String)}} \
               GROUP BY team_id, session_id) GROUP BY team, month ORDER BY team, month"
        );
        let query = ctx
            .ch(sql)
            .param_array("partitions", batch.partitions.clone());
        let name = format!("recordings/{}", batch.name());
        let rows = ctx.part::<Vec<Sessions>>(&name, query.all()).await;
        sessions.extend(answer(section, &name, rows)?.unwrap_or_default());
        if !index.has("block_urls") {
            continue;
        }
        let sql = format!(
            "SELECT extract(url, '^s3://([^?]+)') AS object, count() AS blocks, \
             max(toUInt64OrZero(extract(url, 'bytes=[0-9]+-([0-9]+)$'))) AS last, \
             min(toYYYYMM(min_first_timestamp)) AS month, any(url) AS sample \
             FROM {path} ARRAY JOIN block_urls AS url \
             WHERE _partition_id IN {{partitions:Array(String)}} AND url != '' \
             AND (team_id, session_id) NOT IN ({deleted}) \
             AND toDate(min_first_timestamp) + {} >= today() GROUP BY object",
            retention.replace("max(retention_period_days)", "retention_period_days")
        );
        let query = ctx
            .ch(sql)
            .param_array("partitions", batch.partitions.clone())
            .max_rows(MOST_OBJECTS as u64);
        let name = format!("blocks/{}", batch.name());
        objects
            .extend(answer(section, &name, query.all::<Referenced>().await)?.unwrap_or_default());
    }
    Ok((sessions, objects))
}

/// What one store has: `<bucket>/<key>` and size, by prefix.
struct StoreListing {
    name: String,
    objects: HashMap<String, (u64, Option<String>)>,
    /// Some prefix has more objects than were listed.
    cut: bool,
}

async fn list_stores(
    ctx: &Ctx<'_>,
    section: &mut Section,
) -> Result<Vec<StoreListing>, CheckError> {
    let mut out = Vec::new();
    let mut rows = Vec::new();
    for store in &ctx.source.stores {
        let mut all = StoreListing {
            name: store.name().to_owned(),
            objects: HashMap::new(),
            cut: false,
        };
        for bucket in store.buckets() {
            for prefix in PREFIXES {
                ctx.say(&format!("  listing {prefix} in {}/{bucket}", store.name()));
                let listing = store.list(bucket, prefix, MOST_OBJECTS, LISTING_TIME).await;
                let question = format!("{prefix} in {}/{bucket}", store.name());
                let Some(Listing { objects, cut }) = answer(section, &question, listing)? else {
                    all.cut = true;
                    continue;
                };
                if cut {
                    all.cut = true;
                    let reason =
                        "too many objects to list all, so shares are at least what is shown";
                    section.warn("recordings", &question, reason, 1);
                }
                // Number, size, first and last time.
                type Sum = (i64, u64, Option<i64>, Option<i64>);
                let mut kinds: BTreeMap<&str, Sum> = BTreeMap::new();
                for object in &objects {
                    let (kind, time) = classify(prefix, &object.key);
                    let sum = kinds.entry(kind).or_insert((0, 0, time, time));
                    sum.0 += 1;
                    sum.1 += object.size;
                    sum.2 = sum.2.into_iter().chain(time).min();
                    sum.3 = sum.3.into_iter().chain(time).max();
                }
                for (kind, (count, size, first, last)) in kinds {
                    rows.push(vec![
                        json!(store.name()),
                        json!(bucket),
                        json!(kind),
                        json!(count),
                        json!(bytes(size)),
                        json!(first.map(day)),
                        json!(last.map(day)),
                    ]);
                }
                let objects = objects.into_iter();
                all.objects.extend(objects.map(|object| {
                    (
                        format!("{bucket}/{}", object.key),
                        (object.size, object.etag),
                    )
                }));
            }
        }
        out.push(all);
    }
    let columns = [
        "store",
        "bucket",
        "format",
        "objects",
        "size",
        "first day",
        "last day",
    ];
    section.table("Objects of recordings", &columns, rows);
    Ok(out)
}

fn day(milliseconds: i64) -> String {
    chrono::DateTime::from_timestamp_millis(milliseconds)
        .map_or_else(String::new, |time| time.format("%Y-%m-%d").to_string())
}

/// Format of an object and the time in its key. 5.3 to 5.5.
fn classify<'a>(prefix: &str, key: &str) -> (&'a str, Option<i64>) {
    if prefix == "session_recordings_lts" {
        return ("LTS", None);
    }
    let parts: Vec<&str> = key.split('/').collect();
    let time = |name: &str| name.split_once('-')?.0.parse::<i64>().ok();
    match parts[..] {
        [_, "team_id", _, "session_id", _, "data", name] => ("v1", time(name)),
        [_, _, name] | [_, name] if time(name).is_some() => ("v2", time(name)),
        _ => ("unknown", None),
    }
}

/// Sessions without blocks are in the format v1, or their data is gone.
fn without_blocks(section: &mut Section, listings: &[StoreListing], sessions: i64) {
    let mut v1: HashSet<(&str, &str)> = HashSet::new();
    for listing in listings {
        for key in listing.objects.keys() {
            let parts: Vec<&str> = key.split('/').collect();
            if let [_, _, "team_id", team, "session_id", session, ..] = parts[..] {
                v1.insert((team, session));
            }
        }
    }
    let v1 = i64::try_from(v1.len()).unwrap_or(i64::MAX);
    if v1 > 0 {
        section.fact("sessions with files in the format v1", v1);
    }
    let reason = "sessions that have neither blocks nor files. Their recording is already lost \
                  at the source; only the entry in the list is left";
    section.warn("recordings", "", reason, (sessions - v1).max(0));
}

/// Looks every referenced object up in every store. A url does not name its server.
async fn find_blocks(
    ctx: &Ctx<'_>,
    section: &mut Section,
    objects: &[Referenced],
    listings: &[StoreListing],
) -> Result<(), CheckError> {
    let total: i64 = objects.iter().map(|object| object.blocks).sum();
    section.fact("referenced blocks, not deleted or expired", total);
    let mut in_store = vec![0_i64; listings.len()];
    let mut only_here = vec![0_i64; listings.len()];
    let (mut nowhere, mut cut_short, mut differ) = (0, 0, 0);
    let mut samples: BTreeMap<(usize, u32), Vec<&str>> = BTreeMap::new();
    for object in objects {
        let copies: Vec<(usize, &(u64, Option<String>))> = listings
            .iter()
            .enumerate()
            .filter_map(|(n, listing)| Some((n, listing.objects.get(&object.object)?)))
            .collect();
        let whole: Vec<_> = copies
            .iter()
            .filter(|(_, (size, _))| *size > object.last)
            .collect();
        for (n, _) in &whole {
            in_store[*n] += object.blocks;
            let list = samples.entry((*n, object.month)).or_default();
            if list.len() < SAMPLES {
                list.push(&object.sample);
            }
        }
        match (&whole[..], copies.len()) {
            ([], 0) => nowhere += object.blocks,
            ([], _) => cut_short += object.blocks,
            ([(n, _)], _) => only_here[*n] += object.blocks,
            _ => {}
        }
        differ += i64::from(copies.windows(2).any(|pair| pair[0].1.0 != pair[1].1.0));
    }
    let share = |count: i64| {
        #[allow(clippy::cast_precision_loss)]
        let share = 100.0 * count as f64 / total.max(1) as f64;
        json!(format!("{share:.1} %"))
    };
    let rows = listings.iter().enumerate().map(|(n, listing)| {
        vec![
            json!(listing.name),
            json!(in_store[n]),
            share(in_store[n]),
            json!(only_here[n]),
            share(only_here[n]),
        ]
    });
    let mut rows: Vec<Vec<Value>> = rows.collect();
    rows.push(vec![
        json!("in no store"),
        json!(nowhere),
        share(nowhere),
        json!(0),
        json!("-"),
    ]);
    let columns = [
        "store",
        "blocks found",
        "share",
        "only here",
        "share of only here",
    ];
    if total > 0 {
        section.table("Where the referenced blocks are", &columns, rows);
    }
    let incomplete = listings.iter().any(|listing| listing.cut);
    if incomplete {
        let reason = "blocks that were not found, but not all objects could be listed";
        section.warn("recordings", "", reason, nowhere);
    } else {
        let reason = "blocks that are in none of the stores. Is there another store, or an old \
                      volume that is not mounted? Otherwise these parts of recordings are lost";
        section.block("recordings", "", reason, nowhere);
    }
    let reason = "blocks in objects that are cut short in every store that has them";
    section.block("recordings", "", reason, cut_short);
    let reason = "objects with another size in each store. The copy takes the one that is complete";
    section.info("recordings", "", reason, differ);
    if !incomplete {
        let used: HashSet<&str> = objects
            .iter()
            .map(|object| object.object.as_str())
            .collect();
        let mut rows = Vec::new();
        for listing in listings {
            let unused = listing.objects.iter().filter(|(key, _)| {
                !used.contains(key.as_str()) && !key.contains("/team_id/") && !key.contains("_lts/")
            });
            let (count, size) = unused.fold((0, 0), |sum: (i64, u64), (_, (size, _))| {
                (sum.0 + 1, sum.1 + size)
            });
            if count > 0 {
                rows.push(vec![json!(listing.name), json!(count), json!(bytes(size))]);
            }
        }
        let title = "Objects that no recording needs (expired, deleted, or their entry is lost)";
        section.table(title, &["store", "objects", "size"], rows);
    }
    decode_samples(ctx, section, samples).await
}

async fn decode_samples(
    ctx: &Ctx<'_>,
    section: &mut Section,
    samples: BTreeMap<(usize, u32), Vec<&str>>,
) -> Result<(), CheckError> {
    let (mut good, mut large) = (0, 0);
    for ((n, _), urls) in samples {
        let store = &ctx.source.stores[n];
        for url in urls {
            let Some((bucket, key, range)) = parse_url(url) else {
                section.block("recordings", "", "block urls in an unknown form", 1);
                continue;
            };
            if range.end - range.start > LARGEST_SAMPLE {
                large += 1;
                continue;
            }
            let question = format!("a block in {}", store.name());
            let data = store.read(bucket, key, range).await;
            let Some(data) = answer(section, &question, data)? else {
                continue;
            };
            match decode_block(&data) {
                Ok(_) => good += 1,
                Err(problem) => {
                    let reason = format!("a block of the sample {problem}, so it cannot be copied");
                    section.block("recordings", store.name(), &reason, 1);
                }
            }
        }
    }
    section.fact("blocks fetched and decoded (sample)", good);
    if large > 0 {
        section.fact("blocks of the sample too large to fetch here", large);
    }
    Ok(())
}

/// Formats that need Postgres or the old ClickHouse table. 5.5.
async fn pinned(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_sessionrecording";
    if ctx.schema.has(TABLE, "storage_version") {
        let path = if ctx.schema.has(TABLE, "object_storage_path") {
            "object_storage_path IS NOT NULL"
        } else {
            "false"
        };
        let sql = format!(
            "SELECT coalesce(storage_version::text, 'none'), count(*), \
             count(*) FILTER (WHERE {path}) FROM {TABLE} WHERE NOT coalesce(deleted, false) \
             GROUP BY 1 ORDER BY 1 LIMIT 50"
        );
        let rows: Vec<(String, i64, i64)> = ctx.pg(TABLE, sql).all().await?;
        for (version, _, files) in &rows {
            if !matches!(version.as_str(), "none" | "2022-12-22" | "2023-08-01") {
                let reason = "pinned recordings in an unknown format";
                section.block("recordings", version, reason, *files);
            }
        }
        let rows = rows
            .into_iter()
            .map(|(a, b, c)| vec![json!(a), json!(b), json!(c)]);
        let columns = ["storage version", "recordings", "with files of their own"];
        section.table("Pinned and opened recordings", &columns, rows.collect());
    }
    if let Some(table) = ctx.schema.clickhouse.data("session_recording_events") {
        let rows = i64::try_from(table.rows.unwrap_or(0)).unwrap_or(i64::MAX);
        let reason = "rows of recordings in an old format in ClickHouse";
        section.warn("recordings", &table.name, reason, rows);
    }
    if ctx.has_table("posthog_sessionrecordingevent") {
        let rows = ctx
            .count("posthog_sessionrecordingevent", "true")
            .await?
            .rows;
        let reason = "rows of recordings in a very old format in Postgres";
        section.warn("recordings", "posthog_sessionrecordingevent", reason, rows);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_block_urls() {
        let url = "s3://posthog/session_recordings/30d/1-aa?range=bytes=298-786";
        let want = ("posthog", "session_recordings/30d/1-aa", 298..787);
        assert_eq!(parse_url(url), Some(want));
        for bad in [
            "",
            "s3://b/k",
            "s3://b?range=bytes=0-1",
            "s3://b/k?range=bytes=9-1",
            "x",
        ] {
            assert_eq!(parse_url(bad), None, "{bad}");
        }
    }

    #[test]
    fn decodes_the_fixtures_and_refuses_damage() {
        let root = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/migration/recordings"
        );
        let object = "stores/minio/posthog/session_recordings/30d/1760000009000-00000000000000aa";
        let data = std::fs::read(format!("{root}/{object}")).unwrap();
        assert_eq!(decode_block(&data[298..787]), Ok(3));
        assert!(decode_block(&data[298..700]).is_err());
        assert!(decode_block(&data[299..787]).is_err());
        assert!(decode_block(b"").is_err());
    }

    #[test]
    fn tells_formats_by_their_key() {
        let kind = |key: &str| classify("session_recordings", key).0;
        assert_eq!(kind("session_recordings/30d/1760000009000-00aa"), "v2");
        assert_eq!(kind("session_recordings/1760000009000-00aa"), "v2");
        assert_eq!(
            kind("session_recordings/team_id/1/session_id/s/data/1-2"),
            "v1"
        );
        assert_eq!(kind("session_recordings/other/thing"), "unknown");
        assert_eq!(
            classify("session_recordings", "session_recordings/30d/5-a").1,
            Some(5)
        );
    }
}
