//! Things that happen at the same time. One side is stopped at every point where it
//! waits, while the other runs from beginning to end.

use futures::{FutureExt, StreamExt};
use std::future::Future;

use super::crashes::poll_times;
use super::jobs::expiring;
use super::*;
use crate::import::import;
use crate::jobs::expire_recordings;
use crate::store::{Sessions, remove_deleted};

/// With open connections. While one is opened, sqlx waits hundreds of times for itself,
/// and each would be another point to stop at.
async fn warm_setup() -> Setup {
    let s = setup().await;
    let open = (0..5).map(|_| s.context.postgres.acquire());
    futures::future::try_join_all(open).await.unwrap();
    s
}

/// Runs `work`, and `other` in the middle, after `count` stops. Returns if there was a
/// middle.
async fn in_the_middle<T>(
    work: impl Future<Output = T>,
    count: usize,
    other: impl Future<Output = ()>,
) -> (T, bool) {
    let mut work = Box::pin(work.fuse());
    if let Some(value) = poll_times(&mut work, count).await {
        other.await;
        return (value, false);
    }
    other.await;
    (work.await, true)
}

/// The same, but `work` goes on if `other` waits for it, as it would in the server.
async fn overlap<T, U>(
    work: impl Future<Output = T>,
    count: usize,
    other: impl Future<Output = U>,
) -> (T, U, bool) {
    let mut work = Box::pin(work.fuse());
    if let Some(value) = poll_times(&mut work, count).await {
        return (value, other.await, false);
    }
    // `other` has time to finish first, unless a lock holds it back.
    // Not long, since everyone else waits for some of the locks too.
    let (done, wait) = tokio::sync::oneshot::channel::<()>();
    let (other, value) = tokio::join!(
        async {
            let value = other.await;
            drop(done);
            value
        },
        async {
            let _ = tokio::time::timeout(Duration::from_millis(150), wait).await;
            work.await
        }
    );
    (value, other, true)
}

/// Calls `one` with 0, 1, 2 … until it returns false.
async fn at_every_point(one: impl AsyncFn(usize) -> bool) {
    let mut results = futures::stream::iter(0..200)
        .map(|count| one(count))
        .buffered(6);
    let mut points = 0;
    while results.next().await == Some(true) {
        points += 1;
    }
    println!("{points} points");
    assert!((5..200).contains(&points), "{points}");
}

/// A deletion and its job, while an upload of the same recording is stored.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_while_storing() {
    at_every_point(async |count| {
        let s = warm_setup().await;
        s.store(&[upload(&s.team, "s", &json!([click(now())]))])
            .await;
        s.append(&[
            upload(&s.team, "s", &json!([console(now(), "log", "x")])),
            upload(&s.team, "kept", &json!([click(now())])),
        ])
        .await;
        let delete = async {
            crate::delete_recordings(&s.context, s.team.id, vec!["s".into()])
                .await
                .unwrap();
            let sessions = Sessions::from([(s.team.id, ["s".to_owned()].into())]);
            remove_deleted(&s.context, &sessions).await.unwrap();
        };
        let ((), middle) = in_the_middle(s.drain(), count, delete).await;
        let stored: Vec<_> = s
            .rows()
            .await
            .into_iter()
            .map(|row| row.session_id)
            .collect();
        assert_eq!(
            (stored, s.log_count().await),
            (vec!["kept".to_owned()], 0),
            "{count}"
        );
        middle
    })
    .await;
}

/// Whoever is told that a recording is in a playlist can rely on it.
#[tokio::test(flavor = "multi_thread")]
async fn a_playlist_while_expiring() {
    at_every_point(async |count| {
        let s = warm_setup().await;
        import(&s.context, vec![expiring(&s.team, "s", -5)])
            .await
            .unwrap();
        let made = s
            .call(Method::POST, "/playlists", Some(json!({})))
            .await
            .json();
        let path = format!(
            "/playlists/{}/recordings/s",
            made["short_id"].as_str().unwrap()
        );
        let now = Utc::now().timestamp();
        let expire = expire_recordings(&s.context, s.team.id, vec!["s".into()], now);
        let add = async { s.call(Method::PUT, &path, None).await.status };
        let (expired, status, middle) = overlap(expire, count, add).await;
        expired.unwrap();
        let exists = !s.rows().await.is_empty();
        assert_eq!(
            status == StatusCode::NO_CONTENT,
            exists,
            "{count}: {status}"
        );
        middle
    })
    .await;
}

