//! Moves on which things go wrong: the tool is killed at many points, forwarding is switched off
//! and on, the old server is away or loses its answers, and the clocks of both sides differ.
//! Nothing may be missing or doubled, here or there.

use std::sync::atomic::AtomicBool;

use super::*;

/// Kills of one command, spread evenly over the time that it needs.
const KILLS: u32 = 12;

/// Clients that send without a break, and again until they have an answer.
struct Traffic {
    run: Uuid,
    /// Where they send, and the old server.
    urls: Mutex<[String; 2]>,
    token: String,
    /// Some have not noticed yet that the address was switched.
    is_split: AtomicBool,
    is_over: AtomicBool,
    accepted: Mutex<BTreeSet<Uuid>>,
}

impl Traffic {
    fn start(world: &World, url: &str) -> (Arc<Self>, JoinHandle<()>) {
        let traffic = Arc::new(Self {
            run: Uuid::now_v7(),
            urls: Mutex::new([url.into(), world.old_url.clone()]),
            token: world.token.clone(),
            is_split: AtomicBool::new(true),
            is_over: AtomicBool::new(false),
            accepted: Mutex::default(),
        });
        let own = traffic.clone();
        let task = tokio::spawn(async move {
            for number in 0_usize.. {
                if own.is_over.load(SeqCst) {
                    return;
                }
                let is_late = number % 4 == 3 && own.is_split.load(SeqCst);
                own.send(usize::from(is_late), number, 3).await;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        (traffic, task)
    }

    async fn send(&self, to: usize, number: usize, count: usize) {
        let events: Vec<Value> = (0..count)
            .map(|n| {
                let person = format!("rough-{}", (number + n) % 9);
                event("rough", &person, json!({"run": self.run, "number": number}))
            })
            .collect();
        let body = json!({"api_key": self.token, "batch": events});
        loop {
            let url = self.urls.lock().unwrap()[to].clone();
            let request = Client::new().post(format!("{url}/batch/")).json(&body);
            if request
                .send()
                .await
                .is_ok_and(|answer| answer.status() == 200)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let ids = events.iter().map(|event| event["uuid"].as_str().unwrap());
        let ids = ids.map(|id| id.parse::<Uuid>().unwrap());
        self.accepted.lock().unwrap().extend(ids);
    }

    async fn end(&self, task: JoinHandle<()>) -> BTreeSet<Uuid> {
        self.is_over.store(true, SeqCst);
        task.await.unwrap();
        self.accepted.lock().unwrap().clone()
    }
}

/// How often each event is there. FINAL is what both instances show.
async fn found(client: &ClickHouse, from: &str, run: Uuid) -> BTreeMap<Uuid, u64> {
    #[derive(Deserialize)]
    struct Row {
        uuid: Uuid,
        count: u64,
    }
    let sql = format!(
        "SELECT uuid, count() AS count FROM {from} \
         WHERE JSONExtractString(properties, 'run') = '{run}' GROUP BY uuid"
    );
    let rows = client.statement(sql).rows::<Row>().await.unwrap();
    rows.into_iter().map(|row| (row.uuid, row.count)).collect()
}

fn missing(want: &BTreeSet<Uuid>, there: &BTreeMap<Uuid, u64>) -> usize {
    want.iter().filter(|id| !there.contains_key(id)).count()
}

/// Each exactly once, or a panic with all numbers.
async fn each_once(what: &str, client: &ClickHouse, table: &str, run: Uuid, want: &BTreeSet<Uuid>) {
    let from = format!("{table} FINAL");
    let mut there = BTreeMap::new();
    for _ in 0..120 {
        there = found(client, &from, run).await;
        if missing(want, &there) == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let missing = missing(want, &there);
    let doubled = there.values().filter(|count| **count > 1).count();
    let foreign = there.keys().filter(|id| !want.contains(id)).count();
    println!(
        "ROUGH {what}: {} accepted, {missing} missing, {doubled} doubled, {foreign} unknown",
        want.len()
    );
    assert!(
        !want.is_empty() && missing + doubled + foreign == 0,
        "{what}"
    );
}

impl World {
    /// Runs a command like `command`, and drops it after `time`, as if it was killed. None: it was.
    async fn killed(&self, args: &[&str], time: Duration) -> Option<(u8, String)> {
        let work = command(&self.environment, args);
        let done = tokio::time::timeout(time, Box::pin(work)).await;
        done.ok().map(|(code, out, _)| (code, out))
    }

    fn set(&mut self, name: &str, value: &str) {
        self.environment.retain(|(old, _)| old != name);
        self.environment.push((name.into(), value.into()));
    }

    /// The tool with the settings of the server that forwards.
    fn knows_the_mirror(&mut self) {
        let (url, marker) = (self.old_url.clone(), self.marker.clone());
        self.set("MIRROR_URL", &url);
        self.set("MIRROR_MARKER", &marker);
        self.set("MIGRATE_WAIT_SECONDS", "1");
    }

    /// Until the migration is finished. What a copy finds is accepted by a person in between.
    async fn finish_at_last(&self) {
        for _ in 0..4 {
            let (code, out, _) = command(&self.environment, &["cutover", "--finish"]).await;
            if code == 0 && out.contains("The migration is finished") {
                return;
            }
            println!("{out}");
            assert!(!out.contains("are not done"), "it does not go on");
            self.accept().await;
        }
        panic!("the migration does not end");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_end_on_which_everything_is_killed() {
    let (mut world, _, _store) = made_up("rough_move").await;
    for step in ["copy", "mirror", "history", "ask"] {
        world.step(step).await;
    }
    "finish".clone_into(&mut world.now.lock().unwrap());
    world.knows_the_mirror();
    world.accept().await;

    // The end, killed again and again while events arrive at both.
    let mut server = world.server(true).await;
    let (traffic, task) = Traffic::start(&world, &server.url);
    let (mut kills, mut whole) = (0, 0);
    let start = Instant::now();
    world.finish_at_last().await;
    let time = start.elapsed();
    for n in 1..=KILLS {
        let end = &["cutover", "--finish"];
        match world.killed(end, time * n / KILLS).await {
            None => kills += 1,
            Some((code, out)) => {
                assert!([0, 4].contains(&code), "{code}: {out}");
                let open: Vec<_> = out.lines().filter(|line| line.contains("- ")).collect();
                println!(
                    "ROUGH whole run {n}: exit {code} {:?}",
                    &open[..open.len().min(4)]
                );
                whole += 1;
            }
        }
        if n == KILLS / 2 {
            // Our server starts again in the middle.
            server.stop().await;
            server = world.server(true).await;
            traffic.urls.lock().unwrap()[0] = server.url.clone();
        }
    }
    println!("ROUGH cutover: {kills} kills and {whole} whole runs in steps of {time:?} / {KILLS}");
    assert!(kills >= KILLS / 2);
    // Now all clients know the new address.
    traffic.is_split.store(false, SeqCst);
    tokio::time::sleep(Duration::from_secs(1)).await;
    world.finish_at_last().await;
    assert!(!app_core::migration::is_open(&world.target).await.unwrap());
    let run = traffic.run;
    let all = traffic.end(task).await;
    each_once("here, after the end", &world.ours, "events", run, &all).await;
    each_once(
        "there, after the end",
        &world.source,
        "sharded_events",
        run,
        &all,
    )
    .await;

    server.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_way_back_on_which_everything_is_killed() {
    let (mut world, trouble, _store) = made_up("rough_back").await;
    for step in ["copy", "mirror", "history", "ask"] {
        world.step(step).await;
    }
    "finish".clone_into(&mut world.now.lock().unwrap());
    world.knows_the_mirror();
    world.accept().await;
    let mut server = world.server(true).await;
    world.finish_at_last().await;

    // Forwarding goes off and on again, while events arrive.
    let (traffic, task) = Traffic::start(&world, &server.url);
    traffic.is_split.store(false, SeqCst);
    for is_mirrored in [false, true, false, true] {
        tokio::time::sleep(Duration::from_secs(2)).await;
        server.stop().await;
        server = world.server(is_mirrored).await;
        traffic.urls.lock().unwrap()[0] = server.url.clone();
    }
    let run = traffic.run;
    let all = traffic.end(task).await;
    each_once("here, off and on", &world.ours, "events", run, &all).await;
    each_once(
        "there, off and on",
        &world.source,
        "sharded_events",
        run,
        &all,
    )
    .await;

    // The way back without forwarding, with an old server that has troubles of its own.
    server.stop().await;
    server = world.server(false).await;
    let (traffic, task) = Traffic::start(&world, &server.url);
    traffic.is_split.store(false, SeqCst);
    for number in 0..30 {
        traffic.send(0, number, 50).await;
    }
    let run = traffic.run;
    let all = traffic.end(task).await;
    each_once(
        "here, before the way back",
        &world.ours,
        "events",
        run,
        &all,
    )
    .await;
    server.stop().await;
    let back = &["rollback", "--send-events"];
    let at_old = async || {
        let rows = found(&world.source, "sharded_events", run).await;
        (rows.len(), rows.values().sum::<u64>())
    };
    assert_eq!(at_old().await.0, 0, "nothing was forwarded");
    trouble.slow.store(150, SeqCst);
    let mut kills = 0;
    for n in 0..8_u64 {
        trouble.kind.store([0, 2, 1, 0][n as usize % 4], SeqCst);
        let time = Duration::from_millis(700 + 300 * n);
        kills += u32::from(world.killed(back, time).await.is_none());
        println!(
            "ROUGH way back, kill {n}: events and rows there {:?}",
            at_old().await
        );
    }
    assert!(kills >= 4, "{kills}");
    // It comes back while the tool tries.
    trouble.kind.store(1, SeqCst);
    let returns = async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        trouble.kind.store(2, SeqCst);
        tokio::time::sleep(Duration::from_secs(6)).await;
        trouble.kind.store(0, SeqCst);
    };
    let ((code, out, _), ()) = tokio::join!(command(&world.environment, back), returns);
    println!("{out}");
    assert!(code <= 1, "{code}");
    each_once(
        "there, after the way back",
        &world.source,
        "sharded_events",
        run,
        &all,
    )
    .await;
    let before = at_old().await;
    let (_, out, _) = command(&world.environment, back).await;
    assert_eq!(at_old().await, before, "sent again without a reason: {out}");
    // Forwarding begins again at the oldest record of the log. It knows what was sent.
    let server = world.server(true).await;
    let traffic = Traffic::start(&world, &server.url);
    traffic.0.is_split.store(false, SeqCst);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let more = traffic.0.end(traffic.1).await;
    let last = traffic.0.run;
    each_once(
        "there, forwarded again",
        &world.source,
        "sharded_events",
        last,
        &more,
    )
    .await;
    each_once("there, still", &world.source, "sharded_events", run, &all).await;
    println!(
        "ROUGH events and rows before and after: {before:?} {:?}",
        at_old().await
    );
    server.stop().await;
}

/// Our clock can be another one than that of the old server: `docs/testing.md` says how to run
/// this with one that is ten minutes off.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_event_is_found_whatever_the_clocks_say() {
    let (mut world, _, _store) = made_up("rough_clock").await;
    for step in ["copy", "mirror", "history", "ask"] {
        world.step(step).await;
    }
    "finish".clone_into(&mut world.now.lock().unwrap());
    world.knows_the_mirror();
    world.accept().await;
    let there: i64 = {
        let sql = "SELECT toUInt64(toUnixTimestamp(now())) AS count";
        count(&world.source, sql).await.try_into().unwrap()
    };
    println!(
        "ROUGH our clock is {} s ahead",
        chrono::Utc::now().timestamp() - there
    );

    // It was forwarded, says the old server, but it is not here. Not yet or never.
    let run = Uuid::now_v7();
    let lost = event(
        "rough",
        "rough-1",
        json!({"run": run, "$mirrored_by": world.marker}),
    );
    send(&world.old_url, &world.token, std::slice::from_ref(&lost)).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let end = &["cutover", "--finish"];
    let done = world.killed(end, Duration::from_secs(60)).await;
    let is_finished = done.is_some_and(|(code, _)| code == 0);
    assert!(!is_finished, "it was finished without an event");

    // Then it arrives, and others with it all the time.
    let server = world.server(true).await;
    let (traffic, task) = Traffic::start(&world, &server.url);
    let mut late = lost;
    late["properties"]
        .as_object_mut()
        .unwrap()
        .remove("$mirrored_by");
    send(&server.url, &world.token, std::slice::from_ref(&late)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    traffic.is_split.store(false, SeqCst);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let ended = tokio::time::timeout(Duration::from_secs(300), world.finish_at_last()).await;
    ended.expect("with steady traffic the end never comes");
    let all = traffic.end(task).await;
    let run_of_all = traffic.run;
    each_once("here, other clock", &world.ours, "events", run_of_all, &all).await;
    each_once(
        "there, other clock",
        &world.source,
        "sharded_events",
        run_of_all,
        &all,
    )
    .await;
    let late: Uuid = late["uuid"].as_str().unwrap().parse().unwrap();
    each_once(
        "the late one",
        &world.ours,
        "events",
        run,
        &BTreeSet::from([late]),
    )
    .await;
    server.stop().await;
}
