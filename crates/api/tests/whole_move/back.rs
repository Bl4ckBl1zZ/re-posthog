//! The step `back`: the clients go from the old instance to the new one, back, and nothing is
//! lost. It begins after `finish`, so its cutover is one that comes after a rollback.
//!
//! The clients know one address, a proxy that is switched like a load balancer or DNS would be.
//! Both servers run while it is switched, and for some seconds both get requests, so no request
//! may fail. Only at the end nobody answers for a moment. The clients send in the form of
//! posthog-js and posthog-node, and try again like them.

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::body::{Body, Bytes, to_bytes};
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::Response;
use flate2::Compression;
use flate2::write::GzEncoder;
use tokio::task::JoinSet;

use super::*;

const PAUSE: &str = "in the pause";

/// The one address of the clients.
struct Address {
    /// In turns. Empty: nobody answers there.
    targets: Mutex<Vec<String>>,
    turn: AtomicUsize,
    http: Client,
    /// For the count of answers.
    phase: Mutex<&'static str>,
}

async fn pass(State(address): State<Arc<Address>>, request: Request) -> Response {
    let bad = |status: u16| {
        let status = StatusCode::from_u16(status).unwrap();
        Response::builder()
            .status(status)
            .body(Body::empty())
            .unwrap()
    };
    let targets = address.targets.lock().unwrap().clone();
    if targets.is_empty() {
        return bad(502);
    }
    let target = &targets[address.turn.fetch_add(1, Ordering::Relaxed) % targets.len()];
    let (parts, body) = request.into_parts();
    let Ok(body) = to_bytes(body, 64 << 20).await else {
        return bad(400);
    };
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    let mut forward = address
        .http
        .request(parts.method, format!("{target}{path}"));
    for name in ["content-type", "content-encoding"] {
        if let Some(value) = parts.headers.get(name) {
            forward = forward.header(name, value);
        }
    }
    let Ok(answer) = forward.body(body).send().await else {
        return bad(502);
    };
    let mut response = Response::builder().status(answer.status());
    if let Some(wait) = answer.headers().get("retry-after") {
        response = response.header("retry-after", wait);
    }
    let body = answer.bytes().await.unwrap_or_default();
    response.body(Body::from(body)).unwrap()
}

/// What the clients know at the end.
#[derive(Default)]
struct Told {
    /// Events with an answer that they were taken.
    accepted: BTreeSet<Uuid>,
    /// Events that the client has given up.
    lost: BTreeSet<Uuid>,
    /// Snapshots of the recording that were taken.
    snapshots: u64,
    lost_snapshots: u64,
    /// Requests that were taken only at another try.
    late: u64,
    /// By client, phase and status.
    answers: BTreeMap<(&'static str, &'static str, u16), u64>,
}

struct Clients {
    url: String,
    token: String,
    /// In each event.
    run: Uuid,
    session: String,
    address: Arc<Address>,
    told: Mutex<Told>,
    stop: AtomicBool,
}

/// One request, with the events in it or the number of its snapshots.
struct Sending {
    kind: &'static str,
    path: &'static str,
    body: Bytes,
    events: Vec<Uuid>,
    snapshots: u64,
}

fn gzip(value: &Value) -> Bytes {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(value.to_string().as_bytes()).unwrap();
    encoder.finish().unwrap().into()
}

impl Clients {
    /// When the client tries again after the attempt with this number, or None if it gives up.
    /// See docs/compat/sdk/client-behaviour.md.
    fn again(kind: &str, attempt: u32, wait: Option<u64>) -> Option<Duration> {
        match kind {
            "posthog-node" if attempt < 4 => Some(wait.map_or_else(
                || Duration::from_millis(100 << (attempt - 1)),
                Duration::from_secs,
            )),
            "posthog-node" => None,
            _ if attempt <= 10 => Some(Duration::from_secs(3 << (attempt - 1))),
            _ => None,
        }
    }

