//! What every [`BlobStore`] has to do. Belongs next to the other checks in
//! `app_core::testing`.

use app_core::blob::{BlobError, BlobStore};
use app_core::testing::MemoryBlobs;
use bytes::Bytes;

/// The store is empty. Leaves one file.
pub async fn check(store: &dyn BlobStore) {
    let put = async |key: &str, data: &'static [u8]| {
        store.put(key, Bytes::from_static(data)).await.unwrap();
    };
    let get = async |key: &str, range| store.get(key, range).await;
    let list = async |prefix: &str, after: &str, limit| {
        let keys = store.list(prefix, after, limit).await;
        keys.unwrap()
    };

    // Every byte, ranges, and replacing.
    let all: Vec<u8> = (0..=255).cycle().take(3_000_000).collect();
    let all = Bytes::from(all);
    store.put("replay/d/big", all.clone()).await.unwrap();
    assert_eq!(get("replay/d/big", 0..3_000_000).await.unwrap(), all);
    let middle = get("replay/d/big", 1_000_001..1_000_300).await.unwrap();
    assert_eq!(middle, all.slice(1_000_001..1_000_300));
    assert_eq!(get("replay/d/big", 5..5).await.unwrap(), "");
    put("replay/d/big", b"small").await;
    assert_eq!(get("replay/d/big", 0..5).await.unwrap(), "small");

    assert_eq!(store.size("replay/d/big").await.unwrap(), 5);
    let missing = store.size("replay/d/none").await;
    assert!(matches!(missing, Err(BlobError::NotFound)));

    // Ranges that do not fit are errors, never short data.
    #[expect(clippy::reversed_empty_ranges)]
    for range in [0..6, 5..6, 6..6, 100..200, 3..2] {
        let result = get("replay/d/big", range.clone()).await;
        assert!(matches!(result, Err(BlobError::Storage(_))), "{range:?}");
    }
    for range in [0..1, 0..0] {
        let missing = get("replay/d/none", range).await;
        assert!(matches!(missing, Err(BlobError::NotFound)));
    }
    let directory = get("replay/d", 0..1).await;
    assert!(matches!(directory, Err(BlobError::NotFound)));

    put("replay/empty", b"").await;
    assert_eq!(get("replay/empty", 0..0).await.unwrap(), "");

    for key in ["", "/a", "a/../b", "a//b", "~x"] {
        let invalid = |result| matches!(result, Err(BlobError::InvalidKey));
        assert!(invalid(store.put(key, Bytes::new()).await), "{key}");
        assert!(invalid(store.delete(key).await), "{key}");
        assert!(invalid(get(key, 0..0).await.map(|_| ())), "{key}");
    }

    // Lists.
    put("other/a", b"1").await;
    put("replay/e/2", b"1").await;
    put("replay/e/1", b"1").await;
    put("replay/f", b"1").await;
    let replay = [
        "replay/d/big",
        "replay/e/1",
        "replay/e/2",
        "replay/empty",
        "replay/f",
    ];
    assert_eq!(list("replay/", "", 100).await, replay);
    assert_eq!(list("replay/", "", 2).await, replay[..2]);
    assert_eq!(list("replay/", "replay/e/1", 100).await, replay[2..]);
    assert_eq!(list("replay/", "replay/e/1x", 1).await, replay[2..3]);
    assert_eq!(list("replay/e", "", 100).await, replay[1..4]);
    assert_eq!(list("replay/e/", "", 100).await, replay[1..3]);
    assert_eq!(list("", "", 1).await, ["other/a"]);
    assert_eq!(list("nothing/", "", 100).await, [""; 0]);
    assert_eq!(list("replay/", "replay/f", 100).await, [""; 0]);

    // Readers see the old or the new data, whole.
    put("replay/f", &[1; 1000]).await;
    let write = async {
        for _ in 0..20 {
            put("replay/f", &[2; 1000]).await;
            put("replay/f", &[1; 1000]).await;
        }
    };
    let read = async {
        for _ in 0..100 {
            let data = get("replay/f", 0..1000).await.unwrap();
            assert!(data.iter().all(|byte| *byte == data[0]));
        }
    };
    tokio::join!(write, read);

    for key in replay {
        store.delete(key).await.unwrap();
        store.delete(key).await.unwrap();
        assert!(matches!(get(key, 0..0).await, Err(BlobError::NotFound)));
    }
    assert_eq!(list("", "", 100).await, ["other/a"]);
}

#[tokio::test]
async fn the_fake_meets_the_contract() {
    check(&MemoryBlobs::default()).await;
}
