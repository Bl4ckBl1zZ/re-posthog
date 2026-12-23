//! What happens to the files.

use app_core::blob::BlobStore;
use app_core::log::{Record, Start};

use super::jobs::expiring;
use super::*;
use crate::consumer::keep_unreadable;
use crate::import::import;
use crate::rrweb::{ConsoleLog, Figures};
use crate::store::{Block, Sessions, Write, remove_deleted};

async fn delete(s: &Setup, session: &str) {
    crate::delete_recordings(&s.context, s.team.id, vec![session.into()])
        .await
        .unwrap();
    let sessions = Sessions::from([(s.team.id, [session.to_owned()].into())]);
    remove_deleted(&s.context, &sessions).await.unwrap();
}

/// Three recordings in one file, in the order of their names.
async fn shared_file(s: &Setup) -> (String, Vec<Row>) {
    let uploads: Vec<_> = ["a", "b", "c"]
        .iter()
        .map(|session| upload(&s.team, session, &json!([click(now())])))
        .collect();
    s.store(&uploads).await;
    let files = s.files().await;
    assert_eq!(files.len(), 1);
    (files[0].clone(), s.rows().await)
}

fn content(s: &Setup, file: &str) -> Bytes {
    s.blobs.0.lock().unwrap()[file].clone()
}

/// The server is killed during a delete, ClickHouse finishes it later, and the job runs
/// before that.
#[tokio::test]
async fn a_delete_that_ends_after_the_job_is_erased_too() {
    let s = setup().await;
    let (file, rows) = shared_file(&s).await;
    delete(&s, "a").await;
    let row = rows.iter().find(|row| row.session_id == "b").unwrap();
    let part = crate::store::Part::new(file.clone(), &(row.offset..row.offset + row.length));
    crate::store::note(&s.context, vec![part]).await.unwrap();
    s.erase(25).await;
    let raw = s
        .context
        .clickhouse
        .statement("DELETE FROM replay_blocks WHERE team_id = {team:Int64} AND session_id = 'b'");
    raw.param("team", s.team.id).execute().await.unwrap();
    delete(&s, "b").await;
    s.erase(26).await;
    let range = row.offset as usize..(row.offset + row.length) as usize;
    assert!(content(&s, &file)[range].iter().all(|byte| *byte == 0));
    s.check_files().await;
}

#[tokio::test]
async fn deleted_recordings_leave_shared_files() {
    let s = setup().await;
    let (file, rows) = shared_file(&s).await;
    let before = content(&s, &file);
    let part = |n: usize| rows[n].offset as usize..(rows[n].offset + rows[n].length) as usize;
    let played = s.played("b").await;
    delete(&s, "a").await;
    s.erase(23).await;
    assert_eq!(content(&s, &file), before, "too early");
    s.erase(25).await;
    let after = content(&s, &file);
    assert_eq!(after.len(), before.len());
    assert!(after[part(0)].iter().all(|byte| *byte == 0));
    assert_eq!(after[part(0).end..], before[part(0).end..]);
    assert_eq!(s.played("b").await, played);
    // The end of the file.
    delete(&s, "c").await;
    s.erase(25).await;
    assert_eq!(content(&s, &file).len(), part(1).end);
    assert_eq!(s.played("b").await, played);
    delete(&s, "b").await;
    s.erase(25).await;
    assert!(s.files().await.is_empty());
}

#[tokio::test]
async fn a_replaced_import_leaves_its_file() {
    let s = setup().await;
    let live = upload(&s.team, "s", &json!([click(now())]));
    let mut old = expiring(&s.team, "s", 900);
    old.block_id = live.uuid;
    let kept = expiring(&s.team, "s", 900);
    import(&s.context, vec![old, kept]).await.unwrap();
    let file = s.files().await[0].clone();
    let before = content(&s, &file);
    s.store(&[live]).await;
    s.erase(25).await;
    let after = content(&s, &file);
    assert_ne!(after, before);
    s.check_files().await;
    assert_eq!(s.rows().await.len(), 2);
}

