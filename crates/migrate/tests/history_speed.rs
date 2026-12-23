//! How long the copy of a large history takes, and what it costs both servers. Run it with
//! `tools/test/history-speed`. All data is made up.
#![allow(clippy::unwrap_used, clippy::print_stdout, clippy::cast_precision_loss)]

mod common;

use std::io::Write as _;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use app_core::clickhouse::{self as target, ClickHouse};
use app_core::config::Hidden;
use common::{Fixture, clickhouse};

fn env(name: &str) -> String {
    std::env::var(name).unwrap()
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |text| text.parse().unwrap())
}

fn docker(args: &[&str]) -> String {
    let out = Command::new("docker").args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Seconds of CPU that a container has used.
fn cpu(container: &str) -> f64 {
    let text = docker(&["exec", container, "cat", "/sys/fs/cgroup/cpu.stat"]);
    let used = text
        .lines()
        .find_map(|line| line.strip_prefix("usage_usec "));
    used.map_or(0.0, |used| used.parse::<f64>().unwrap() / 1e6)
}

fn size(container: &str) -> String {
    let text = docker(&["exec", container, "du", "-sm", "/var/lib/clickhouse"]);
    let megabytes = text.split_whitespace().next().unwrap_or("?").to_owned();
    format!("{megabytes} MB")
}

/// Like the events of a web page: 1.9 KB of properties and 0.4 KB of the person.
const EVENTS: &str = r#"
INSERT INTO sharded_events (uuid, event, properties, timestamp, team_id, distinct_id, elements_chain,
  created_at, person_id, person_created_at, person_properties, person_mode, _timestamp, inserted_at)
WITH {FROM} + number AS n, sipHash64(n) AS h, h % 400000 AS person,
  fromUnixTimestamp64Milli(toInt64({START} + intDiv(n * {SPAN}, {ALL}) * 1000), 'UTC') AS at,
  concat('01', substring(hex(sipHash128(intDiv(n, 40))), 1, 30)) AS session
SELECT toUUID(concat(substring(lower(hex(sipHash128(n))), 1, 8), '-', substring(hex(h), 1, 4), '-7', substring(hex(h), 5, 3), '-8', substring(hex(h), 8, 3), '-', leftPad(hex(n), 12, '0'))),
  if(at > {START_AI} AND h % 33 = 0, '$ai_generation', ['$pageview', '$pageview', '$autocapture', '$autocapture', '$autocapture', '$pageleave', 'signed up', 'project opened', '$web_vitals', 'export done'][1 + h % 10]) AS event,
  concat('{"$os":"Mac OS X","$os_version":"10.15.7","$browser":"Chrome","$device_type":"Desktop","$current_url":"https://app.example.test/projects/', toString(h % 50000), '/boards/', toString(h % 977), '?tab=', toString(h % 7),
    '","$host":"app.example.test","$pathname":"/projects/', toString(h % 50000), '","$browser_version":', toString(110 + h % 30), ',"$browser_language":"en-US","$screen_height":1080,"$screen_width":1920,"$viewport_height":', toString(700 + h % 300), ',"$viewport_width":1512',
    ',"$lib":"web","$lib_version":"1.2', toString(h % 90), '.0","$insert_id":"', substring(lower(hex(sipHash128(n, 1))), 1, 16), '","$time":', toString(toUnixTimestamp64Milli(at) / 1000), ',"distinct_id":"user-', toString(person), '","$device_id":"', lower(hex(sipHash128(person))),
    '","$ai_trace_id":"trace-', toString(intDiv(n, 100)), '","$session_id":"', session, '","$window_id":"', lower(hex(sipHash128(intDiv(n, 40), 2))), '","$referrer":"https://www.example.test/search","$referring_domain":"www.example.test","$initial_person_info":{"r":"$direct","u":"https://app.example.test/start?from=', toString(person % 991), '"}',
    ',"$active_feature_flags":["new-navigation","faster-boards","billing-v2","ai-assistant","weekly-report"],"$feature/new-navigation":true,"$feature/faster-boards":"test","$feature/billing-v2":true,"$feature/ai-assistant":"control","$feature/weekly-report":true',
    ',"$autocapture_disabled_server_side":false,"$web_vitals_enabled_server_side":true,"$exception_capture_enabled_server_side":true,"$dead_clicks_enabled_server_side":false,"$recording_status":"active","$sdk_debug_replay_internal_buffer_length":', toString(h % 40), ',"$sdk_debug_current_session_duration":', toString(h % 900000), ',"$sdk_debug_session_start":', toString(toUnixTimestamp64Milli(at) - h % 900000),
    ',"plan":"', ['free', 'pro', 'team'][1 + h % 3], '","note":"', lower(hex(sipHash128(n, 3))), lower(hex(sipHash128(n, 4))), lower(hex(sipHash128(n, 5))), '","token":"phc_made_up","$geoip_city_name":"Example","$geoip_country_code":"DE","$geoip_time_zone":"Europe/Berlin","$geoip_latitude":52.5,"$geoip_longitude":13.4,"$ip":"192.0.2.', toString(h % 250), '"}'),
  at, 1, concat('user-', toString(person)),
  if(event = '$autocapture', 'button.primary:attr__class="primary"nth-child="2"nth-of-type="1"text="Save";form.settings:nth-child="3"nth-of-type="1";main:nth-child="1"nth-of-type="1"', ''),
  at, toUUID(concat(substring(lower(hex(sipHash128(person, 7))), 1, 8), '-0000-4000-8000-', leftPad(hex(person), 12, '0'))), toDateTime64('2025-01-01 00:00:00', 3),
  concat('{"email":"user-', toString(person), '@customer.test","name":"User ', toString(person), '","plan":"pro","company":"Company ', toString(person % 9000), '","$initial_os":"Mac OS X","$initial_browser":"Chrome","$initial_referrer":"$direct","$initial_current_url":"https://app.example.test/start","$geoip_country_code":"DE","$geoip_city_name":"Example","seats":', toString(person % 50), ',"$creator_event_uuid":"', lower(hex(sipHash128(person, 9))), '"}'),
  'full', toDateTime(at), at
FROM numbers({COUNT}) SETTINGS {THREADS}, max_block_size = 8192, min_insert_block_size_rows = 50000, min_insert_block_size_bytes = 50000000, max_partitions_per_insert_block = 0
"#;

/// Prompt and answer of 6 KB each.
const TEXTS: &str = r"
INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, properties, trace_id, input, output_choices, _timestamp)
WITH randomPrintableASCII(4000) AS noise, replaceRegexpAll(noise, '[^a-zA-Z0-9 ]', ' ') AS text
SELECT uuid, event, timestamp, team_id, distinct_id, '{}', JSONExtractString(properties, '$ai_trace_id'),
  concat('[{\u0022role\u0022:\u0022user\u0022,\u0022content\u0022:\u0022', text, repeat('and the usual words ', 100), '\u0022}]'),
  concat('[{\u0022role\u0022:\u0022assistant\u0022,\u0022content\u0022:\u0022', reverse(text), repeat('with an answer to it ', 100), '\u0022}]'), _timestamp
