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
    app: String,
}

impl Bench {
    /// In a container, which ends the program if it needs more memory than its limit.
    fn start(&self, args: &[&str], rate: Option<u64>) -> Child {
        let mut settings = self.fixture.environment.clone();
        if let Some(rate) = rate {
            settings.push(("MIGRATE_COPY_MB_PER_SECOND".into(), rate.to_string()));
        }
        docker(&["rm", "-f", &self.app]);
        let (state, fixtures) = (env("STATE"), common::root().canonicalize().unwrap());
        let fixtures = fixtures.display();
        let mut command = Command::new("docker");
        command.args(["run", "--name", &self.app, "--label", "job=rewrite"]);
        command.args([
            "--network",
            "host",
            "--memory",
            "512m",
            "--memory-swap",
            "512m",
            "--cpus",
            "1",
            "--cpu-shares",
            "128",
        ]);
        command.args(["--user", &env("USER_ID"), "--entrypoint", "/analytics"]);
        command.args(["-v", &format!("{}:/analytics:ro", self.analytics)]);
        command.args(["-v", &format!("{state}:{state}")]);
        command.args(["-v", &format!("{fixtures}:{fixtures}:ro")]);
        for (name, value) in settings {
            // Only the name is an argument, which others can read.
            command.args(["-e", &name]).env(&name, value);
        }
        command.arg(env("APP_IMAGE")).arg("migrate").args(args);
        let out = std::fs::File::create(format!("{state}/out")).unwrap();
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
        let mut status = String::new();
        let mut memory = 0;
        let mut told = false;
        let code = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status.code();
            }
            if status.is_empty() {
                let id = docker(&["inspect", "-f", "{{.State.Pid}}", &self.app]);
                let id = id.trim().parse::<u32>().unwrap_or(0);
                if id > 0 {
                    status = format!("/proc/{id}/status");
                }
            }
            let text = std::fs::read_to_string(&status).unwrap_or_default();
            let peak = text.lines().find_map(|line| line.strip_prefix("VmHWM:"));
            let peak = peak.and_then(|text| text.trim().trim_end_matches(" kB").parse().ok());
            memory = memory.max(peak.unwrap_or(0));
            if !told && (is_stopped() || stop.is_some_and(|stop| start.elapsed() > stop)) {
                told = true;
                docker(&["kill", "-s", "INT", &self.app]);
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        // 137: it needed more memory than it may have.
        assert_ne!(
            code,
            Some(137),
            "{args:?} was ended after {memory} KB of memory"
        );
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
        let failed = clickhouse(
            "default",
            "SELECT exception_code AS code, count() AS queries, \
             formatReadableSize(max(memory_usage)) AS memory, \
             substring(any(exception), 1, 330) AS error, \
             substring(any(query), 1, 500) AS text FROM system.query_log \
             WHERE type NOT IN ('QueryStart', 'QueryFinish') \
             AND log_comment = 'migrate (read only)' \
             GROUP BY normalized_query_hash, code LIMIT 6 FORMAT Vertical",
        );
        if !failed.trim().is_empty() {
            println!("failed at the old server:\n{failed}");
        }
        // What these need depends on the data, and the server here is small.
        let ours = "SELECT exception_code AS code, formatReadableSize(max(memory_usage)) AS memory, \
                    count() AS queries, substring(any(query), 1, 220) AS text \
                    FROM system.query_log WHERE type != 'QueryStart' AND user = 'analytics' \
                    AND event_time > now() - INTERVAL {} SECOND \
                    GROUP BY normalized_query_hash, code ORDER BY code != 0 DESC, \
                    max(memory_usage) DESC LIMIT 6 FORMAT Vertical";
        let ours = ours.replace("{}", &format!("{}", seconds.ceil()));
        let client = [
            "exec",
            &self.new,
            "clickhouse-client",
            "--user",
            "analytics",
        ];
        let ask = |sql: &str| docker(&[&client[..], &["--password", "speed", "-q", sql]].concat());
        ask("SYSTEM FLUSH LOGS query_log");
        println!("largest queries at the new server:\n{}", ask(&ours));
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

/// Events as large as they can be: 40 with 8 MB of properties, and on one day in each of two
/// projects 50 AI events with a text of 24 MB. Each has a statement of its own, since the server holds a whole block in memory.
fn large(database: &str) {
    let columns = "uuid, event, properties, timestamp, team_id, distinct_id, created_at, \
                   person_id, person_mode, _timestamp, inserted_at";
    let rest = "'user-1', now(), generateUUIDv4(), 'full', now(), now()";
    for n in 10..50 {
        clickhouse(
            database,
            &format!(
                "INSERT INTO sharded_events ({columns}) SELECT \
                 toUUID('1a1a1a1a-0000-7000-8000-0000000000{n}'), 'large', '{{\"text\":\"' || \
                 repeat(toString(cityHash64({n})), 400000) || '\"}}', now() - INTERVAL 40 DAY, 1, {rest}"
            ),
        );
    }
    for n in 100..200 {
        let team = 1 + n % 2;
        let id = format!("toUUID('1b1b1b1b-0000-7000-8000-000000000{n}')");
        // Both rows need the same time.
        let at = format!("toDateTime64(today() - 5, 6, 'UTC') + {n}");
        clickhouse(
            database,
            &format!(
                "INSERT INTO sharded_events ({columns}) SELECT {id}, '$ai_generation', \
                 '{{\"$ai_trace_id\":\"large\"}}', {at}, {team}, {rest}; \
                 INSERT INTO sharded_ai_events (uuid, event, timestamp, team_id, distinct_id, \
                 properties, trace_id, input, _timestamp) SELECT {id}, '$ai_generation', {at}, {team}, \
                 'user-1', '{{}}', 'large', '\"' || \
                 repeat(repeat(toString(cityHash64({n})), 100), 12000) || '\"', now()"
            ),
        );
    }
}

/// `history-speed stop`: the owner needs the machine. What is running ends as at the end of a
/// part, and the same command goes on later.
fn is_stopped() -> bool {
    std::path::Path::new(&env("STATE")).join("stop").exists()
}

/// What earlier parts have done, in files of the folder of the run.
struct Parts {
    folder: std::path::PathBuf,
    until: Option<Instant>,
}

impl Parts {
    fn get(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.folder.join(name)).ok()
    }

    fn set(&self, name: &str, value: &str) {
        let next = self.folder.join("next");
        std::fs::write(&next, value).unwrap();
        std::fs::rename(next, self.folder.join(name)).unwrap();
    }

    fn number(&self, name: &str) -> u64 {
        self.get(name).map_or(0, |text| text.parse().unwrap())
    }

    /// Until this part has to end.
    fn left(&self) -> Duration {
        if is_stopped() {
            return Duration::ZERO;
        }
        self.until.map_or(Duration::from_secs(86_400), |until| {
            until.saturating_duration_since(Instant::now())
        })
    }

    /// Whether there is time for a step that cannot be interrupted.
    fn has(&self, minutes: u64) -> bool {
        let has = self.left() > Duration::from_secs(minutes * 60);
        if !has {
            println!(
                "PART ENDS: the next step needs {minutes} minutes. Run the same command again"
            );
        }
        has
    }
}

impl Bench {
    /// Copies until it is done or the part ends. Returns whether it is done.
    async fn copy_on(&self, parts: &Parts, what: &str, slow: Duration) -> bool {
        let copy = ["copy", &format!("--{what}")];
        let done = format!("{what}-copied");
        if parts.get(&done).is_some() {
            return true;
        }
        for (name, rate) in [("slow", None), ("fast", Some(4000))] {
            let name = format!("{what}-{name}");
            let is_slow = rate.is_none();
            let spent = parts.number(&name);
            let most = if is_slow {
                slow.saturating_sub(Duration::from_secs(spent))
            } else {
                // Interrupted at least once.
                Duration::from_secs(if spent == 0 { 60 } else { 86_400 })
            };
            let mut most = most;
            while !most.is_zero() {
                let time = most.min(parts.left());
                if parts.left() < Duration::from_secs(20) {
                    println!(
                        "PART ENDS: go on with the copy of {what}. Run the same command again"
                    );
                    return false;
                }
                let before = self.written(what).await;
                let run = self.sample(&copy, rate, Some(time));
                let written = self.written(what).await - before;
                println!("{:.1} {what} per second", written as f64 / run.seconds);
                parts.set(
                    &name,
                    &(parts.number(&name) + run.seconds as u64 + 1).to_string(),
                );
                self.disk();
                match run.code {
                    Some(5) => {}
                    Some(0 | 3 | 4) => {
                        self.tail();
                        parts.set(&done, "");
                        return true;
                    }
                    code => {
                        self.tail();
                        panic!("{copy:?} ended with {code:?}");
                    }
                }
                most = if is_slow {
                    most.saturating_sub(time)
                } else {
                    Duration::from_secs(86_400)
                };
            }
        }
        false
    }