/// A run has a limit, and the next ones go on.
#[tokio::test]
async fn erasing_takes_several_runs() {
    let s = setup().await;
    for n in 0..5 {
        let part = |name: &str| upload(&s.team, &format!("{name}-{n}"), &json!([click(now())]));
        s.store(&[part("gone"), part("kept")]).await;
    }
    let before: Vec<_> = s
        .files()
        .await
        .iter()
        .map(|file| content(&s, file))
        .collect();
    for n in 0..5 {
        delete(&s, &format!("gone-{n}")).await;
    }
    let changed = async || {
        let files = s.files().await;
        let after = files.iter().map(|file| content(&s, file));
        after.zip(&before).filter(|(new, old)| new != *old).count()
    };
    s.try_erase(25, 1).await.unwrap();
    assert_eq!(changed().await, 1);
    s.erase(25).await;
    assert_eq!(changed().await, 5);
    s.check_files().await;
}

/// The next upload arrives while the rows of the others are lost.
#[tokio::test]
async fn a_lost_database_does_not_delete_the_files() {
    let mut s = setup().await;
    let empty = EmptyDatabase::create(&s.context).await;
    for n in 0..7 {
        s.store(&[upload(&s.team, "old", &json!([click(now() + n)]))])
            .await;
    }
    let full = std::mem::replace(&mut s.context.clickhouse, empty.clickhouse.clone());
    s.store(&[upload(&s.team, "new", &json!([click(now())]))])
        .await;
    let mut left = vec![];
    for days in [0, 2, 31] {
        s.erase(days * 24).await;
        left.push((s.clean(days).await, s.files().await.len()));
    }
    // Someone brings the database back, without the new upload. It is lost again.
    s.context.clickhouse = full;
    left.push((s.clean(31).await, s.files().await.len()));
    s.context.clickhouse = empty.clickhouse.clone();
    for days in [33, 62, 64] {
        left.push((s.clean(days).await, s.files().await.len()));
    }
    empty.drop().await;
    assert_eq!(
        left,
        [(0, 8), (7, 8), (7, 8), (1, 8), (7, 8), (7, 8), (0, 1)]
    );
}

/// Some rows are lost, and others deleted before and after. Only the lost ones wait.
#[tokio::test]
async fn missing_rows_keep_their_data() {
    let s = setup().await;
    let (file, rows) = shared_file(&s).await;
    let before = content(&s, &file);
    let part = |n: usize| rows[n].offset as usize..(rows[n].offset + rows[n].length) as usize;
    delete(&s, "a").await;
    s.lose("replay_blocks", "session_id = 'c'").await;
    s.erase(25).await;
    let zeros = |n: usize, data: &Bytes| data[part(n)].iter().all(|byte| *byte == 0);
    let after = content(&s, &file);
    assert!(zeros(0, &after) && after[part(0).end..] == before[part(0).end..]);
    s.check_files().await;
    delete(&s, "b").await;
    s.erase(50).await;
    let after = content(&s, &file);
    assert!(zeros(1, &after) && after[part(2)] == before[part(2)]);
    assert_eq!((s.clean(30).await, s.files().await.len()), (1, 1));
    assert_eq!((s.clean(33).await, s.files().await.len()), (0, 0));
}

