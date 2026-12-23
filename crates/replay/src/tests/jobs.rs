use super::*;
use crate::import::{ConsoleLog, Figures, OldBlock, import};
use crate::jobs::{expire, expire_recordings};

async fn run_job(context: &Context, kind: &str, payload: Value) {
    let job = crate::jobs()
        .into_iter()
        .find(|job| job.kind() == kind)
        .unwrap();
    job.run(context, payload, CancellationToken::new())
        .await
        .unwrap();
}

/// Only for the teams of this test: others run at the same time.
async fn run_expiry(s: &Setup, hours: i64) {
    let teams = [s.team.id, s.other.id];
    let now = Utc::now() + TimeDelta::hours(hours);
    let stop = CancellationToken::new();
    expire(&s.context, &stop, now, Some(&teams)).await.unwrap();
}

/// A block that expires in so many seconds.
pub fn expiring(team: &Team, session: &str, seconds: i64) -> OldBlock {
    OldBlock {
        team_id: team.id,
        session_id: session.into(),
        block_id: Uuid::new_v4(),
        window_id: "w".into(),
        distinct_id: "d".into(),
        first_timestamp: time(1_600_000_000_000),
        last_timestamp: time(1_600_000_000_000),
        figures: Figures::default(),
        first_url: String::new(),
        snapshot_source: "web".into(),
        expires_at: Utc::now() + TimeDelta::seconds(seconds),
        lines: "[\"w\",{\"timestamp\":1}]\n".into(),
        console_logs: vec![],
    }
}

async fn sessions(s: &Setup) -> Vec<String> {
    let mut sessions: Vec<_> = s
        .rows()
        .await
        .into_iter()
        .map(|row| row.session_id)
        .collect();
    sessions.dedup();
    sessions
}

#[tokio::test]
async fn only_what_is_over_expires() {
    let s = setup().await;
    let block = |session, seconds| expiring(&s.team, session, seconds);
    // First the playlists, as nothing in them may ever expire.
    for (short_id, session, deleted) in [("keep", "pinned", false), ("gone", "unpinned", true)] {
        sqlx::query(
            "WITH playlist AS (INSERT INTO recording_playlists (team_id, short_id, deleted_at) \
             VALUES ($1, $2, CASE WHEN $4 THEN now() END) RETURNING id) \
             INSERT INTO recording_playlist_items SELECT id, $3 FROM playlist",
        )
        .bind(s.team.id)
        .bind(short_id)
        .bind(session)
        .bind(deleted)
        .execute(&s.context.postgres)
        .await
        .unwrap();
    }
    let blocks = vec![
        block("over", -5),
        block("over", -100),
        block("pinned", -5),
        block("unpinned", -5),
        // The end of a recording expires last, and takes the rest with it.
        block("half", -5),
        block("half", 500),
        block("later", 500),
        expiring(&s.other, "pinned", -5),
    ];
    // In different files.
    for block in blocks {
        import(&s.context, vec![block]).await.unwrap();
    }
    run_expiry(&s, 0).await;
    assert_eq!(sessions(&s).await, ["half", "later", "pinned"]);
    assert_eq!(s.rows().await.len(), 4);
    // A playlist only protects recordings of its own team.
    assert!(rows(&s.context, &s.other).await.is_empty());

    // The files follow a day later.
    s.erase(23).await;
    assert_eq!(s.files().await.len(), 8);
    s.erase(25).await;
    assert_eq!(s.files().await.len(), 4);
    s.check_files().await;
}

#[tokio::test]
async fn deletion_removes_rows_and_then_files() {
    let s = setup().await;
    let part = |session, text| {
        upload(
            &s.team,
            session,
            &json!([click(now()), console(now(), "log", text)]),
        )
    };
    s.store(&[part("a", "1"), part("b", "2")]).await;
    s.store(&[part("a", "3")]).await;
    assert_eq!(s.log_count().await, 3);
    s.call(Method::DELETE, "/a", None).await;
    let job = s.jobs.0.lock().unwrap().pop().unwrap();
    assert_eq!(job.kind, "replay.delete");
    // Twice: a job can run again.
    for _ in 0..2 {
        run_job(&s.context, job.kind, job.payload.clone()).await;
    }
    assert_eq!(
        (sessions(&s).await, s.log_count().await),
        (vec!["b".to_owned()], 1)
    );
    // A job cannot remove what nobody deleted.
    let payload = json!({"team_id": s.team.id, "session_ids": ["b"]});
    run_job(&s.context, "replay.delete", payload).await;
    assert_eq!(sessions(&s).await, ["b"]);
    s.erase(25).await;
    // The file that both share stays.
    assert_eq!(s.files().await.len(), 1);
    s.check_files().await;
}

#[tokio::test]
async fn the_hourly_job_catches_failed_deletions() {
    let s = setup().await;
    s.store(&[upload(&s.team, "a", &json!([click(now())]))])
        .await;
    s.call(Method::DELETE, "/a", None).await;
    run_expiry(&s, 0).await;
    assert!(s.rows().await.is_empty());
}

/// More than the job reads at once.
#[tokio::test]
async fn many_recordings_expire_with_their_logs() {
    let s = setup().await;
    let block = |n: usize| OldBlock {
        console_logs: vec![ConsoleLog {
            timestamp: 1_600_000_000_000,
            level: "info",
            message: "m".into(),
        }],
        ..expiring(&s.team, &format!("over-{n}"), 900)
    };
    import(&s.context, (0..1100).map(block).collect())
        .await
        .unwrap();
    assert_eq!(s.log_count().await, 1100);
    // Not over yet by the clock of ClickHouse, which would remove the logs by itself.
    run_expiry(&s, 1).await;
    assert_eq!((s.rows().await.len(), s.log_count().await), (0, 0));
}

/// The job looked at the recording just before another upload of it arrived.
#[tokio::test]
async fn blocks_that_are_not_over_stay() {
    let s = setup().await;
    let (over, later) = (expiring(&s.team, "s", -5), expiring(&s.team, "s", 900));
    let id = later.block_id;
    import(&s.context, vec![over, later]).await.unwrap();
    let now = Utc::now().timestamp();
    expire_recordings(&s.context, s.team.id, vec!["s".into()], now)
        .await
        .unwrap();
    let left: Vec<_> = s.rows().await.iter().map(|row| row.block_id).collect();
    assert_eq!(left, [id]);
}

/// For all teams, with a ClickHouse database of its own.
#[tokio::test]
async fn the_hourly_job_does_not_trust_a_jump_of_the_clock() {
    let mut s = setup().await;
    let empty = EmptyDatabase::create(&s.context).await;
    s.context.clickhouse = empty.clickhouse.clone();
    let blocks = vec![
        expiring(&s.team, "over", -3600),
        expiring(&s.other, "over", -3600),
        expiring(&s.team, "later", 900),
    ];
    import(&s.context, blocks).await.unwrap();
    let mut left = vec![];
    for age in ["30 days", "1 hour"] {
        let set = "UPDATE recording_storage SET expiry_clock = now() - $1::text::interval";
        let set = sqlx::query(set).bind(age);
        set.execute(&s.context.postgres).await.unwrap();
        run_job(&s.context, "replay.expire", json!({})).await;
        let other = rows(&s.context, &s.other).await.len();
        left.push((sessions(&s).await.join(" "), other));
    }
    empty.drop().await;
    assert_eq!(left, [("later over".into(), 1), ("later".into(), 0)]);
}
