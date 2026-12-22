//! Recordings: the index in ClickHouse, and in which store their blocks are. 5.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::events::partitions;
use super::{CheckError, Ctx, answer};
use crate::report::{Found, Section, bytes};
use crate::schema::ChTable;
use crate::source::objects::Listing;

/// Sessions without blocks that are looked for in the older format.
const MOST_SESSIONS: usize = 500_000;
/// Of those that are not found there, how many are looked up once more.
const MOST_LOOKUPS: usize = 20_000;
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

/// A session whose entry names no block.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Bare {
    team: i64,
    session: String,
}

/// What the index in ClickHouse says.
#[derive(Default)]
struct Index {
    sessions: Vec<Sessions>,
    objects: Vec<Referenced>,
    /// Not deleted and not expired.
    bare: Vec<Bare>,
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
    let Index {
        sessions,
        objects,
        bare,
    } = read_index(ctx, section, index).await?;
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
    without_blocks(ctx, section, index, &listings, bare).await?;
    find_blocks(ctx, section, &objects, &listings).await
}

/// Reads sessions and referenced objects, a few partitions at a time.
async fn read_index(
    ctx: &Ctx<'_>,
    section: &mut Section,
    index: &ChTable,
) -> Result<Index, CheckError> {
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
    let mut out = Index::default();
    for batch in partitions(ctx, index).await? {
        // A session that crosses the border of a batch counts in both. That is a day
        // in months, so it does not matter for an overview.
        let by_session = format!(
            "(SELECT team_id, session_id, min(min_first_timestamp) AS start, \
               {blocks} AS blocks, {lists} AS broken, {retention} AS days, \
               max(distinct_id) = '' AND blocks = 0 AS only_delete, \
               (team_id, session_id) IN ({deleted}) AS gone \
               FROM {path} WHERE _partition_id IN {{partitions:Array(String)}} \
               GROUP BY team_id, session_id)"
        );
        let sql = format!(
            "SELECT team_id AS team, toYYYYMM(start) AS month, countIf(NOT only_delete) AS sessions, \
             countIf(NOT only_delete AND blocks = 0 AND NOT gone) AS without_blocks, \
             countIf(broken AND NOT gone) AS broken, countIf(gone AND NOT only_delete) AS deleted, \
             countIf(NOT gone AND toDate(start) + days < today()) AS expired \
             FROM {by_session} GROUP BY team, month ORDER BY team, month"
        );
        let query = ctx
            .ch(sql)
            .param_array("partitions", batch.partitions.clone());
        let name = format!("recordings/{}", batch.name());
        let rows = ctx.part::<Vec<Sessions>>(&name, query.all()).await;
        out.sessions
            .extend(answer(section, &name, rows)?.unwrap_or_default());
        let left = MOST_SESSIONS.saturating_sub(out.bare.len());
        let sql = format!(
            "SELECT team_id AS team, session_id AS session FROM {by_session} \
             WHERE blocks = 0 AND NOT only_delete AND NOT gone \
             AND toDate(start) + days >= today() LIMIT {left}"
        );
        let query = ctx
            .ch(sql)
            .param_array("partitions", batch.partitions.clone())
            .max_rows(MOST_SESSIONS as u64);
        let name = format!("sessions without blocks/{}", batch.name());
        let rows = answer(section, &name, query.all::<Bare>().await)?;
        out.bare.extend(rows.unwrap_or_default());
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
            .max_rows(ctx.config.limits.max_objects as u64);
        let name = format!("blocks/{}", batch.name());
        let rows = answer(section, &name, query.all::<Referenced>().await)?;
        out.objects.extend(rows.unwrap_or_default());
    }
    section.whole_list("sessions without blocks", &out.bare, MOST_SESSIONS);
    Ok(out)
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
                let limits = &ctx.config.limits;
                let (most, time) = (limits.max_objects, limits.listing_time);
                let listing = store.list(bucket, prefix, most, time).await;
                let question = format!("{prefix} in {}/{bucket}", store.name());
                let Some(Listing { objects, cut }) = answer(section, &question, listing)? else {
                    all.cut = true;
                    continue;
                };
                if cut {
                    all.cut = true;
                    let problem = "too many objects to list all of them. Raise MIGRATE_MAX_OBJECTS \
                                   and MIGRATE_LISTING_SECONDS";
                    section.unanswered(&question, &problem);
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
async fn without_blocks(
    ctx: &Ctx<'_>,
    section: &mut Section,
    index: &ChTable,
    listings: &[StoreListing],
    bare: Vec<Bare>,
) -> Result<(), CheckError> {
    let mut v1: HashSet<Bare> = HashSet::new();
    for key in listings.iter().flat_map(|listing| listing.objects.keys()) {
        v1.extend(session_of(key));
    }
    if !v1.is_empty() {
        section.fact("sessions with files in the format v1", v1.len());
    }
    let mut lost: HashSet<Bare> = bare.into_iter().filter(|one| !v1.contains(one)).collect();
    if lost.is_empty() {
        return Ok(());
    }
    if listings.iter().any(|listing| listing.cut) {
        let problem = "not all objects could be listed, so it is not known whether they have files";
        let question = format!("{} sessions without blocks", lost.len());
        section.unanswered(&question, &problem);
        return Ok(());
    }
    // Their blocks can be in another partition than the one that was looked at.
    if index.has("block_urls") {
        let mut all: Vec<Bare> = lost.iter().cloned().collect();
        section.whole_list("sessions without blocks and files", &all, MOST_LOOKUPS);
        all.truncate(MOST_LOOKUPS);
        for chunk in all.chunks(1000) {
            let sql = format!(
                "SELECT DISTINCT team_id AS team, session_id AS session FROM {} \
                 WHERE session_id IN (SELECT arrayJoin({{sessions:Array(String)}})) \
                 AND notEmpty(arrayFilter(url -> url != '', block_urls))",
                index.path()
            );
            let sessions = chunk.iter().map(|one| one.session.clone());
            let query = ctx.ch(sql).param_array("sessions", sessions);
            let rows = answer(
                section,
                "sessions without blocks",
                query.all::<Bare>().await,
            )?;
            for one in rows.into_iter().flatten() {
                lost.remove(&one);
            }
        }
    }
    let reason = "sessions that have neither blocks nor files. Their recording is already lost \
                  at the source; only the entry in the list is left";
    let ids = lost
        .iter()
        .map(|one| format!("{}/{}", one.team, one.session));
    section.warn("recordings", "", reason, Found::of(ids));
    Ok(())
}

/// The session of a file in the format v1, from `<bucket>/<key>`.
fn session_of(key: &str) -> Option<Bare> {
    let parts: Vec<&str> = key.split('/').collect();
    match parts[..] {
        [_, _, "team_id", team, "session_id", session, ..] => Some(Bare {
            team: team.parse().ok()?,
            session: session.to_owned(),
        }),
        _ => None,
    }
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
    let (mut missing, mut short) = (Vec::new(), Vec::new());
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
            ([], 0) => {
                nowhere += object.blocks;
                missing.push(&object.object);
            }
            ([], _) => {
                cut_short += object.blocks;
                short.push(&object.object);
            }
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
        section.warn("recordings", "", reason, Found::about(nowhere, missing));
    } else {
        let reason = "blocks that are in none of the stores. Is there another store, or an old \
                      volume that is not mounted? Otherwise these parts of recordings are lost";
        section.block("recordings", "", reason, Found::about(nowhere, missing));
    }
    let reason = "blocks in objects that are cut short in every store that has them";
    section.block("recordings", "", reason, Found::about(cut_short, short));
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
    let (mut good, mut bad, mut large) = (0, 0, 0);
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
                    bad += 1;
                    let reason = format!("a block of the sample {problem}, so it cannot be copied");
                    section.block("recordings", store.name(), &reason, 1);
                }
            }
        }
    }
    section.fact("blocks fetched and decoded (sample)", good);
    if large > 0 {
        section.fact("blocks of the sample too large to fetch here", large);
        if good + bad == 0 {
            let problem = "every block of the sample is too large to fetch here";
            section.unanswered("whether blocks can be read", &problem);
        }
    }
    Ok(())
}

/// Formats that need Postgres or the old ClickHouse table. 5.5.
async fn pinned(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_sessionrecording";
    const VERSIONS: usize = 50;
    if ctx.schema.has(TABLE, "storage_version") {
        let path = if ctx.schema.has(TABLE, "object_storage_path") {
            "object_storage_path IS NOT NULL"
        } else {
            "false"
        };
        let sql = format!(
            "SELECT coalesce(storage_version::text, 'none'), count(*), \
             count(*) FILTER (WHERE {path}) FROM {TABLE} WHERE NOT coalesce(deleted, false) \
             GROUP BY 1 ORDER BY 1 LIMIT {VERSIONS}"
        );
        let rows: Vec<(String, i64, i64)> = ctx.pg(TABLE, sql).all().await?;
        section.whole_list("formats of pinned recordings", &rows, VERSIONS);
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
        let rows = ctx.rows(section, table);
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
    fn finds_the_session_of_a_file() {
        let found = session_of("posthog/session_recordings/team_id/2/session_id/s1/data/1-2");
        let want = Bare {
            team: 2,
            session: "s1".into(),
        };
        assert_eq!(found, Some(want));
        assert_eq!(session_of("posthog/session_recordings/30d/1-aa"), None);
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