/// Each loss has its own 30 days.
#[tokio::test]
async fn rows_lost_again_wait_again() {
    let s = setup().await;
    let (file, _) = shared_file(&s).await;
    delete(&s, "a").await;
    let run = async |sql: &str| {
        let query = s.context.clickhouse.statement(sql);
        query.param("team", s.team.id).execute().await.unwrap();
    };
    let lose = async || s.lose("replay_blocks", "session_id = 'c'").await;
    let copy = format!("replay_copy_{}", Uuid::new_v4().simple());
    run(&format!(
        "CREATE TABLE {copy} ENGINE = Memory AS SELECT * FROM replay_blocks \
         WHERE team_id = {{team:Int64}} AND session_id = 'c'"
    ))
    .await;
    lose().await;
    s.erase(25).await;
    let known = async || -> (Option<DateTime<Utc>>, bool) {
        let note = "SELECT unknown_since, is_partial FROM recording_files WHERE location = $1";
        let note = sqlx::query_as(note).bind(&file);
        let note = note.fetch_optional(&s.context.postgres).await.unwrap();
        note.unwrap_or_default()
    };
    let first = known().await;
    assert!(first.0.is_some() && first.1);
    // Still lost.
    s.clean(10).await;
    assert_eq!(known().await, first);
    run(&format!("INSERT INTO replay_blocks SELECT * FROM {copy}")).await;
    run(&format!("DROP TABLE {copy}")).await;
    s.clean(20).await;
    assert_eq!(known().await, (None, false));
    // Now a part is lost, and later all of it.
    lose().await;
    delete(&s, "b").await;
    s.erase(21 * 24).await;
    let before = content(&s, &file);
    s.clean(40).await;
    s.erase(40 * 24).await;
    assert_eq!(content(&s, &file), before);
    assert_eq!((s.clean(52).await, s.files().await.len()), (0, 0));
}

/// Some rows were lost and later others, while a third recording is still there.
#[tokio::test]
async fn parts_lost_later_wait_themselves() {
    let s = setup().await;
    let uploads: Vec<_> = ["a", "b", "c", "d"]
        .iter()
        .map(|session| upload(&s.team, session, &json!([click(now())])))
        .collect();
    s.store(&uploads).await;
    let (file, rows) = (s.files().await[0].clone(), s.rows().await);
    let is_erased = |n: usize| {
        let range = rows[n].offset as usize..(rows[n].offset + rows[n].length) as usize;
        content(&s, &file)[range].iter().all(|byte| *byte == 0)
    };
    let state = || (0..4).map(is_erased).collect::<Vec<_>>();
    delete(&s, "a").await;
    s.lose("replay_blocks", "session_id = 'b'").await;
    s.erase(25).await;
    assert_eq!(state(), [true, false, false, false]);
    s.lose("replay_blocks", "session_id = 'c'").await;
    // Looked at in between: the first one still ends on time, and the other one waits.
    s.clean(20).await;
    for (days, expected) in [
        (30, [true, false, false, false]),
        (32, [true, true, false, false]),
        (61, [true, true, false, false]),
        (63, [true, true, true, false]),
    ] {
        s.erase(days * 24).await;
        assert_eq!(state(), expected, "{days}");
        assert_eq!(s.played("d").await, lines(&uploads[3]));
    }
    s.clean(100).await;
    s.erase(100 * 24).await;
    assert_eq!(s.played("d").await, lines(&uploads[3]));
}

/// Some rows were missing for a while when the others were lost too.
#[tokio::test]
async fn a_later_loss_waits_longer() {
    for cleaned in [true, false] {
        let s = setup().await;
        let (file, rows) = shared_file(&s).await;
        delete(&s, "a").await;
        s.lose("replay_blocks", "session_id = 'c'").await;
        s.erase(25).await;
        let before = content(&s, &file);
        s.lose("replay_blocks", "session_id = 'b'").await;
        let start = if cleaned { 25 } else { 32 };
        if cleaned {
            s.clean(start).await;
        }
        s.erase(32 * 24).await;
        // The first one is over, unless the whole file was seen without rows before.
        let end = match cleaned {
            true => before.len(),
            false => (rows[1].offset + rows[1].length) as usize,
        };
        assert_eq!(content(&s, &file), before[..end]);
        assert_eq!(s.clean(start + 29).await, 1);
        assert_eq!(content(&s, &file), before[..end]);
        assert_eq!((s.clean(start + 31).await, s.files().await.len()), (0, 0));
    }
}