/// Rows that arrive during a removal are not removed without a note of their file.
#[tokio::test(flavor = "multi_thread")]
async fn a_block_that_arrives_during_expiry() {
    at_every_point(async |count| {
        let s = warm_setup().await;
        let over = || vec![expiring(&s.team, "s", -5)];
        import(&s.context, over()).await.unwrap();
        let now = Utc::now().timestamp();
        let expire = || expire_recordings(&s.context, s.team.id, vec!["s".into()], now);
        let late = async {
            import(&s.context, over()).await.unwrap();
        };
        let (expired, middle) = in_the_middle(expire(), count, late).await;
        expired.unwrap();
        expire().await.unwrap();
        s.erase(25).await;
        let (rows, files) = (s.rows().await, s.files().await);
        assert!(files.is_empty(), "{count}: {rows:?} {files:?}");
        middle
    })
    .await;
}

/// Uploads, copies, expiry and cleaning together. Everything that should stay is whole.
#[tokio::test(flavor = "multi_thread")]
async fn cleaning_while_writing() {
    let s = warm_setup().await;
    let stop = CancellationToken::new();
    let runs = std::sync::atomic::AtomicU32::new(0);
    let writer = async {
        for n in 0..25 {
            let live = upload(&s.team, &format!("live-{n}"), &json!([click(now())]));
            s.store(&[live]).await;
            let (old, over) = (format!("old-{n}"), format!("over-{n}"));
            let blocks = vec![expiring(&s.team, &old, 900), expiring(&s.team, &over, -5)];
            import(&s.context, blocks).await.unwrap();
        }
        stop.cancel();
    };
    let cleaner = async {
        while !stop.is_cancelled() {
            // Nothing is old enough, also if its rows are not there yet.
            s.erase(0).await;
            s.clean(0).await;
            runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    };
    // Slower, so it must not hold the other up.
    let expirer = async {
        while !stop.is_cancelled() {
            let over: Vec<_> = (0..25).map(|n| format!("over-{n}")).collect();
            let now = Utc::now().timestamp();
            expire_recordings(&s.context, s.team.id, over, now)
                .await
                .unwrap();
        }
    };
    tokio::join!(writer, cleaner, expirer);
    println!("cleaned {} times", runs.into_inner());
    let over: Vec<_> = (0..25).map(|n| format!("over-{n}")).collect();
    let now = Utc::now().timestamp();
    expire_recordings(&s.context, s.team.id, over, now)
        .await
        .unwrap();
    assert_eq!(s.rows().await.len(), 50);
    s.check_files().await;
    // A day later, exactly the files in use are left.
    s.erase(25).await;
    s.check_files().await;
    assert_eq!((s.files().await.len(), s.clean(2).await), (50, 0));
}

/// A deletion while the recording is imported.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_while_importing() {
    at_every_point(async |count| {
        let s = warm_setup().await;
        let blocks = vec![expiring(&s.team, "s", 900), expiring(&s.team, "kept", 900)];
        let delete = delete(&s, "s");
        let (imported, middle) = in_the_middle(import(&s.context, blocks), count, delete).await;
        imported.unwrap();
        let stored = s.rows().await;
        let stored: Vec<_> = stored.iter().map(|row| row.session_id.as_str()).collect();
        assert_eq!(stored, ["kept"], "{count}");
        middle
    })
    .await;
}

async fn delete(s: &Setup, session: &str) {
    crate::delete_recordings(&s.context, s.team.id, vec![session.into()])
        .await
        .unwrap();
    let sessions = Sessions::from([(s.team.id, [session.to_owned()].into())]);
    remove_deleted(&s.context, &sessions).await.unwrap();
}