FROM sharded_events WHERE event = '$ai_generation' AND team_id = 1 AND startsWith(distinct_id, 'user-')
";

/// Objects with 100 blocks each. Many recordings share them, as the content does not name
/// its recording. Returns the size of a block.
fn objects(folder: &std::path::Path) -> (usize, usize) {
    std::fs::create_dir_all(folder).unwrap();
    let mut random = 1_u64;
    let mut raw = 0;
    let mut block = |n: u64| {
        let mut text = String::new();
        for line in 0..120 {
            let time = 1_760_000_000_000 + n * 1000 + line * 40;
            let mut words = String::new();
            for _ in 0..160 {
                random = random
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                words.push_str(&format!("div class c{} ", random >> 50));
            }
            text.push_str(&format!(
                "[\"window-{}\",{{\"type\":3,\"timestamp\":{time},\"data\":{{\"source\":0,\"texts\":\"{words}\"}}}}]\n",
                n % 2
            ));
        }
        raw = text.len();
        snap::raw::Encoder::new()
            .compress_vec(text.as_bytes())
            .unwrap()
    };
    let first = block(0);
    // Of one size, so that the addresses can be computed.
    let size = first.len() + first.len() / 10;
    for object in 0..10_u64 {
        let file = folder.join(format!("{}-00000000000000aa", 1_760_000_000_000 + object));
        let mut file = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
        for n in 0..100 {
            let mut data = block(object * 100 + n);
            assert!(data.len() <= size);
            let length = u32::try_from(data.len()).unwrap();
            // The real length stands in the last bytes.
            data.resize(size, 0);
            file.write_all(&data).unwrap();
            lengths().lock().unwrap().push(length);
        }
    }
    (raw, size)
}