/// A backup of the rows can be older than the end of the file.
#[tokio::test]
async fn rows_past_the_end_do_not_stop_erasing() {
    let s = setup().await;
    let (file, rows) = shared_file(&s).await;
    delete(&s, "c").await;
    s.erase(25).await;
    let restore = s.context.clickhouse.statement(
        "INSERT INTO replay_blocks SELECT * REPLACE ('d' AS session_id, {offset:UInt64} AS offset) \
         FROM replay_blocks WHERE team_id = {team:Int64} AND session_id = 'b'",
    );
    let restore = restore.param("team", s.team.id);
    let restore = restore.param("offset", rows[2].offset);
    restore.execute().await.unwrap();
    delete(&s, "a").await;
    let played = s.played("b").await;
    s.erase(25).await;
    let first = &content(&s, &file)[..rows[0].length as usize];
    assert!(first.iter().all(|byte| *byte == 0));
    assert_eq!(s.played("b").await, played);
}

/// The log still has the upload, so reading it again repairs the recording.
#[tokio::test]
async fn a_missing_file_is_written_again() {
    let s = setup().await;
    let upload = upload(&s.team, "s", &json!([click(now())]));
    // Another consumer keeps the records in the log.
    let log = s.context.log.clone();
    log.register(Stream::Replay, Consumer::Mirror, Start::Oldest)
        .await
        .unwrap();
    s.store(std::slice::from_ref(&upload)).await;
    s.blobs.delete(&s.files().await[0]).await.unwrap();
    assert!(s.played("s").await.is_empty());
    log.reset(Stream::Replay, Consumer::Ingest, Start::Oldest)
        .await
        .unwrap();
    s.drain().await;
    assert_eq!(s.played("s").await, lines(&upload));
    assert_eq!((s.rows().await.len(), s.files().await.len()), (1, 1));
}

#[tokio::test]
async fn files_of_another_installation_stay() {
    let s = setup().await;
    let (file, _) = shared_file(&s).await;
    s.erase(0).await;
    let id = Uuid::new_v4().to_string();
    s.blobs.put("replay-installation", id.into()).await.unwrap();
    for session in ["a", "b", "c"] {
        delete(&s, session).await;
    }
    assert!(s.try_erase(25, usize::MAX).await.is_err());
    let stop = CancellationToken::new();
    let later = Utc::now() + TimeDelta::days(90);
    let cleaned = crate::files::clean(&s.context, &stop, later, 10).await;
    assert!(cleaned.is_err());
    assert_eq!(s.files().await, [file]);
}

#[tokio::test]
async fn unknown_files_stay() {
    let s = setup().await;
    s.store(&[upload(&s.team, "a", &json!([click(now())]))])
        .await;
    let old = |hours: i64| {
        let time = (Utc::now() - TimeDelta::hours(hours)).timestamp();
        let time = uuid::Timestamp::from_unix(uuid::NoContext, time.unsigned_abs(), 0);
        Uuid::new_v7(time)
    };
    let mut keys = vec![
        "replay/x/notes.txt".to_owned(),
        format!("replay/x/{}", Uuid::new_v4()),
        format!("other/{}", old(1000)),
    ];
    // More than one page of files that a crash left.
    let orphans: Vec<_> = (0..10).map(|_| format!("replay/x/{}", old(25))).collect();
    let young = format!("replay/x/{}", old(23));
    for key in keys.iter().chain(&orphans).chain([&young]) {
        s.blobs.put(key, Bytes::from("x")).await.unwrap();
    }
    assert_eq!(s.clean(0).await, 10);
    assert_eq!(s.clean(29).await, 11, "the young one too");
    assert_eq!(s.clean(31).await, 1);
    keys.push(young);
    let left = s.blobs.0.lock().unwrap().clone();
    assert!(orphans.iter().all(|key| !left.contains_key(key)));
    assert!(keys.iter().all(|key| left.contains_key(key)));
    let stop = CancellationToken::new();
    stop.cancel();
    let stopped = crate::files::clean(&s.context, &stop, Utc::now(), 10).await;
    assert!(stopped.is_err());
}

