//! Things that happen at the same time. One side is stopped at every point where it
//! waits, while the other runs from beginning to end.

use app_core::blob::BlobStore;
use futures::{FutureExt, StreamExt};
use std::future::Future;
use tokio_util::sync::CancellationToken;

use super::crashes::poll_times;
use super::jobs::expiring;
use super::*;
use crate::import::import;
use crate::jobs::{clean_files, expire_recordings};
use crate::store::{Sessions, remove_deleted};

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
        let s = setup().await;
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
        let s = setup().await;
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
        let mut expire = Box::pin(expire.fuse());
        let early = poll_times(&mut expire, count).await;
        // The request has time to finish first, unless the lock holds it back. It goes on
        // while the job ends, as it would in the server.
        let (done, wait) = tokio::sync::oneshot::channel::<()>();
        let (status, ()) = tokio::join!(
            async {
                let status = add.await;
                drop(done);
                status
            },
            async {
                if early.is_none() {
                    let _ = tokio::time::timeout(Duration::from_millis(700), wait).await;
                    expire.await.unwrap();
                }
            }
        );
        // The hourly job of another test may have been first.
        let exists = !s.rows().await.is_empty();
        assert_eq!(
            status == StatusCode::NO_CONTENT,
            exists,
            "{count}: {status}"
        );
        early.is_none()
    })
    .await;
}

/// Uploads, copies, expiry and cleaning together. Everything that should stay is whole.
#[tokio::test(flavor = "multi_thread")]
async fn cleaning_while_writing() {
    let s = setup().await;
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
            // Files of now are young, so none may go, also if its rows are not there yet.
            clean_files(&s.context, &CancellationToken::new(), Utc::now())
                .await
                .unwrap();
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
    let later = Utc::now() + chrono::TimeDelta::hours(25);
    clean_files(&s.context, &CancellationToken::new(), later)
        .await
        .unwrap();
    s.check_files().await;
    assert_eq!(s.blobs.list("replay/", "", 1000).await.unwrap().len(), 50);
}
