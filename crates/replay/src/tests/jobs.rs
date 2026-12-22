use app_core::blob::BlobStore;
use app_core::clickhouse::ClickHouse;
use chrono::TimeDelta;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::import::{Figures, OldBlock, import};
use crate::jobs::clean_files;

async fn run_job(context: &Context, kind: &str, payload: Value) {
    let job = crate::jobs()
        .into_iter()
        .find(|job| job.kind() == kind)
        .unwrap();
    job.run(context, payload, CancellationToken::new())
        .await
        .unwrap();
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
    run_job(&s.context, "replay.expire", json!({})).await;
    assert_eq!(sessions(&s).await, ["half", "later", "pinned"]);
    assert_eq!(s.rows().await.len(), 4);
    // A playlist only protects recordings of its own team.
    assert!(rows(&s.context, &s.other).await.is_empty());

    // The files follow a day later.
    let stop = CancellationToken::new();
    clean_files(&s.context, &stop, Utc::now()).await.unwrap();
    assert_eq!(s.blobs.0.lock().unwrap().len(), 8);
    clean_files(&s.context, &stop, Utc::now() + TimeDelta::hours(25))
        .await
        .unwrap();
    assert_eq!(s.blobs.0.lock().unwrap().len(), 4);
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
    let later = Utc::now() + TimeDelta::hours(25);
    clean_files(&s.context, &CancellationToken::new(), later)
        .await
        .unwrap();
    // The file that both share stays.
    assert_eq!(s.blobs.0.lock().unwrap().len(), 1);
    s.check_files().await;
}

#[tokio::test]
async fn the_hourly_job_catches_failed_deletions() {
    let s = setup().await;
    s.store(&[upload(&s.team, "a", &json!([click(now())]))])
        .await;
    s.call(Method::DELETE, "/a", None).await;
    run_job(&s.context, "replay.expire", json!({})).await;
    assert!(s.rows().await.is_empty());
}

#[tokio::test]
async fn unknown_files_stay() {
    let s = setup().await;
    s.store(&[upload(&s.team, "a", &json!([click(now())]))])
        .await;
    let old = |age: i64| {
        let seconds = u64::try_from((Utc::now() - TimeDelta::hours(age)).timestamp()).unwrap();
        Uuid::new_v7(uuid::Timestamp::from_unix(uuid::NoContext, seconds, 0))
    };
    let keys = [
        format!("replay/x/{}", old(23)),
        "replay/x/notes.txt".into(),
        format!("replay/x/{}", Uuid::new_v4()),
        format!("other/{}", old(100)),
    ];
    let orphan = format!("replay/x/{}", old(25));
    for key in keys.iter().chain([&orphan]) {
        s.blobs.put(key, Bytes::from("x")).await.unwrap();
    }
    let stop = CancellationToken::new();
    clean_files(&s.context, &stop, Utc::now()).await.unwrap();
    let left = s.blobs.0.lock().unwrap().clone();
    assert!(!left.contains_key(&orphan) && keys.iter().all(|key| left.contains_key(key)));
    stop.cancel();
    assert!(clean_files(&s.context, &stop, Utc::now()).await.is_err());
}

/// If the database is lost, the files are what is left.
#[tokio::test]
async fn an_empty_database_does_not_delete_everything() {
    let mut s = setup().await;
    let mut config = s.context.config.clickhouse.clone();
    let name = format!("{}_empty_{}", config.database, Uuid::new_v4().simple());
    let run = async |sql: String| s.context.clickhouse.statement(sql).execute().await.unwrap();
    run(format!("CREATE DATABASE {name}")).await;
    config.database.clone_from(&name);
    let empty = ClickHouse::new(config).unwrap();
    app_core::schema::migrate_clickhouse(&empty).await.unwrap();
    s.store(&[upload(&s.team, "a", &json!([click(now())]))])
        .await;
    let full = std::mem::replace(&mut s.context.clickhouse, empty);
    let stop = CancellationToken::new();
    let mut left = vec![];
    for days in [2, 29, 31] {
        clean_files(&s.context, &stop, Utc::now() + TimeDelta::days(days))
            .await
            .unwrap();
        left.push(s.blobs.0.lock().unwrap().len());
    }
    full.statement(format!("DROP DATABASE {name}"))
        .execute()
        .await
        .unwrap();
    assert_eq!(left, [1, 1, 0]);
}