#[tokio::test]
async fn unreadable_records_are_kept_once_for_30_days() {
    let s = setup().await;
    let record = |payload| Record {
        offset: 5,
        payload: Bytes::from_static(payload),
    };
    keep_unreadable(&s.context, record(b"first")).await.unwrap();
    keep_unreadable(&s.context, record(b"again")).await.unwrap();
    let other = Record {
        offset: 51,
        ..record(b"other")
    };
    keep_unreadable(&s.context, other).await.unwrap();
    let kept = async || s.blobs.list("replay-unreadable/", "", 10).await.unwrap();
    let contents = kept().await;
    let mut contents: Vec<_> = contents.iter().map(|key| content(&s, key)).collect();
    contents.sort_unstable();
    assert_eq!(contents, ["first", "other"]);
    s.clean(29).await;
    assert_eq!(kept().await.len(), 2);
    s.clean(31).await;
    assert!(kept().await.is_empty());
}

/// Rows must not appear long after their file, or the jobs could be faster.
#[tokio::test]
async fn an_old_attempt_gets_a_new_file() {
    let s = setup().await;
    let block = |session: &str| Block {
        team_id: s.team.id,
        session_id: session.into(),
        block_id: Uuid::now_v7(),
        window_id: "w".into(),
        distinct_id: "d".into(),
        first_timestamp: now(),
        last_timestamp: now(),
        figures: Figures::default(),
        first_url: String::new(),
        snapshot_source: "web".into(),
        expires_at: Utc::now() + TimeDelta::days(9),
        version: 1,
        data: zstd::encode_all(&b"x"[..], 1).unwrap(),
        console_logs: vec![],
    };
    for (session, minutes, is_new) in [("a", 61, true), ("b", 59, false)] {
        let key = format!("replay/x/{}", Uuid::now_v7());
        let mut write = Write::new(vec![block(session)], None, false);
        write.file = Some((key.clone(), Utc::now() - TimeDelta::minutes(minutes)));
        write.run(&s.context).await.unwrap();
        let rows = s.rows().await;
        let row = rows.iter().find(|row| row.session_id == session).unwrap();
        assert_eq!(row.location != key, is_new, "{session}");
    }
}

/// ClickHouse was killed after it wrote the token of a batch, and before its rows were in
/// place. Here the rows are deleted, which leaves the token too.
#[tokio::test]
async fn rows_that_clickhouse_only_believes_to_have_are_stored_again() {
    let s = setup().await;
    let ids = [Uuid::now_v7(), Uuid::now_v7()];
    let blocks = || {
        let block = |n: usize| Block {
            team_id: s.team.id,
            session_id: ["a", "b"][n].into(),
            block_id: ids[n],
            window_id: "w".into(),
            distinct_id: "d".into(),
            first_timestamp: 1_700_000_000_000,
            last_timestamp: 1_700_000_000_000,
            figures: Figures::default(),
            first_url: String::new(),
            snapshot_source: "web".into(),
            expires_at: DateTime::from_timestamp(4_000_000_000, 0).unwrap(),
            version: 1,
            data: zstd::encode_all(&b"x"[..], 1).unwrap(),
            console_logs: vec![ConsoleLog {
                timestamp: 1_700_000_000_000,
                level: "info",
                message: "text".into(),
            }],
        };
        vec![block(0), block(1)]
    };
    let token = Uuid::new_v4().to_string();
    let write = async |is_repeat: bool| {
        let mut write = Write::new(blocks(), Some(token.clone()), is_repeat);
        write.run(&s.context).await.unwrap();
        (s.rows().await.len(), s.log_count().await)
    };
    assert_eq!(write(false).await, (2, 2));
    for lost in ["session_id = 'b'", "true"] {
        s.lose("replay_blocks", lost).await;
        s.lose("replay_console_logs", lost).await;
        assert_eq!(write(true).await, (2, 2), "{lost}");
        s.check_files().await;
    }
    // Nothing is doubled if it was there.
    let count = async || {
        let count = "SELECT count() AS n FROM replay_blocks WHERE team_id = {team:Int64}";
        let count = s.context.clickhouse.statement(count);
        let count: Vec<Value> = count.param("team", s.team.id).rows().await.unwrap();
        count[0]["n"].clone()
    };
    let before = count().await;
    write(true).await;
    assert_eq!(count().await, before);
}