    async fn send(self: Arc<Self>, sending: Sending) {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let phase = *self.address.phase.lock().unwrap();
            let request = Client::new()
                .post(format!("{}{}", self.url, sending.path))
                .header("content-type", "application/json");
            // posthog-js says it in the query.
            let request = if sending.path.contains("compression") {
                request
            } else {
                request.header("content-encoding", "gzip")
            };
            let answer = request.body(sending.body.clone()).send().await;
            let status = answer.as_ref().map_or(0, |answer| answer.status().as_u16());
            let wait = answer.ok().and_then(|answer| {
                let wait = answer.headers().get("retry-after")?;
                wait.to_str().ok()?.parse().ok()
            });
            let is_taken = (200..300).contains(&status);
            let next = Self::again(sending.kind, attempt, wait);
            {
                let mut told = self.told.lock().unwrap();
                *told
                    .answers
                    .entry((sending.kind, phase, status))
                    .or_default() += 1;
                if is_taken {
                    told.accepted.extend(&sending.events);
                    told.snapshots += sending.snapshots;
                    told.late += u64::from(attempt > 1);
                    return;
                }
                if next.is_none() || (1..500).contains(&status) {
                    told.lost.extend(&sending.events);
                    told.lost_snapshots += sending.snapshots;
                    return;
                }
            }
            tokio::time::sleep(next.unwrap()).await;
        }
    }

    fn event(&self, name: &str, person: &str, more: Value) -> Value {
        let mut properties = json!({"run": self.run});
        let more = more.as_object().cloned().unwrap_or_default();
        properties.as_object_mut().unwrap().extend(more);
        event(name, person, properties)
    }

    fn node(&self, events: &[Value]) -> Sending {
        Sending {
            kind: "posthog-node",
            path: "/batch/",
            body: gzip(&json!({"api_key": self.token, "batch": events})),
            events: ids(events),
            snapshots: 0,
        }
    }

    fn js(&self, events: Vec<Value>) -> Sending {
        let ids = ids(&events);
        let events: Vec<Value> = events
            .into_iter()
            .map(|mut event| {
                let id = event["distinct_id"].take();
                event["properties"]["token"] = json!(self.token);
                event["properties"]["distinct_id"] = id;
                event.as_object_mut().unwrap().remove("distinct_id");
                event
            })
            .collect();
        Sending {
            kind: "posthog-js",
            path: "/e/?ip=1&compression=gzip-js",
            body: gzip(&json!(events)),
            events: ids,
            snapshots: 0,
        }
    }

    fn recording(&self, session: &str, number: i64) -> Sending {
        let at = chrono::Utc::now().timestamp_millis();
        let snapshot = json!({"type": 3, "timestamp": at,
            "data": {"source": 2, "type": 2, "id": 6, "x": number, "y": 5}});
        let body = json!([{"event": "$snapshot", "uuid": Uuid::now_v7(), "properties": {
            "token": self.token, "distinct_id": "watched", "$session_id": session,
            "$window_id": session, "$snapshot_source": "web", "$snapshot_bytes": 100,
            "$snapshot_data": [snapshot]}}]);
        Sending {
            kind: "posthog-js",
            path: "/s/?compression=gzip-js",
            body: gzip(&body),
            events: Vec::new(),
            snapshots: 1,
        }
    }

    /// Numbered events and one recording, without a break until `stop`. Ends when each
    /// request has its last answer.
    async fn stream(self: Arc<Self>) {
        let mut open = JoinSet::new();
        let mut number = 0;
        for tick in 0_i64.. {
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            let mut next = |person: &str| {
                number += 1;
                self.event("step", person, json!({"number": number}))
            };
            let node: Vec<Value> = (0..5).map(|n| next(&format!("server-{n}"))).collect();
            open.spawn(self.clone().send(self.node(&node)));
            if tick % 2 == 0 {
                let js = vec![next("browser-1"), next("browser-2")];
                open.spawn(self.clone().send(self.js(js)));
                let part = self.recording(&self.session, tick);
                open.spawn(self.clone().send(part));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        while let Some(done) = open.join_next().await {
            done.unwrap();
        }
    }

    /// Switches the address while both servers run: with DNS some clients still use the old
    /// address for a while.
    async fn switch(&self, to: &str, phase: &'static str) {
        *self.address.phase.lock().unwrap() = "while both were used";
        self.address.targets.lock().unwrap().push(to.to_owned());
        tokio::time::sleep(Duration::from_secs(5)).await;
        *self.address.targets.lock().unwrap() = vec![to.to_owned()];
        *self.address.phase.lock().unwrap() = phase;
    }

    /// Nobody answers for a moment, which an operator should not let happen.
    async fn pause(&self, time: Duration) {
        let phase = std::mem::replace(&mut *self.address.phase.lock().unwrap(), PAUSE);
        // Requests that began before.
        tokio::time::sleep(Duration::from_secs(1)).await;
        let targets = std::mem::take(&mut *self.address.targets.lock().unwrap());
        tokio::time::sleep(time).await;
        *self.address.targets.lock().unwrap() = targets;
        *self.address.phase.lock().unwrap() = phase;
    }
}

fn ids(events: &[Value]) -> Vec<Uuid> {
    let ids = events.iter().map(|event| event["uuid"].as_str().unwrap());
    ids.map(|id| id.parse().unwrap()).collect()
}

fn some(ids: &BTreeSet<Uuid>) -> Vec<&Uuid> {
    ids.iter().take(5).collect()
}

/// Uuids, and how often each is there.
async fn stored(client: &ClickHouse, sql: &str) -> BTreeMap<Uuid, u64> {
    #[derive(Deserialize)]
    struct Row {
        uuid: Uuid,
        count: u64,
    }
    let rows = client.statement(sql).rows::<Row>().await.unwrap();
    rows.into_iter().map(|row| (row.uuid, row.count)).collect()
}

/// Of `rollback --list`: the uuids of events, and the sessions.
fn listed(path: &std::path::Path) -> (BTreeSet<Uuid>, BTreeSet<String>) {
    let text = std::fs::read_to_string(path).unwrap();
    let (mut events, mut recordings) = (BTreeSet::new(), BTreeSet::new());
    for line in text.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts[0] == "event" {
            events.insert(parts[2].parse().unwrap());
        } else {
            recordings.insert(parts[2].to_owned());
        }
    }
    (events, recordings)
}