fn lengths() -> &'static std::sync::Mutex<Vec<u32>> {
    static LENGTHS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
    &LENGTHS
}

struct Sampled {
    seconds: f64,
    code: Option<i32>,
    memory: u64,
}

struct Bench {
    fixture: Fixture,
    old: String,
    new: String,
    analytics: String,
}

impl Bench {
    fn start(&self, args: &[&str], rate: Option<u64>) -> Child {
        let mut command = Command::new(&self.analytics);
        command.arg("migrate").args(args).env_clear();
        command.envs(self.fixture.environment.iter().cloned());
        if let Some(rate) = rate {
            command.env("MIGRATE_COPY_MB_PER_SECOND", rate.to_string());
        }
        let out = std::fs::File::create(format!("{}/out", env("STATE"))).unwrap();
        let error = out.try_clone().unwrap();
        command.stdin(Stdio::null()).stdout(out).stderr(error);
        command.spawn().unwrap()
    }

    /// Runs a command to its end, or interrupts it.
    fn sample(&self, args: &[&str], rate: Option<u64>, stop: Option<Duration>) -> Sampled {
        clickhouse(
            "default",
            "SYSTEM FLUSH LOGS; TRUNCATE TABLE IF EXISTS system.query_log",
        );
        let (old, new) = (cpu(&self.old), cpu(&self.new));
        let start = Instant::now();
        let mut child = self.start(args, rate);
        let status = format!("/proc/{}/status", child.id());
        let mut memory = 0;
        let mut told = false;
        let code = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status.code();
            }
            let text = std::fs::read_to_string(&status).unwrap_or_default();
            let peak = text.lines().find_map(|line| line.strip_prefix("VmHWM:"));
            let peak = peak.and_then(|text| text.trim().trim_end_matches(" kB").parse().ok());
            memory = memory.max(peak.unwrap_or(0));
            if !told && stop.is_some_and(|stop| start.elapsed() > stop) {
                told = true;
                let id = child.id().to_string();
                assert!(
                    Command::new("kill")
                        .args(["-INT", &id])
                        .status()
                        .unwrap()
                        .success()
                );
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        let seconds = start.elapsed().as_secs_f64();
        let sampled = Sampled {
            seconds,
            code,
            memory: memory / 1024,
        };
        let limit = rate.map_or("default limit".into(), |rate| format!("{rate} MB/s"));
        println!(
            "\n{args:?}, {limit}: {seconds:.0} s, exit {code:?}, memory of the program {} MB, \
             CPU of the old server {:.2} cores, of the new one {:.2}",
            sampled.memory,
            (cpu(&self.old) - old) / seconds,
            (cpu(&self.new) - new) / seconds,
        );
        clickhouse("default", "SYSTEM FLUSH LOGS");
        let load = clickhouse(
            "default",
            "SELECT count() AS queries, round(avg(query_duration_ms)) AS mean_ms, \
             quantile(0.95)(query_duration_ms) AS p95_ms, max(query_duration_ms) AS max_ms, \
             formatReadableSize(max(memory_usage)) AS most_memory, \
             formatReadableSize(sum(read_bytes)) AS read_bytes, \
             formatReadableSize(sum(result_bytes)) AS answers, \
             round(sum(ProfileEvents['OSCPUVirtualTimeMicroseconds']) / 1e6) AS cpu_seconds, \
             countIf(type != 'QueryFinish') AS failed \
             FROM system.query_log WHERE type != 'QueryStart' \
             AND log_comment = 'migrate (read only)' FORMAT Vertical",
        );
        println!("queries at the old server:\n{load}");
        sampled
    }

