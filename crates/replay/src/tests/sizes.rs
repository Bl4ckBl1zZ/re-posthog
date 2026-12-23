//! Measurements, one process each:
//! `cargo nextest run --release -p app-replay --run-ignored only --no-capture sizes`

use std::io::{Read, Write};
use std::time::Instant;

use app_core::log::{DurableLog, Stream};
use flate2::Compression;
use flate2::write::GzEncoder;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::blob::DiskBlobs;
use crate::store::remove_rows;

/// Different for each number, and the same in each run.
fn mix(n: u64) -> u64 {
    let n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    n ^ (n >> 31)
}

/// As the SDK does it: gzip, one character per byte.
fn pack(value: &Value) -> Value {
    let mut gzip = GzEncoder::new(vec![], Compression::default());
    gzip.write_all(value.to_string().as_bytes()).unwrap();
    let bytes = gzip.finish().unwrap();
    bytes.into_iter().map(char::from).collect::<String>().into()
}

fn node(seed: u64, id: u64) -> Value {
    let words = [
        "price", "order", "Settings", "customer", "total", "open", "Invoice", "table",
    ];
    let word = |n: u64| words[(mix(seed + n) % 8) as usize];
    json!({"type": 2, "tagName": "div", "id": id, "attributes": {"class":
        format!("flex items-{} p-{} text-{}", word(1), mix(seed) % 9, word(2)),
        "data-key": format!("{:x}", mix(seed + 3))}, "childNodes": [
        {"type": 3, "id": id + 1, "textContent": format!("{} {} {}", word(4), word(5), mix(seed + 6) % 100_000)}]})
}

/// One hour of a user who works for 40 seconds of every minute, in a page with 1,500
/// elements. Uploads every 2 seconds, a full snapshot every 5 minutes.
fn hour(team: &Team, session: &str, seed: u64, start: i64, packed: bool) -> Vec<CapturedReplay> {
    let pack = |value: Value| if packed { pack(&value) } else { value };
    let mut uploads = vec![];
    for tick in 0..1800_u64 {
        let time = start + tick as i64 * 2000;
        let random = |n: u64| mix(seed * 1_000_003 + tick * 101 + n);
        let mut items = vec![];
        if tick % 150 == 0 {
            items.push(meta(
                time,
                &format!("https://app.example.com/orders/{}", random(0) % 100),
            ));
            let nodes: Vec<_> = (0..1500).map(|n| node(seed * 7 + n, n * 2 + 10)).collect();
            let data = json!({"node": {"type": 0, "id": 1, "childNodes": nodes}, "initialOffset": {"top": 0, "left": 0}});
            let mut item = json!({"type": 2, "timestamp": time, "data": pack(data)});
            if packed {
                item["cv"] = "2024-10".into();
            }
            items.push(item);
        }
        if tick % 30 < 20 {
            for part in 0..4 {
                let positions: Vec<_> = (0..10).map(|n| {
                    let random = random(part * 10 + n);
                    json!({"x": random % 1400, "y": random / 1400 % 900, "id": random % 3000, "timeOffset": n as i64 * 50 - 500})
                }).collect();
                items.push(json!({"type": 3, "timestamp": time + part as i64 * 500, "data": {"source": 1, "positions": positions}}));
            }
            items.push(click(time + 700));
            let adds: Vec<_> = (0..12)
                .map(|n| json!({"parentId": 10, "nextId": null, "node": node(random(n), 9000 + n)}))
                .collect();
            let mut item = json!({"type": 3, "timestamp": time + 800, "data": {"source": 0, "texts": [],
                "attributes": [], "removes": [], "adds": pack(json!(adds))}});
            if packed {
                item["cv"] = "2024-10".into();
            }
            items.push(item);
            items.push(console(
                time + 900,
                "log",
                &format!("request {} took {} ms", random(50), random(51) % 900),
            ));
        }
        if items.is_empty() {
            continue;
        }
        let mut upload = upload(team, session, &json!(items));
        upload.received_at = time_of(time + 2000);
        uploads.push(upload);
    }
    uploads
}

fn time_of(milliseconds: i64) -> DateTime<Utc> {
    super::time(milliseconds)
}

fn status(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find(|line| line.starts_with(name)).unwrap();
    line.split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u64>()
        .unwrap()
        / 1024
}