impl World {
    /// Events of this run at the old instance, with their number.
    async fn at_old(&self, run: Uuid) -> BTreeMap<Uuid, u64> {
        let sql = format!(
            "SELECT uuid, count() AS count FROM sharded_events \
             WHERE JSONExtractString(properties, 'run') = '{run}' GROUP BY uuid"
        );
        stored(&self.source, &sql).await
    }

    /// Fails with both numbers and some uuids unless exactly these are at the old instance,
    /// each once.
    async fn all_at_old(&self, what: &str, run: Uuid, want: &BTreeSet<Uuid>) {
        let mut there = BTreeMap::new();
        for _ in 0..180 {
            there = self.at_old(run).await;
            if want.iter().all(|id| there.contains_key(id)) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let known: BTreeSet<Uuid> = there.keys().copied().collect();
        let missing: BTreeSet<Uuid> = want.difference(&known).copied().collect();
        let more: BTreeSet<Uuid> = known.difference(want).copied().collect();
        let doubled = there.iter().filter(|(_, count)| **count > 1);
        let doubled: BTreeSet<Uuid> = doubled.map(|(id, _)| *id).collect();
        println!(
            "{what}: {} accepted, {} at the old instance, {} missing, {} doubled, {} that no \
             client got an answer for",
            want.len(),
            known.len(),
            missing.len(),
            doubled.len(),
            more.len()
        );
        assert!(
            missing.is_empty() && doubled.is_empty(),
            "{what}: {} accepted, {} there. Missing: {:?}. Doubled: {:?}",
            want.len(),
            known.len(),
            some(&missing),
            some(&doubled)
        );
    }

    /// With events all the time some are always on their way. The cutover waits for these by
    /// itself, so nobody accepts them.
    fn note(&self, found: &[String]) {
        let stays = blockers(found).into_iter();
        let stays = stays.filter(|text| !app_migrate::history::says_early(text));
        self.blockers.lock().unwrap().extend(stays.cloned());
    }

    async fn accept_what_stays(&self, environment: &[(String, String)]) {
        let open: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, severity || ' ' || entity || ' [' || item || '] ' || reason \
             FROM migration_findings WHERE severity <> 'info' AND accepted_at IS NULL",
        )
        .fetch_all(&self.target)
        .await
        .unwrap();
        let stays = open.into_iter();
        let stays = stays.filter(|(_, text)| !app_migrate::history::says_early(text));
        let (ids, texts): (Vec<i64>, Vec<String>) = stays.unzip();
        let texts: Vec<String> = blockers(&texts).into_iter().cloned().collect();
        let unexpected = unexpected(self.is_real, "back", &texts);
        assert!(
            unexpected.is_empty(),
            "nobody expects these: {unexpected:#?}"
        );
        if !ids.is_empty() {
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            let mut args = vec!["accept"];
            args.extend(ids.iter().map(String::as_str));
            assert_eq!(command(environment, &args).await.0, 0);
        }
    }