    fn tail(&self) {
        let text = std::fs::read_to_string(format!("{}/out", env("STATE"))).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        for line in &lines[lines.len().saturating_sub(12)..] {
            println!("  | {}", line.chars().take(200).collect::<String>());
        }
    }

    async fn written(&self, entity: &str) -> i64 {
        let sql =
            "SELECT coalesce(sum(rows_written), 0)::bigint FROM migration_units WHERE entity = $1";
        let sum = sqlx::query_scalar(sql).bind(entity);
        sum.fetch_one(&self.fixture.target).await.unwrap()
    }
}

/// Times of a small query on a server, every second, until told to stop.
fn probe(
    container: String,
    args: Vec<String>,
    stop: Arc<AtomicBool>,
) -> std::thread::JoinHandle<Vec<u128>> {
    std::thread::spawn(move || {
        let mut times = Vec::new();
        while !stop.load(Ordering::Relaxed) {
            let start = Instant::now();
            let all: Vec<&str> = ["exec", &container, "clickhouse-client"]
                .into_iter()
                .chain(args.iter().map(String::as_str))
                .collect();
            docker(&all);
            times.push(start.elapsed().as_millis());
            std::thread::sleep(Duration::from_secs(1));
        }
        times
    })
}

fn describe(name: &str, mut times: Vec<u128>) {
    times.sort_unstable();
    let at = |part: usize| times.get(times.len() * part / 100).copied().unwrap_or(0);
    println!(
        "{name}: median {} ms, 95% {} ms, {} times",
        at(50),
        at(95),
        times.len()
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes an hour: tools/test/history-speed"]
#[allow(clippy::too_many_lines)]
async fn measure() {
    let (events, recordings) = (number("EVENTS", 60_000_000), number("RECORDINGS", 50_000));
    let slow = Duration::from_secs(number("SLOW", 240));
    let mut fixture = Fixture::new("speed").await;
    let ours = ClickHouse::new(target::Config {
        url: env("CLICKHOUSE_URL"),
        database: env("CLICKHOUSE_DATABASE"),
        user: env("CLICKHOUSE_USER"),
        password: Hidden(env("CLICKHOUSE_PASSWORD")),
        read_only: false,
    })
    .unwrap();
    app_core::schema::migrate_clickhouse(&fixture.target, &ours)
        .await
        .unwrap();
    let state = env("STATE");
    fixture.set("SECRET_KEY", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
    fixture.set("DATA_DIR", &format!("{state}/data"));
    std::fs::create_dir_all(format!("{state}/data")).unwrap();
    fixture.set("MIGRATE_MIN_FREE_MEMORY_MB", "1");
    sqlx::raw_sql(
        "INSERT INTO organizations (id, name, slug) \
         VALUES ('00000000-0000-0000-0000-000000000001', 'Speed', 'speed'); \
         INSERT INTO projects (id, organization_id, name) \
         VALUES (1, '00000000-0000-0000-0000-000000000001', 'Speed'); \
         INSERT INTO teams (id, project_id, name, api_token) \
         VALUES (1, 1, 'One', 'phc_' || 'FixtureProjectTokenOne')",
    )
    .execute(&fixture.target)
    .await
    .unwrap();
    let name = fixture.name.clone();

    let start = Instant::now();
    let now = chrono::Utc::now();
    let first = (now - chrono::TimeDelta::days(364)).timestamp_millis();
    // A source with little memory cannot fill several blocks at once.
    let is_small = std::env::var("OLD_MEMORY").is_ok();
    let (part, threads) = if is_small {
        (200_000, "max_insert_threads = 1, max_threads = 1")
    } else {
        (2_000_000, "max_insert_threads = 2, max_threads = 4")
    };
    for from in (0..events).step_by(part) {
        let sql = EVENTS
            .replace("{FROM}", &from.to_string())
            .replace("{THREADS}", threads)
            .replace("{COUNT}", &(events - from).min(part as u64).to_string())
            .replace("{ALL}", &events.to_string())
            .replace("{SPAN}", &(363 * 86_400).to_string())
            .replace("{START_AI}", "now() - INTERVAL 30 DAY")
            .replace("{START}", &first.to_string());
        clickhouse(&name, &sql);
    }
    clickhouse(&name, TEXTS);
    println!("{events} events made in {} s", start.elapsed().as_secs());
    println!(
        "{}",
        clickhouse(
            &name,
            "SELECT table, count() AS parts, sum(rows), formatReadableSize(sum(bytes_on_disk)), \
         formatReadableSize(sum(data_uncompressed_bytes)) FROM system.parts \
         WHERE active AND database = currentDatabase() AND rows > 1000 GROUP BY table"
        )
    );
    println!(
        "{}",
        clickhouse(
            &name,
            "SELECT round(avg(length(properties))) AS properties, round(avg(length(person_properties))) \
         AS person, countIf(event = '$ai_generation') AS ai FROM sharded_events WHERE team_id = 1 FORMAT Vertical"
        )
    );

    let bench = Bench {
        old: env("OLD"),
        new: env("NEW"),
        analytics: env("ANALYTICS"),
        fixture,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let question = format!(
        "SELECT event, uniq(person_id) FROM {name}.sharded_events WHERE team_id = 1 \
         AND timestamp > now() - INTERVAL 7 DAY GROUP BY event FORMAT Null"
    );
    let on_old = [
        "-u",
        "posthog",
        "--password",
        common::PASSWORD,
        "-q",
        &question,
    ];
    let on_old: Vec<String> = on_old.iter().map(ToString::to_string).collect();
    // As the intake stores a batch.
    let insert = "INSERT INTO analytics.events (team_id, uuid, event, distinct_id, timestamp, version) \
         SELECT 999, generateUUIDv4(), 'probe', toString(number), now(), 1 FROM numbers(1000)";
    let on_new = ["--user", "analytics", "--password", "speed", "-q", insert];
    let on_new: Vec<String> = on_new.iter().map(ToString::to_string).collect();
    let during = |label: &str, run: &mut dyn FnMut()| {
        stop.store(false, Ordering::Relaxed);
        let probes = [
            probe(bench.old.clone(), on_old.clone(), stop.clone()),
            probe(bench.new.clone(), on_new.clone(), stop.clone()),
        ];
        run();
        stop.store(true, Ordering::Relaxed);
        let [old, new] = probes.map(|probe| probe.join().unwrap());
        describe(
            &format!("{label}: a question over 7 days at the old server"),
            old,
        );
        describe(&format!("{label}: an insert of 1,000 events here"), new);
    };
    during("before", &mut || {
        std::thread::sleep(Duration::from_secs(20))
    });

    let copy = ["copy", "--events"];
    let mut done = 0;
    let mut slow_run = 0.0;
    during("default limit", &mut || {
        slow_run = bench.sample(&copy, None, Some(slow)).seconds;
    });
    let written = bench.written("events").await;
    println!("{:.0} events per second", written as f64 / slow_run);
    done += written;
    let mut runs = 0;
    during("no limit", &mut || {
        // Interrupted once more, and then to the end.
        let stop = Duration::from_secs(60);
        assert_eq!(bench.sample(&copy, Some(4000), Some(stop)).code, Some(5));
        let rest = bench.sample(&copy, Some(4000), None);
        assert!([Some(0), Some(3), Some(4)].contains(&rest.code));
        slow_run = rest.seconds + 60.0;
        runs += 1;
    });
    bench.tail();
    let written = bench.written("events").await;
    println!(
        "{:.0} events per second",
        (written - done) as f64 / slow_run
    );
    println!(
        "disk of the new server {}, of the old one {}",
        size(&bench.new),
        size(&bench.old)
    );
    bench.sample(&["verify", "--events"], Some(4000), None);
    bench.tail();
    // Parts that were merged into others stay on the disk for some minutes.
    let parts: Vec<serde_json::Value> = ours
        .statement(
            "SELECT database = currentDatabase() AS is_ours, table, active, \
             toUInt32(count()) AS parts, toUInt32(sum(rows)) AS rows, \
             toUInt32(sum(bytes_on_disk) / 1000000) AS mb FROM system.parts \
             GROUP BY ALL HAVING mb > 5 ORDER BY mb DESC",
        )
        .rows()
        .await
        .unwrap();
    for part in parts {
        println!("disk here: {part}");
    }
    let columns: Vec<serde_json::Value> = ours
        .statement(
            "SELECT column, toUInt32(sum(column_bytes_on_disk) / 1000000) AS mb \
             FROM system.parts_columns WHERE active AND table = 'events' \
             AND database = currentDatabase() GROUP BY column ORDER BY mb DESC LIMIT 12",
        )
        .rows()
        .await
        .unwrap();
    println!("largest columns here: {columns:?}");
    let doubled: Vec<serde_json::Value> = ours
        .statement(
            "SELECT count() AS rows, uniqExact(uuid) AS ids, count(DISTINCT partition) AS months \
             FROM (SELECT uuid, _partition_id AS partition FROM events WHERE team_id = 1)",
        )
        .timeout(Duration::from_secs(300))
        .rows()
        .await
        .unwrap();
    println!("here: {doubled:?}");

    if recordings == 0 {
        return;
    }
    let store = format!("{state}/store");
    let folder = "session_recordings/30d";
    let (raw, size) = objects(&std::path::Path::new(&store).join("posthog").join(folder));
    let lengths = lengths().lock().unwrap().clone();
    let list: Vec<String> = lengths.iter().map(ToString::to_string).collect();
    println!(
        "blocks of {} KB, {} KB unpacked, 4 per recording",
        size / 1100,
        raw / 1024
    );
    clickhouse(
        &name,
        &format!(
            "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, \
         min_first_timestamp, max_last_timestamp, block_first_timestamps, block_last_timestamps, \
         block_urls, event_count, retention_period_days) \
         WITH [{}] AS lengths, now64(6) - toIntervalSecond(86400 + intDiv(number * 2400000, {recordings})) AS at, \
         arrayMap(i -> (number * 4 + i) % 1000, range(4)) AS blocks \
         SELECT concat('speed-', leftPad(toString(number), 9, '0')), 1, 'user-1', at, at + 60, \
         arrayMap(i -> at + i, range(4)), arrayMap(i -> at + i, range(4)), \
         arrayMap(b -> concat('s3://posthog/{folder}/', toString(1760000000000 + intDiv(b, 100)), \
         '-00000000000000aa?range=bytes=', toString((b % 100) * {size}), '-', \
         toString((b % 100) * {size} + lengths[b + 1] - 1)), blocks), 480, 90 FROM numbers({recordings})",
            list.join(",")
        ),
    );
    let mut bench = bench;
    bench.fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "speed");
    bench.fixture.set(
        "MIGRATE_SOURCE_STORE_3_ENDPOINT",
        &format!("file://{store}"),
    );
    let copy = ["copy", "--recordings"];
    let run = bench.sample(&copy, None, Some(slow / 2));
    let written = bench.written("recordings").await;
    println!("{:.1} recordings per second", written as f64 / run.seconds);
    let run = bench.sample(&copy, Some(4000), None);
    bench.tail();
    let all = bench.written("recordings").await;
    println!(
        "{:.1} recordings per second",
        (all - written) as f64 / run.seconds
    );
    println!("{}", {
        let out = Command::new("du")
            .args(["-sm", &format!("{state}/data")])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    });
}