    /// Fails before the disk of a shared machine is full.
    fn disk(&self) {
        let megabytes = |text: &str| -> u64 {
            let first = text.split_whitespace().next().unwrap_or("0");
            first.parse().unwrap_or(0)
        };
        let files = Command::new("du")
            .args(["-sm", &env("STATE")])
            .output()
            .unwrap();
        let sizes = [
            megabytes(&size(&self.old)),
            megabytes(&size(&self.new)),
            megabytes(&String::from_utf8_lossy(&files.stdout)),
        ];
        let sum: u64 = sizes.iter().sum();
        println!(
            "disk: source {} MB, target {} MB, files {} MB",
            sizes[0], sizes[1], sizes[2]
        );
        assert!(
            sum < number("MOST_DISK_MB", 60_000),
            "{sum} MB of disk are used"
        );
    }
}

/// An empty instance on the server of the script, and the settings to copy into it.
async fn open(is_new: bool) -> (std::mem::ManuallyDrop<Fixture>, ClickHouse) {
    let state = env("STATE");
    // The script removes the databases when all is done, not a part that ends or fails.
    let mut fixture = std::mem::ManuallyDrop::new(Fixture::open("speed", is_new).await);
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
    fixture.set("SECRET_KEY", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=");
    fixture.set("DATA_DIR", &format!("{state}/data"));
    std::fs::create_dir_all(format!("{state}/data")).unwrap();
    fixture.set("MIGRATE_MIN_FREE_MEMORY_MB", "1");
    if is_new {
        sqlx::raw_sql(
            "INSERT INTO organizations (id, name, slug) \
         VALUES ('00000000-0000-0000-0000-000000000001', 'Speed', 'speed'); \
         INSERT INTO projects (id, organization_id, name) \
         VALUES (1, '00000000-0000-0000-0000-000000000001', 'Speed'); \
         INSERT INTO teams (id, project_id, name, api_token) \
         VALUES (1, 1, 'One', 'phc_' || 'FixtureProjectTokenOne'), \
         (2, 1, 'Two', 'OldFixtureTokenWithoutAnyPrefixAtAll000000')",
        )
        .execute(&fixture.target)
        .await
        .unwrap();
    }
    (fixture, ours)
}

/// By month: events, and a sum over their ids. The same on both sides if each event of the
/// source is here once.
fn sums(from: &str) -> String {
    format!(
        "SELECT toString(toYYYYMM(timestamp, 'UTC')) AS month, toString(count()) AS events, \
         toString(sum(cityHash64(toString(uuid)))) AS ids FROM {from} \
         AND startsWith(distinct_id, 'user-') GROUP BY month ORDER BY month"
    )
}

#[derive(serde::Deserialize, Debug, PartialEq)]
struct Month {
    month: String,
    events: String,
    ids: String,
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes an hour: tools/test/history-speed"]
#[allow(clippy::too_many_lines)]
async fn measure() {
    let (events, recordings) = (number("EVENTS", 60_000_000), number("RECORDINGS", 50_000));
    let slow = Duration::from_secs(number("SLOW", 240));
    let state = env("STATE");
    let start = Instant::now();
    let minutes = std::env::var("PART_MINUTES").ok();
    let minutes = minutes.map(|text| Duration::from_secs(text.parse::<u64>().unwrap() * 60));
    let parts = Parts {
        folder: state.clone().into(),
        until: minutes.map(|minutes| start + minutes),
    };
    let is_new = parts.get("started").is_none();
    let (fixture, ours) = open(is_new).await;
    if is_new {
        let now = chrono::Utc::now();
        let first = now - chrono::TimeDelta::days(364);
        parts.set("started", &first.timestamp_millis().to_string());
    }
    let name = fixture.name.clone();
    let first = parts.get("started").unwrap();
    // A source with little memory cannot fill several blocks at once.
    let is_small = std::env::var("OLD_MEMORY").is_ok();
    let (part, threads) = if is_small {
        (200_000, "max_insert_threads = 1, max_threads = 1")
    } else {
        (2_000_000, "max_insert_threads = 2, max_threads = 4")
    };
    let start = Instant::now();
    let made = parts.number("made");
    for from in (made..events).step_by(part) {
        if !parts.has(2) {
            println!("{from} events made");
            return;
        }
        let sql = EVENTS
            .replace("{FROM}", &from.to_string())
            .replace("{THREADS}", threads)
            .replace("{COUNT}", &(events - from).min(part as u64).to_string())
            .replace("{ALL}", &events.to_string())
            .replace("{SPAN}", &(363 * 86_400).to_string())
            .replace("{START_AI}", "now() - INTERVAL 30 DAY")
            .replace("{START}", &first);
        clickhouse(&name, &sql);
        parts.set("made", &(from + part as u64).min(events).to_string());
    }
    if made < events {
        println!(
            "{} events made in {} s",
            events - made,
            start.elapsed().as_secs()
        );
    }
    if parts.get("texts").is_none() {
        if !parts.has(events / 10_000_000 + 2) {
            return;
        }
        let limits = if is_small {
            ", max_block_size = 1000"
        } else {
            ""
        };
        clickhouse(&name, &format!("{TEXTS} SETTINGS {threads}{limits}"));
        parts.set("texts", "");
    }
    if parts.get("large").is_none() {
        large(&name);
        parts.set("large", "");
    }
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
            "SELECT round(avg(length(properties))) AS average, round(avg(length(person_properties))) \
         AS person, countIf(event = '$ai_generation') AS ai, max(length(properties)) AS longest FROM sharded_events WHERE team_id = 1 \
         FORMAT Vertical SETTINGS max_threads = 1, max_block_size = 1000"
        )
    );

    let bench = Bench {
        old: env("OLD"),
        new: env("NEW"),
        analytics: env("ANALYTICS"),
        app: env("APP"),
        fixture: std::mem::ManuallyDrop::into_inner(fixture),
    };
    let mut bench = std::mem::ManuallyDrop::new(bench);
    bench.disk();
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
    let probes = || {
        stop.store(false, Ordering::Relaxed);
        [
            probe(bench.old.clone(), on_old.clone(), stop.clone()),
            probe(bench.new.clone(), on_new.clone(), stop.clone()),
        ]
    };
    let end = |label: &str, probes: [std::thread::JoinHandle<Vec<u128>>; 2]| {
        stop.store(true, Ordering::Relaxed);
        let [old, new] = probes.map(|probe| probe.join().unwrap());
        describe(
            &format!("{label}: a question over 7 days at the old server"),
            old,
        );
        describe(&format!("{label}: an insert of 1,000 events here"), new);
    };
    if parts.get("events-copied").is_none() {
        let running = probes();
        std::thread::sleep(Duration::from_secs(20));
        end("before", running);
        let running = probes();
        let is_done = bench.copy_on(&parts, "events", slow).await;
        end("during the copy", running);
        if !is_done {
            return;
        }
    }
    if parts.get("events-verified").is_none() {
        if !parts.has(events / 5_000_000 + 3) {
            return;
        }
        let verified = bench.sample(&["verify", "--events"], Some(4000), None);
        bench.tail();
        if verified.code == Some(5) {
            return;
        }
        assert_ne!(verified.code, Some(1), "the comparison failed");
        parts.set("events-verified", "");
    }
    // Parts that were merged into others stay on the disk for some minutes.
    let on_disk: Vec<serde_json::Value> = ours
        .statement(
            "SELECT database = currentDatabase() AS is_ours, table, active, \
             toUInt32(count()) AS parts, toUInt32(sum(rows)) AS rows, \
             toUInt32(sum(bytes_on_disk) / 1000000) AS mb FROM system.parts \
             GROUP BY ALL HAVING mb > 5 ORDER BY mb DESC",
        )
        .rows()
        .await
        .unwrap();
    for part in on_disk {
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
    let there = clickhouse(
        &name,
        &format!(
            "{} FORMAT JSONEachRow",
            sums("sharded_events WHERE team_id = 1")
        ),
    );
    let there = there
        .lines()
        .map(|line| serde_json::from_str(line).unwrap());
    let there: Vec<Month> = there.collect();
    let here = format!(
        "{} SETTINGS do_not_merge_across_partitions_select_final = 1, max_threads = 2",
        sums("events FINAL WHERE team_id = 1")
    );
    let here = ours.statement(&here).timeout(Duration::from_secs(900));
    let here: Vec<Month> = here.rows().await.unwrap();
    let count = |months: &[Month]| -> u64 {
        months
            .iter()
            .map(|month| month.events.parse::<u64>().unwrap())
            .sum()
    };
    println!(
        "events at the source {}, here {}",
        count(&there),
        count(&here)
    );
    assert_eq!(there, here, "not the same events");

    if recordings == 0 {
        parts.set("finished", "");
        return;
    }
    let store = format!("{state}/store");
    let folder = "session_recordings/30d";
    if parts.get("recordings-made").is_none() {
        if !parts.has(5) {
            return;
        }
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
        // One recording with 1,000 blocks, about 300 MB unpacked.
        clickhouse(
            &name,
            "INSERT INTO sharded_session_replay_events (session_id, team_id, distinct_id, \
             min_first_timestamp, max_last_timestamp, block_first_timestamps, \
             block_last_timestamps, block_urls, event_count, retention_period_days) \
             SELECT 'large', 1, 'user-1', now() - 90000, now() - 86400, \
             arrayMap(x -> now64(6), urls), arrayMap(x -> now64(6), urls), \
             arrayDistinct(arrayFlatten(groupArray(block_urls))) AS urls, 120000, 90 \
             FROM sharded_session_replay_events WHERE startsWith(session_id, 'speed-0000')",
        );
        parts.set("recordings-made", "");
    }
    bench.fixture.set("MIGRATE_SOURCE_STORE_3_NAME", "speed");
    bench.fixture.set(
        "MIGRATE_SOURCE_STORE_3_ENDPOINT",
        &format!("file://{store}"),
    );
    if !bench.copy_on(&parts, "recordings", slow / 2).await {
        return;
    }
    if !parts.has(recordings / 1000 + 2) {
        return;
    }
    let verified = bench.sample(&["verify", "--recordings"], Some(4000), None);
    bench.tail();
    if verified.code == Some(5) {
        return;
    }
    assert_ne!(verified.code, Some(1), "the comparison failed");
    let sql = "SELECT toString(uniqExact(session_id)) AS sessions, toString(count()) AS blocks, \
               toString(countIf(session_id = 'large')) AS of_large FROM replay_blocks FINAL \
               WHERE team_id = 1 AND (session_id = 'large' OR startsWith(session_id, 'speed-'))";
    let found: Vec<serde_json::Value> = ours.statement(sql).rows().await.unwrap();
    println!("recordings here: {found:?}");
    assert_eq!(found[0]["sessions"], (recordings + 1).to_string());
    bench.disk();
    parts.set("finished", "");
}

/// As the tables of PostHog, less what is computed. A line is about 1 KB with its attributes.
const LOGS: &str = r#"
CREATE TABLE IF NOT EXISTS logs34 (time_bucket DateTime MATERIALIZED toStartOfDay(timestamp), uuid String,
  team_id Int32, trace_id String, span_id String, trace_flags Int32, timestamp DateTime64(6),
  observed_timestamp DateTime64(6), body String, severity_text LowCardinality(String),
  severity_number Int32, service_name LowCardinality(String),
  resource_attributes Map(LowCardinality(String), String), instrumentation_scope String,
  event_name String, attributes_map_str Map(LowCardinality(String), String),
  original_expiry_timestamp DateTime64(6))
  ENGINE = MergeTree ORDER BY (team_id, time_bucket, service_name, timestamp);
INSERT INTO logs34 (uuid, team_id, trace_id, span_id, trace_flags, timestamp, observed_timestamp, body,
  severity_text, severity_number, service_name, resource_attributes, instrumentation_scope,
  attributes_map_str)
WITH {FROM} + number AS n, sipHash64(n) AS h,
  toDateTime64(today() - 12, 6, 'UTC') + toIntervalMillisecond(intDiv(n * 1000000000, {ALL})) AS at
SELECT toString(generateUUIDv7(n)), 1, base64Encode(unhex(hex(sipHash128(intDiv(n, 8))))),
  base64Encode(unhex(hex(h))), 1, at, at + toIntervalMillisecond(h % 3000),
  concat('Request ', toString(h % 1000000), ' of user ', toString(h % 40000), ' to /api/orders/',
    toString(h % 9999), ' took ', toString(h % 900), ' ms, ', hex(sipHash128(n)), ' ', hex(sipHash128(n + 1))),
  ['info', 'info', 'info', 'debug', 'warn', 'error'][h % 6 + 1], 9,
  concat('service-', toString(h % 12)),
  map('service.name', concat('service-', toString(h % 12)), 'service.version', '1.20.3',
    'host.name', concat('node-', toString(h % 30), '.example.test'), 'k8s.namespace.name', 'production',
    'k8s.pod.name', concat('pod-', toString(h % 90)), 'telemetry.sdk.language', 'nodejs'), 'http@1.2.0',
  map('http.method__str', 'POST', 'http.route__str', '/api/orders/:id', 'http.status_code__str', toString(200 + h % 5),
    'user.id__str', toString(h % 40000), 'request.id__str', hex(sipHash128(n, 'request')),
    'duration_ms__str', toString(h % 900), 'net.peer.ip__str', IPv4NumToString(toUInt32(h % 4000000000)),
    'user_agent__str', 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0')
FROM numbers({COUNT}) SETTINGS max_insert_threads = 2, max_threads = 4;
"#;

#[derive(serde::Deserialize, Debug, PartialEq)]
struct Lines {
    day: String,
    logs: String,
    ids: String,
}

/// `LOGS=20000000 tools/test/history-speed`: the same for lines of logs.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes long: LOGS=20000000 tools/test/history-speed"]
async fn measure_logs() {
    const PART: u64 = 1_000_000;
    let lines = number("LOGS", 20_000_000);
    let (fixture, ours) = open(true).await;
    let name = fixture.name.clone();
    let start = Instant::now();
    for from in (0..lines).step_by(PART as usize) {
        let sql = LOGS
            .replace("{FROM}", &from.to_string())
            .replace("{ALL}", &lines.to_string())
            .replace("{COUNT}", &(lines - from).min(PART).to_string());
        clickhouse(&name, &sql);
    }
    println!("{lines} logs made in {} s", start.elapsed().as_secs());
    println!(
        "{}",
        clickhouse(
            &name,
            "SELECT sum(rows), formatReadableSize(sum(bytes_on_disk)), \
             formatReadableSize(sum(data_uncompressed_bytes)) FROM system.parts \
             WHERE active AND database = currentDatabase() AND table = 'logs34'"
        )
    );
    let bench = Bench {
        old: env("OLD"),
        new: env("NEW"),
        analytics: env("ANALYTICS"),
        app: env("APP"),
        fixture: std::mem::ManuallyDrop::into_inner(fixture),
    };
    let bench = std::mem::ManuallyDrop::new(bench);
    let parts = Parts {
        folder: env("STATE").into(),
        until: None,
    };
    let slow = Duration::from_secs(number("SLOW", 240));
    assert!(bench.copy_on(&parts, "logs", slow).await);
    // Nothing is left to do.
    bench.sample(&["copy", "--logs"], Some(4000), None);
    bench.sample(&["verify", "--logs"], Some(4000), None);
    bench.tail();
    let on_disk: Vec<serde_json::Value> = ours
        .statement(
            "SELECT table, active, toUInt32(count()) AS parts, toUInt32(sum(rows)) AS rows, \
             toUInt32(sum(bytes_on_disk) / 1000000) AS mb FROM system.parts \
             WHERE database = currentDatabase() GROUP BY ALL HAVING mb > 1 ORDER BY mb DESC",
        )
        .rows()
        .await
        .unwrap();
    for part in on_disk {
        println!("disk here: {part}");
    }
    let sums = |from: &str| {
        format!(
            "SELECT toString(toDate(timestamp, 'UTC')) AS day, toString(count()) AS logs, \
             toString(sum(cityHash64(toString(uuid)))) AS ids FROM {from} \
             WHERE team_id = 1 GROUP BY day ORDER BY day"
        )
    };
    let there = clickhouse(&name, &format!("{} FORMAT JSONEachRow", sums("logs34")));
    let there = there
        .lines()
        .map(|line| serde_json::from_str(line).unwrap());
    let there: Vec<Lines> = there.collect();
    let here = sums("logs");
    let here = ours.statement(&here).timeout(Duration::from_secs(900));
    let here: Vec<Lines> = here.rows().await.unwrap();
    println!("days: {}, the first: {:?}", here.len(), here.first());
    assert_eq!(there, here, "not the same logs");
    bench.disk();
}