    /// Asks our API with the key that both instances know.
    async fn ask_ours(&self, url: &str, path: &str, body: Value) {
        let key = "MIGRATE_SOURCE_API_KEY";
        let mut settings = self.environment.iter();
        let key = &settings.find(|(name, _)| name == key).unwrap().1;
        let request = Client::new().post(format!("{url}/api/projects/{path}"));
        let answer = request.bearer_auth(key).json(&body).send().await.unwrap();
        let status = answer.status();
        assert!(status.is_success(), "{path}: {status}");
    }

    /// Runs `rollback` and checks what it lists against both databases.
    async fn only_here(
        &self,
        environment: &[(String, String)],
    ) -> (u8, String, BTreeSet<Uuid>, BTreeSet<String>) {
        let file = self.dir.join("only-here.tsv");
        let args = ["rollback", "--list", file.to_str().unwrap()];
        let (code, out, _) = command(environment, &args).await;
        let (events, recordings) = listed(&file);
        assert_eq!(
            code == 0,
            events.is_empty() && recordings.is_empty(),
            "{out}"
        );
        (code, out, events, recordings)
    }

    async fn change(&self, sql: &str) {
        let changed = sqlx::raw_sql(AssertSqlSafe(sql.to_owned()));
        changed.execute(&self.target).await.unwrap();
    }

    /// Everything that came here directly and that the old instance does not have.
    async fn difference(&self) -> BTreeSet<Uuid> {
        let ours =
            "SELECT uuid, count() AS count FROM events FINAL WHERE version > 0 GROUP BY uuid";
        let ours = stored(&self.ours, ours).await;
        let theirs = "SELECT uuid, count() AS count FROM sharded_events GROUP BY uuid";
        let theirs = stored(&self.source, theirs).await;
        let ours = ours.into_keys();
        ours.filter(|id| !theirs.contains_key(id)).collect()
    }

