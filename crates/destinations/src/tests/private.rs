//! Nothing that people type in, and nothing in an event, leads into the own network.

use app_core::network::PRIVATE;
use app_core::testing::Trap;

use super::*;

#[tokio::test]
async fn destinations_do_not_call_this_machine() {
    let world = World::new().await.strict();
    let trap = Trap::new().await;
    let who = format!("Test {}", world.team.id);
    for (number, url) in trap.urls().iter().enumerate() {
        for template in [
            "webhook",
            "http",
            "slack",
            "discord",
            "teams",
            "mattermost",
            "ntfy",
        ] {
            let new = json!({"name": "a", "template_id": template, "inputs": {"url": url,
                "text": "a", "content_type": "a/b"}});
            let test = world
                .call(&who, "POST", "destinations/test", new.clone())
                .await;
            // Those of a name are found out when they are looked up.
            match test {
                (StatusCode::OK, result) => {
                    assert_eq!(result["error"], PRIVATE, "{url}");
                    assert_eq!(
                        (&result["ok"], &result["answer"]),
                        (&json!(false), &json!(""))
                    );
                }
                (status, error) => {
                    assert_eq!(
                        (status, &error["attr"]),
                        (400.try_into().unwrap(), &json!("inputs.url"))
                    );
                    let saved = world.call(&who, "POST", "destinations", new).await.0;
                    assert_eq!(saved, StatusCode::BAD_REQUEST, "{url}");
                }
            }
        }
        // An address that comes with the event cannot be checked before.
        let inputs = json!({"url": "{event.properties.to}"});
        let new = json!({"name": number.to_string(), "template_id": "webhook", "inputs": inputs});
        let id = world.ok("POST", "destinations", new).await["id"].clone();
        let sql = "INSERT INTO destination_deliveries
            (destination_id, event_uuid, event, event_timestamp, event_data)
            VALUES ($1, $2, '$error_tracking_issue_created', now(), $3)";
        let uuid: Uuid = id.as_str().unwrap().parse().unwrap();
        let data = json!({"distinct_id": "a", "properties": {"to": url}});
        let row = sqlx::query(sql).bind(uuid).bind(Uuid::new_v4()).bind(data);
        row.execute(&world.context.postgres).await.unwrap();
        world.deliver(&id).await;
        let path = format!("destinations/{}/deliveries", id.as_str().unwrap());
        let page = world.ok("GET", &path, Value::Null).await;
        let row = &page["results"][0];
        // It is not tried again.
        assert_eq!(
            (&row["status"], &row["error"]),
            (&json!("failed"), &json!(PRIVATE)),
            "{url}"
        );
    }
    assert_eq!(trap.connections(), 0);
}

#[tokio::test]
async fn batch_exports_do_not_call_this_machine() {
    let world = World::new().await.strict();
    let trap = Trap::new().await;
    let who = format!("Test {}", world.team.id);
    for url in trap.urls() {
        let new = json!({"name": "a", "interval": "hour", "format": "jsonl", "bucket": "b",
            "endpoint": url, "access_key_id": "k", "secret_access_key": "s"});
        match world
            .call(&who, "POST", "batch_exports/test", new.clone())
            .await
        {
            (StatusCode::OK, result) => {
                assert_eq!(result, json!({"ok": false, "error": PRIVATE}), "{url}");
            }
            (status, error) => {
                let wanted = (StatusCode::BAD_REQUEST, &json!("endpoint"));
                assert_eq!((status, &error["attr"]), wanted, "{url}");
                let saved = world.call(&who, "POST", "batch_exports", new).await.0;
                assert_eq!(saved, StatusCode::BAD_REQUEST, "{url}");
                continue;
            }
        }
        let made = world.ok("POST", "batch_exports", new).await;
        let export = row(&world, made["id"].as_str().unwrap().parse().unwrap()).await;
        let stop = CancellationToken::new();
        let written = export::write(
            &world.context,
            &export,
            hour(1),
            hour(2),
            export::PART_ROWS,
            &stop,
        )
        .await;
        assert_eq!(written.err().as_deref(), Some(PRIVATE), "{url}");
    }
    assert_eq!(trap.connections(), 0);
}