/// Which compression level is worth its time.
#[test]
#[ignore = "measurement"]
fn levels() {
    for packed in [true, false] {
        let uploads = hour(&testing::team(1), "s", 1, 1_800_000_000_000, packed);
        let blocks: Vec<_> = uploads
            .iter()
            .map(|u| {
                crate::rrweb::read(u.items.get(), "w", 0, true)
                    .unwrap()
                    .lines
            })
            .collect();
        let raw: usize = blocks.iter().map(Vec::len).sum();
        println!(
            "SDK compression {packed}: {} uploads, {} kB of JSON per hour",
            blocks.len(),
            raw / 1000
        );
        for level in [1, 3, 6, 9, 12, 15, 19] {
            let start = Instant::now();
            let mut compressor = zstd::bulk::Compressor::new(level).unwrap();
            let size: usize = blocks
                .iter()
                .map(|block| compressor.compress(block).unwrap().len())
                .sum();
            println!(
                "  level {level:2}: {:6} kB, {:6.1} ms",
                size / 1000,
                start.elapsed().as_secs_f64() * 1000.0
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement"]
async fn storing_hours() {
    let directory = tempfile::tempdir().unwrap();
    for packed in [true, false] {
        let mut s = setup().await;
        s.context.blobs =
            Arc::new(DiskBlobs::open(directory.path().join(packed.to_string())).unwrap());
        let hours = 40;
        let start = now() - 3 * 3_600_000;
        // Users at the same time, as the log sees them.
        let mut uploads: Vec<_> = (0..hours)
            .flat_map(|n| hour(&s.team, &format!("s{n}"), n, start, packed))
            .collect();
        uploads.sort_by_key(|upload| upload.received_at);
        let records: Vec<_> = uploads
            .iter()
            .map(|upload| upload.encode().unwrap())
            .collect();
        let raw: usize = records.iter().map(Bytes::len).sum();
        let count = records.len();
        drop(uploads);
        s.context.log.append(Stream::Replay, records).await.unwrap();
        let begin = Instant::now();
        drain(
            &s.context,
            Settings {
                wait: Duration::ZERO,
                ..Settings::default()
            },
        )
        .await;
        let elapsed = begin.elapsed().as_secs_f64();
        let rows = s.rows().await;
        assert_eq!(rows.len(), count);
        let stored: u64 = rows.iter().map(|row| row.length).sum();
        let files: std::collections::HashSet<_> = rows.iter().map(|row| &row.location).collect();
        println!(
            "SDK compression {packed}: {hours} hours, {count} uploads, {} MB in the log, \
            {} files, {:.2} MB stored per hour, {:.0} ms per hour",
            raw / 1_000_000,
            files.len(),
            stored as f64 / 1e6 / hours as f64,
            elapsed * 1000.0 / hours as f64
        );

        std::fs::write("/proc/self/clear_refs", "5").unwrap();
        let before = status("VmRSS");
        for (name, encoding) in [("zstd", "zstd"), ("plain", "gzip")] {
            let team = s.team.id;
            let request = Request::builder()
                .uri(format!(
                    "/api/projects/{team}/session_recordings/s1/snapshots"
                ))
                .header(header::AUTHORIZATION, format!("Test {team}"))
                .header(header::ACCEPT_ENCODING, encoding)
                .body(Body::empty())
                .unwrap();
            let router = crate::routes()
                .split_for_parts()
                .0
                .with_state(s.context.clone());
            let begin = Instant::now();
            let mut body = router.oneshot(request).await.unwrap().into_body();
            let first = body
                .frame()
                .await
                .unwrap()
                .unwrap()
                .into_data()
                .unwrap()
                .len();
            let (first_time, mut size) = (begin.elapsed(), first);
            while let Some(frame) = body.frame().await {
                size += frame.unwrap().into_data().unwrap().len();
            }
            println!(
                "  reading one hour, {name}: first data after {first_time:?}, all {} kB after {:?}, at most {} MB more memory",
                size / 1000,
                begin.elapsed(),
                status("VmHWM").saturating_sub(before)
            );
        }
    }
}

/// Memory of a process that does nothing else. Another one makes the uploads, and they
/// are read from disk one batch at a time.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement"]
async fn storing_memory() {
    if let Ok(path) = std::env::var("REPLAY_TEST_MAKE") {
        let team = testing::team(std::env::var("REPLAY_TEST_TEAM").unwrap().parse().unwrap());
        let mut file = std::fs::File::create(path).unwrap();
        for n in 0..24 {
            for upload in hour(&team, &format!("s{n}"), n, now() - 3 * 3_600_000, false) {
                let record = upload.encode().unwrap();
                file.write_all(&(record.len() as u32).to_le_bytes())
                    .unwrap();
                file.write_all(&record).unwrap();
            }
        }
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let mut s = setup().await;
    s.context.blobs = Arc::new(DiskBlobs::open(directory.path().join("blobs")).unwrap());
    let path = directory.path().join("uploads");
    let made = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::sizes::storing_memory", "--ignored"])
        .env("REPLAY_TEST_MAKE", &path)
        .env("REPLAY_TEST_TEAM", s.team.id.to_string())
        .status()
        .unwrap();
    assert!(made.success());
    let mut file = std::io::BufReader::new(std::fs::File::open(path).unwrap());
    let before = status("VmRSS");
    let (mut count, mut done) = (0, false);
    while !done {
        let (mut records, mut size) = (vec![], 0);
        while size < 17 << 20 {
            let mut length = [0; 4];
            if file.read_exact(&mut length).is_err() {
                done = true;
                break;
            }
            let mut record = vec![0; u32::from_le_bytes(length) as usize];
            file.read_exact(&mut record).unwrap();
            size += record.len();
            records.push(Bytes::from(record));
        }
        count += records.len();
        s.context.log.append(Stream::Replay, records).await.unwrap();
        drain(
            &s.context,
            Settings {
                wait: Duration::ZERO,
                ..Settings::default()
            },
        )
        .await;
    }
    assert_eq!(s.rows().await.len(), count);
    println!(
        "{count} uploads in full batches of 16 MB: the process had {before} MB, and at most {} MB, \
        with 17 MB of the log in memory",
        status("VmHWM")
    );
}

/// The largest record that the log takes.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement"]
async fn largest_upload() {
    let s = setup().await;
    let text = "\0".repeat(9 << 20);
    let large = upload(
        &s.team,
        "s",
        &json!([{"type": 2, "timestamp": now(), "data": text}]),
    );
    s.append(&[large]).await;
    let size = s
        .log
        .read(Stream::Replay, 0, None, 1)
        .await
        .unwrap()
        .entries
        .len();
    assert_eq!(size, 1);
    std::fs::write("/proc/self/clear_refs", "5").unwrap();
    let (before, begin) = (status("VmRSS"), Instant::now());
    s.drain().await;
    println!(
        "one upload of 57 MB: {:?}, memory {before} MB and at most {} MB more",
        begin.elapsed(),
        status("VmHWM").saturating_sub(before)
    );
}

/// A million blocks: 10,000 recordings in 30 days, 100 uploads each, 40 uploads per file.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "measurement"]
async fn a_million_blocks() {
    let s = setup().await;
    let begin = Instant::now();
    let insert = s.context.clickhouse.statement(
        "INSERT INTO replay_blocks SELECT {team:Int64}, \
         lower(concat(leftPad(hex(intDiv(number, 100)), 8, '0'), '-0000-7000-8000-000000000000')), \
         generateUUIDv4(), 'w', concat('user-', toString(intDiv(number, 100) % 3000)), \
         now64(3) - toIntervalSecond(intDiv(number, 100) * 259) + toIntervalSecond(number % 100 * 3) AS at, \
         at + toIntervalMillisecond(2500), \
         concat('replay/', toString(toDate(at)), '/', toString(intDiv(number, 40))), number % 40 * 900, 900, \
         20, rand() % 3, rand() % 5, rand() % 40, rand() % 3, 0, rand() % 50 = 0, rand() % 2500, \
         concat('https://app.example.com/page/', toString(rand() % 50)), 'web', now() + INTERVAL 30 DAY, 1, 0 \
         FROM numbers(1000000)",
    );
    insert.param("team", s.team.id).execute().await.unwrap();
    println!("inserted after {:?}", begin.elapsed());
    let queries = [
        "?limit=50",
        "?date_from=all",
        "?date_from=-7d",
        "?date_from=all&order=duration",
        "?date_from=all&duration_min=60&active_seconds_min=30&console_errors_min=2",
        "?date_from=all&url=page%2F7",
        "?date_from=all&distinct_id=user-77",
        "?date_from=all&console_text=x",
        "?date_from=all&events=%5B%22paid%22%5D",
        "/00000005-0000-7000-8000-000000000000",
        "/00000005-0000-7000-8000-000000000000/blocks",
    ];
    for query in queries {
        let mut times = vec![];
        for _ in 0..7 {
            let begin = Instant::now();
            s.get(query).await;
            times.push(begin.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        println!("{:4.0} ms (most {:4.0})  {query}", times[3], times[6]);
    }
    let begin = Instant::now();
    let session = "00000005-0000-7000-8000-000000000000".to_owned();
    remove_rows(&s.context, s.team.id, &[session], None)
        .await
        .unwrap();
    println!("deleting one recording: {:?}", begin.elapsed());
    let noted = sqlx::query_scalar(
        "SELECT location FROM recording_files ORDER BY changed_at DESC, location LIMIT 200",
    );
    let noted: Vec<String> = noted.fetch_all(&s.context.postgres).await.unwrap();
    let count = noted.len();
    let begin = Instant::now();
    crate::store::used_ranges(&s.context, &noted).await.unwrap();
    println!("ranges in use of {count} files: {:?}", begin.elapsed());
    let clean = s
        .context
        .clickhouse
        .statement("SELECT count() FROM (SELECT DISTINCT location FROM replay_blocks)");
    let begin = Instant::now();
    clean.execute().await.unwrap();
    println!("names of all files in use: {:?}", begin.elapsed());
    let begin = Instant::now();
    let job = crate::jobs()
        .into_iter()
        .find(|job| job.kind() == "replay.expire")
        .unwrap();
    job.run(&s.context, json!({}), CancellationToken::new())
        .await
        .unwrap();
    println!("expiry with nothing to do: {:?}", begin.elapsed());
    let delete = s
        .context
        .clickhouse
        .statement("DELETE FROM replay_blocks WHERE team_id = {team:Int64}");
    delete.param("team", s.team.id).execute().await.unwrap();
}