    pub(super) async fn back(&self) -> Value {
        let run = Uuid::now_v7();
        let mut environment = self.environment.clone();
        for (name, value) in [
            ("MIRROR_URL", self.old_url.as_str()),
            ("MIRROR_MARKER", &self.marker),
            ("MIGRATE_WAIT_SECONDS", "1"),
            // Our server stores a part of a recording after half a minute.
            ("MIGRATE_RECENT_MINUTES", "1"),
        ] {
            environment.push((name.into(), value.into()));
        }
        // 1. Without the mirror what comes here is only here, `rollback` lists exactly that, and
        // brings the events back.
        let clients = |url: String, address| {
            Arc::new(Clients {
                url,
                token: self.token.clone(),
                run,
                session: format!("back-{run}"),
                address,
                told: Mutex::default(),
                stop: AtomicBool::new(false),
            })
        };
        let address = Arc::new(Address {
            targets: Mutex::new(vec![self.old_url.clone()]),
            turn: AtomicUsize::new(0),
            http: Client::new(),
            phase: Mutex::new("at the old one, before"),
        });
        let server = self.server(false).await;
        let alone = clients(server.url.clone(), address.clone());
        for n in 0..4 {
            let events: Vec<Value> = (0..10)
                .map(|m| alone.event("without the mirror", &format!("alone-{n}"), json!({"n": m})))
                .collect();
            alone.clone().send(alone.node(&events)).await;
        }
        let session = format!("only-here-{run}");
        alone.clone().send(alone.recording(&session, 1)).await;
        let unforwarded = std::mem::take(&mut alone.told.lock().unwrap().accepted);
        assert_eq!(unforwarded.len(), 40);
        assert_eq!(
            alone.told.lock().unwrap().snapshots,
            1,
            "a recording was refused"
        );
        until("events and recording without the mirror", async || {
            let events = format!(
                "SELECT count() AS count FROM events FINAL \
                 WHERE JSONExtractString(properties, 'run') = '{run}'"
            );
            let blocks = format!(
                "SELECT count() AS count FROM replay_blocks FINAL WHERE session_id = '{session}'"
            );
            count(&self.ours, &events).await == 40 && count(&self.ours, &blocks).await > 0
        })
        .await;
        server.stop().await;
        let expected = self.difference().await;
        let (code, _, events, recordings) = self.only_here(&environment).await;
        assert_eq!(code, 3);
        println!(
            "WITHOUT THE MIRROR {} events and {} recordings are only here",
            events.len(),
            recordings.len()
        );
        assert_eq!(events, expected, "not what is only here");
        assert!(events.is_superset(&unforwarded));
        assert!(recordings.contains(&session));
        let (_, out, _) = command(&environment, &["rollback", "--send-events"]).await;
        println!("{out}");
        assert!(
            out.contains(&format!("{} events were sent", expected.len())),
            "{out}"
        );
        self.all_at_old("SENT BACK", run, &unforwarded).await;
        let (_, _, events, lost_recordings) = self.only_here(&environment).await;
        assert_eq!(events, BTreeSet::new());

        // 2. The way back of that cutover, and its clients at the old instance.
        let (_, out, _) = command(&environment, &["rollback", "--start"]).await;
        assert!(out.contains("The migration is open again"), "{out}");
        let (code, out, _) = command(&environment, &["cutover", "--finish"]).await;
        assert_eq!(code, 4, "the old results count: {out}");
        assert!(out.contains("has not run since"), "{out}");
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback(pass).with_state(address.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        // Not the uuids of part 1, which have the same run.
        let stream = clients(url, address);
        let flow = tokio::spawn(stream.clone().stream());
        let (anonymous, known) = (format!("anonymous-{run}"), format!("known-{run}"));
        let visit = stream.event("visit", &anonymous, json!({}));
        stream.clone().send(stream.js(vec![visit])).await;
        tokio::time::sleep(Duration::from_secs(3)).await;

        // 3. To the new one again, with events all the time.
        let server = self.server(true).await;
        stream.switch(&server.url, "at the new one").await;
        for args in [
            &["copy"][..],
            &["copy", "--events"],
            &["copy", "--recordings"],
            &["copy", "--logs"],
            &["verify"],
            &["verify", "--events"],
            &["verify", "--recordings"],
            &["verify", "--logs"],
        ] {
            let args = [args, &["--format", "json"]].concat();
            let (code, _, found) = command(&environment, &args).await;
            assert!([0, 3, 4].contains(&code), "{args:?}: {code} {found:#?}");
            self.note(&found);
        }
        let mut rounds = 0;
        while app_core::migration::is_open(&self.target).await.unwrap() {
            rounds += 1;
            assert!(rounds < 6, "the second cutover does not end");
            self.accept_what_stays(&environment).await;
            let (_, out, _) = command(&environment, &["cutover", "--finish"]).await;
            println!("{}", out.lines().take(12).collect::<Vec<_>>().join("\n"));
        }

        // 4. Work here after the cutover, which the old one does not know.
        let identify = json!({"$anon_distinct_id": anonymous});
        let identify = stream.event("$identify", &known, identify);
        stream.clone().send(stream.js(vec![identify])).await;
        let gone = format!("gone-{run}");
        let theirs: Vec<Value> = (0..5)
            .map(|n| stream.event("to be deleted", &gone, json!({"n": n})))
            .collect();
        stream.clone().send(stream.node(&theirs)).await;
        let of_gone =
            format!("SELECT count() AS count FROM events FINAL WHERE distinct_id = '{gone}'");
        until("the events of a person", async || {
            count(&self.ours, &of_gone).await == 5
        })
        .await;
        let (team, person): (i64, Uuid) = sqlx::query_as(
            "SELECT p.team_id, p.uuid FROM persons p JOIN person_distinct_ids d \
             ON d.team_id = p.team_id AND d.person_id = p.id WHERE d.distinct_id = $1",
        )
        .bind(&gone)
        .fetch_one(&self.target)
        .await
        .unwrap();
        self.ask_ours(
            &server.url,
            &format!("{team}/persons/bulk_delete/"),
            json!({"ids": [person], "delete_events": true}),
        )
        .await;
        let flag = format!("flag-{}", run.simple());
        let body = json!({"key": flag, "name": "Made here", "active": true,
            "filters": {"groups": [{"properties": [], "rollout_percentage": 100}]}});
        self.ask_ours(&server.url, &format!("{team}/feature_flags/"), body)
            .await;
        let key = format!("key-{run}");
        // As the pages for accounts write them, which need a login.
        let user = format!(
            "WITH made AS (INSERT INTO users (email) VALUES ('{run}@example.test') RETURNING id), \
             key AS (INSERT INTO personal_api_keys (id, user_id, label, secure_value, scopes) \
                 SELECT 'new-{key}', id, 'made here {run}', 'sha256$' || md5('{run}'), '{{}}' \
                 FROM made) \
             INSERT INTO activity_log (organization_id, user_id, scope, item_id, action) \
             SELECT o.id, made.id, 'PersonalAPIKey', '{key}', 'deleted' \
             FROM made, (SELECT id FROM organizations LIMIT 1) o"
        );
        self.change(&user).await;
        let user: i64 = sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
            .bind(format!("{run}@example.test"))
            .fetch_one(&self.target)
            .await
            .unwrap();
        until("the deletion of a person's events", async || {
            count(&self.ours, &of_gone).await == 0
        })
        .await;

        // 5. Back.
        let (_, out, _, _) = self.only_here(&environment).await;
        println!("{out}");
        for (what, name) in [
            ("a flag", flag.clone()),
            ("a deleted person", person.to_string()),
            ("a user", user.to_string()),
            ("a key", format!("made here {run}")),
            ("a revoked key", format!("{key} of user {user}")),
        ] {
            assert!(out.contains(&name), "rollback does not name {what}: {name}");
        }
        assert!(!out.contains("@example.test"), "rollback names an address");
        let (_, out, _) = command(&environment, &["rollback", "--start"]).await;
        assert!(out.contains("The migration is open again"), "{out}");
        stream.switch(&self.old_url, "at the old one, after").await;
        let last = stream.event("visit", &known, json!({}));
        stream.clone().send(stream.js(vec![last])).await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        // Retries bring what they can, and nothing twice.
        stream.pause(Duration::from_millis(1500)).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        stream.stop.store(true, Ordering::Relaxed);
        flow.await.unwrap();

        // 6. Nothing is only here once the mirror is done, and the old one has all.
        let mut left = BTreeSet::new();
        for _ in 0..60 {
            let (_, _, events, recordings) = self.only_here(&environment).await;
            left = events;
            if left.is_empty() && recordings.is_subset(&lost_recordings) {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        assert!(
            left.is_empty(),
            "still only here: {} {:?}",
            left.len(),
            some(&left)
        );
        server.stop().await;
        let told = std::mem::take(&mut *stream.told.lock().unwrap());
        for ((kind, phase, status), number) in &told.answers {
            println!("ANSWERS {kind}, {phase}: {number} × {status}");
        }
        let failed = |is_pause: bool| -> u64 {
            let answers = told.answers.iter();
            let failed = answers.filter(|((_, phase, status), _)| {
                (*phase == PAUSE) == is_pause && !(200..300).contains(status)
            });
            failed.map(|(_, number)| number).sum()
        };
        let (failed, in_pause) = (failed(false), failed(true));
        println!("SWITCHED TWICE {failed} failed requests, and {in_pause} in the pause after it");
        assert_eq!(failed, 0, "requests failed although a server was there");
        assert!(in_pause > 0, "nothing was sent in the pause");
        println!(
            "RETRIES {} requests were taken only at another try; given up: {} events and {} \
             snapshots",
            told.late,
            told.lost.len(),
            told.lost_snapshots
        );
        let mut want = told.accepted.clone();
        want.extend(&unforwarded);
        self.all_at_old("THERE AND BACK", run, &want).await;
        let sum = format!(
            "SELECT toUInt64(sum(event_count)) AS count FROM sharded_session_replay_events \
             WHERE session_id = 'back-{run}'"
        );
        let mut snapshots = 0;
        for _ in 0..120 {
            snapshots = count(&self.source, &sum).await;
            if snapshots >= told.snapshots {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        println!(
            "RECORDING {} snapshots accepted, {snapshots} at the old one",
            told.snapshots
        );
        assert_eq!(snapshots, told.snapshots, "snapshots of the recording");
        until("one person of both ids at the old one", async || {
            let sql = "SELECT count(DISTINCT person_id), count(*) FROM posthog_persondistinctid \
                       WHERE distinct_id = ANY($1)";
            let found: (i64, i64) = sqlx::query_as(sql)
                .bind(vec![anonymous.clone(), known.clone()])
                .fetch_one(&self.postgres)
                .await
                .unwrap();
            found == (1, 2)
        })
        .await;

        // 7. The next copy does not bring back who was deleted here, and keeps what was made.
        for args in [&["copy"][..], &["copy", "--events"]] {
            let args = [args, &["--format", "json"]].concat();
            let (code, _, found) = command(&environment, &args).await;
            assert!([0, 3, 4].contains(&code), "{args:?}: {code} {found:#?}");
            self.note(&found);
        }
        assert_eq!(
            count(&self.ours, &of_gone).await,
            0,
            "events of a deleted person are back"
        );
        let left: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM person_distinct_ids WHERE distinct_id = $1), \
             (SELECT count(*) FROM feature_flags WHERE key = $2)",
        )
        .bind(&gone)
        .bind(&flag)
        .fetch_one(&self.target)
        .await
        .unwrap();
        assert_eq!(left, (0, 1), "a deleted person is back, or a flag is gone");
        let here = format!(
            "SELECT uuid, count() AS count FROM events FINAL \
             WHERE JSONExtractString(properties, 'run') = '{run}' GROUP BY uuid"
        );
        let here = stored(&self.ours, &here).await;
        let deleted: BTreeSet<Uuid> = ids(&theirs).into_iter().collect();
        let wanted: BTreeSet<Uuid> = want.difference(&deleted).copied().collect();
        let missing: BTreeSet<Uuid> = wanted
            .iter()
            .filter(|id| !here.contains_key(id))
            .copied()
            .collect();
        let doubled = here.values().filter(|count| **count > 1).count();
        println!(
            "HERE AGAIN {} of {} events, {doubled} doubled, the 5 deleted ones stay away",
            here.len(),
            wanted.len()
        );
        assert!(
            missing.is_empty() && doubled == 0,
            "{} are missing here: {:?}",
            missing.len(),
            some(&missing)
        );
        json!({
            "cutover_rounds": rounds, "events": want.len(), "given_up": told.lost.len(),
            "late_requests": told.late, "snapshots": told.snapshots,
            "sent_back": unforwarded.len(),
        })
    }
}