/// A deleted recording is in no playlist, whichever request is first.
#[tokio::test(flavor = "multi_thread")]
async fn a_playlist_while_deleting() {
    for add_first in [true, false] {
        at_every_point(async |count| {
            let s = warm_setup().await;
            import(&s.context, vec![expiring(&s.team, "s", 900)])
                .await
                .unwrap();
            let made = s.call(Method::POST, "/playlists", Some(json!({}))).await;
            let made = made.json();
            let id = made["short_id"].as_str().unwrap();
            let path = format!("/playlists/{id}/recordings/s");
            let add = async { s.call(Method::PUT, &path, None).await.status };
            let delete = async { s.call(Method::DELETE, "/s", None).await.status };
            let (added, deleted, middle) = if add_first {
                overlap(add, count, delete).await
            } else {
                let (deleted, added, middle) = overlap(delete, count, add).await;
                (added, deleted, middle)
            };
            assert_eq!(deleted, StatusCode::NO_CONTENT, "{count}");
            let expected = [StatusCode::NO_CONTENT, StatusCode::NOT_FOUND];
            assert!(expected.contains(&added), "{count}: {added}");
            let items: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM recording_playlist_items item \
                 JOIN recording_playlists playlist ON playlist.id = item.playlist_id \
                 WHERE playlist.team_id = $1",
            )
            .bind(s.team.id)
            .fetch_one(&s.context.postgres)
            .await
            .unwrap();
            assert_eq!(items, 0, "{count}");
            middle
        })
        .await;
    }
}

/// While a file is erased, another recording in it is deleted and a third one played.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_while_erasing() {
    at_every_point(async |count| {
        let s = warm_setup().await;
        let uploads = ["a", "b", "c"].map(|id| upload(&s.team, id, &json!([click(now())])));
        s.store(&uploads).await;
        delete(&s, "a").await;
        let other = async {
            assert_eq!(s.played("c").await, lines(&uploads[2]));
            delete(&s, "b").await;
        };
        let ((), (), middle) = overlap(s.erase(25), count, other).await;
        assert_eq!(s.played("c").await, lines(&uploads[2]));
        s.erase(25).await;
        let files = s.blobs.0.lock().unwrap().clone();
        let rows = s.rows().await;
        assert_eq!(rows.len(), 1, "{count}: {rows:?}");
        let row = &rows[0];
        let (from, to) = (row.offset as usize, (row.offset + row.length) as usize);
        let file = &files[&row.location];
        assert!(file[..from].iter().all(|byte| *byte == 0), "{count}");
        assert_eq!(file.len(), to);
        assert_eq!(s.played("c").await, lines(&uploads[2]));
        middle
    })
    .await;
}

/// ClickHouse can lose one of several deletes that it does at once.
#[tokio::test(flavor = "multi_thread")]
async fn deletions_among_others_remove_all() {
    let s = setup().await;
    let count = 24;
    let names = |kind: &str| (0..count).map(|n| format!("{kind}{n}")).collect::<Vec<_>>();
    let uploads: Vec<_> = [names("ours"), names("raw")]
        .concat()
        .iter()
        .map(|id| {
            upload(
                &s.team,
                id,
                &json!([click(now()), console(now(), "log", "x")]),
            )
        })
        .collect();
    s.store(&uploads).await;
    let ours = async {
        for id in names("ours") {
            delete(&s, &id).await;
        }
    };
    let raw = names("raw").into_iter().map(|id| {
        let raw = s.context.clickhouse.statement(
            "DELETE FROM replay_blocks WHERE team_id = {team:Int64} AND session_id = {id:String}",
        );
        raw.param("team", s.team.id).param("id", id).execute()
    });
    let raw = futures::stream::iter(raw).buffer_unordered(4);
    let ((), raw) = tokio::join!(ours, raw.collect::<Vec<_>>());
    assert!(raw.iter().all(Result::is_ok));
    let left = s.rows().await;
    // How often it happened, for whoever wants to know if it still does.
    println!("{} of {count} plain deletes were lost", left.len());
    assert!(
        left.iter().all(|row| row.session_id.starts_with("raw")),
        "{left:?}"
    );
    assert_eq!(s.log_count().await, count);
}

/// A deletion that ends anywhere, then the job, then the deletion again.
#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_deletion_is_erased_too() {
    at_every_point(async |count| {
        let s = warm_setup().await;
        let uploads = ["a", "b", "c"].map(|id| upload(&s.team, id, &json!([click(now())])));
        s.store(&uploads).await;
        delete(&s, "a").await;
        let is_done = poll_times(delete(&s, "b"), count).await.is_some();
        s.erase(25).await;
        delete(&s, "b").await;
        s.erase(25).await;
        let row = &s.rows().await[0];
        let file = s.blobs.0.lock().unwrap()[&row.location].clone();
        assert!(
            file[..row.offset as usize].iter().all(|byte| *byte == 0),
            "{count}"
        );
        s.check_files().await;
        !is_done
    })
    .await;
}
