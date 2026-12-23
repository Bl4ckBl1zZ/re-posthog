use app_core::blob::BlobStore;

use super::*;

async fn snapshots(s: &Setup, path: &str, encoding: &str) -> Answer {
    let team = s.team.id;
    let request = Request::builder()
        .uri(format!("/api/projects/{team}/session_recordings/{path}"))
        .header(header::AUTHORIZATION, format!("Test {team}"))
        .header(header::ACCEPT_ENCODING, encoding);
    super::request(&s.context, request.body(Body::empty()).unwrap()).await
}

#[tokio::test]
async fn compressed_or_not() {
    let s = setup().await;
    let uploads: Vec<_> = (0..30)
        .map(|n| {
            let text = format!("{n}\0é").repeat(20_000);
            upload(
                &s.team,
                "s",
                &json!([{"type": 2, "timestamp": now() + n, "data": text}]),
            )
        })
        .collect();
    // Several files.
    for uploads in uploads.chunks(11) {
        s.store(uploads).await;
    }
    let expected: Vec<String> = uploads.iter().flat_map(lines).collect();
    let expected = expected.join("\n") + "\n";
    let plain = snapshots(&s, "s/snapshots", "gzip, br").await;
    assert_eq!(plain.status, StatusCode::OK);
    assert!(plain.headers.get(header::CONTENT_ENCODING).is_none());
    assert_eq!(plain.headers[header::CONTENT_TYPE], "application/x-ndjson");
    assert!(plain.body == expected.as_bytes(), "in the order of time");
    let packed = snapshots(&s, "s/snapshots", "gzip, zstd").await;
    assert_eq!(packed.headers[header::CONTENT_ENCODING], "zstd");
    assert_eq!(packed.headers[header::VARY], "accept-encoding");
    // Not even the browser keeps them, as they can be deleted.
    for answer in [&plain, &packed] {
        assert_eq!(answer.headers[header::CACHE_CONTROL], "private, no-store");
    }
    assert!(packed.body.len() * 10 < plain.body.len());
    assert!(zstd::decode_all(&packed.body[..]).unwrap() == expected.as_bytes());
}

#[tokio::test]
async fn in_pieces() {
    let s = setup().await;
    let start = now();
    let uploads: Vec<_> = (0..10_u8)
        .map(|n| {
            let ms = i64::from(n / 2) * 100;
            // Two blocks at each time.
            let mut upload = upload(
                &s.team,
                "s",
                &json!([click(start + ms), click(start + 1000)]),
            );
            upload.window_id = format!("w{}", n % 2);
            // ClickHouse sorts ids by their second half. By `now_v7` it is random as
            // soon as a millisecond has passed.
            upload.uuid = Uuid::from_u64_pair(u64::from(20 - n), n.into());
            upload
        })
        .collect();
    s.store(&uploads).await;

    let (mut found, mut after) = (vec![], String::new());
    loop {
        let page = s.get(&format!("/s/blocks?limit=3{after}")).await;
        found.extend(page["results"].as_array().unwrap().clone());
        let Some(next) = page["next"].as_str() else {
            break;
        };
        after = format!("&after={next}");
    }
    let ids: Vec<_> = found.iter().map(|block| block["id"].clone()).collect();
    let expected: Vec<_> = uploads.iter().map(|upload| json!(upload.uuid)).collect();
    assert_eq!(ids, expected);
    assert_eq!(
        (&found[0]["event_count"], &found[0]["window_id"]),
        (&json!(2), &json!("w0"))
    );
    let first: DateTime<Utc> = found[2]["first_timestamp"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(first, time(start + 100));
    assert!(found[0]["size"].as_u64().unwrap() > 0);

    // Ranges that share a border have each block once.
    let mut all = vec![];
    for (from, to) in [(0, 100), (100, 250), (250, 5000)] {
        let path = format!("/s/snapshots?start={}&end={}", start + from, start + to);
        let part = s.call(Method::GET, &path, None).await;
        all.extend(sorted_lines(&part.body));
    }
    all.sort_unstable();
    assert_eq!(all, s.played("s").await);
    let nothing = s
        .call(Method::GET, "/s/snapshots?start=5&end=6", None)
        .await;
    assert_eq!((nothing.status, nothing.body.len()), (StatusCode::OK, 0));
    for path in ["/none/snapshots", "/none/blocks", "/none"] {
        assert_eq!(
            s.call(Method::GET, path, None).await.status,
            StatusCode::NOT_FOUND
        );
    }
}

async fn three_files() -> (Setup, Vec<CapturedReplay>, Vec<String>) {
    let s = setup().await;
    let uploads: Vec<_> = (0..3)
        .map(|n| upload(&s.team, "s", &json!([click(now() + n)])))
        .collect();
    for upload in &uploads {
        s.store(std::slice::from_ref(upload)).await;
    }
    let files = s.rows().await;
    let file = |upload: &CapturedReplay| {
        let row = files.iter().find(|row| row.block_id == upload.uuid);
        row.unwrap().location.clone()
    };
    let files = uploads.iter().map(file).collect();
    (s, uploads, files)
}

#[tokio::test]
async fn a_missing_file_is_a_gap() {
    let (s, uploads, files) = three_files().await;
    s.blobs.delete(&files[1]).await.unwrap();
    for encoding in ["zstd", "gzip"] {
        let part = snapshots(&s, "s/snapshots", encoding).await;
        assert_eq!(part.status, StatusCode::OK);
        let text = match encoding {
            "zstd" => zstd::decode_all(&part.body[..]).unwrap(),
            _ => part.body.to_vec(),
        };
        let mut expected = [lines(&uploads[0]), lines(&uploads[2])].concat();
        expected.sort_unstable();
        assert_eq!(sorted_lines(&text), expected);
    }
    let blocks = s.get("/s/blocks").await;
    let missing: Vec<_> = (0..3)
        .map(|n| &blocks["results"][n]["is_missing"])
        .collect();
    assert_eq!(missing, [false, true, false]);
}

#[tokio::test]
async fn a_damaged_file_is_an_error_and_not_an_end() {
    let (s, _, files) = three_files().await;
    let damage = async |file: &str| s.blobs.put(file, Bytes::from("x")).await.unwrap();
    // The second file: the answer has begun, so it breaks off.
    damage(&files[1]).await;
    let team = s.team.id;
    let request = || {
        Request::builder()
            .uri(format!(
                "/api/projects/{team}/session_recordings/s/snapshots"
            ))
            .header(header::AUTHORIZATION, format!("Test {team}"))
            .body(Body::empty())
            .unwrap()
    };
    let router = crate::routes()
        .split_for_parts()
        .0
        .with_state(s.context.clone());
    let response = router.clone().oneshot(request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.into_body().collect().await.is_err());
    // The first one.
    damage(&files[0]).await;
    let response = router.oneshot(request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}
