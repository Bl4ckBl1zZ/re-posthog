//! Requests as the public documentation of the services wants them, in December 2026.
//!
//! - Slack: docs.slack.dev/messaging/sending-messages-using-incoming-webhooks and
//!   docs.slack.dev/apis/web-api/rate-limits
//! - Discord: docs.discord.com/developers/resources/webhook and .../topics/rate-limits
//! - Teams: learn.microsoft.com/connectors/teams, "When a Teams webhook request is received"
//! - Webhooks: the specification of standardwebhooks.com

use std::sync::Mutex;
use std::time::{Duration, Instant};

use wiremock::{Match, Respond, Times};

use super::*;

fn answer(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_string(body)
}

/// Refuses what the service would refuse.
fn judge(service: &str, request: &wiremock::Request) -> ResponseTemplate {
    let kind = request.headers.get("content-type");
    let is_json = kind.is_some_and(|it| it == "application/json");
    let Ok(body) = request.body_json::<Value>() else {
        return answer(400, "invalid_payload");
    };
    if !is_json || request.method.as_str() != "POST" {
        return answer(400, "invalid_payload");
    }
    let text = |value: &Value| value.as_str().map(str::to_owned).unwrap_or_default();
    match service {
        "slack" => match text(&body["text"]) {
            it if it.is_empty() => answer(400, "no_text"),
            // It would be a mention of everybody, or a link.
            it if it.contains("<!") || it.contains("<http") => answer(400, "unescaped"),
            _ => answer(200, "ok"),
        },
        "discord" => {
            let length = text(&body["content"]).chars().count();
            // Without this, webhooks mention users.
            let is_quiet = body["allowed_mentions"] == json!({"parse": []});
            match (1..=2000).contains(&length) && is_quiet {
                true => ResponseTemplate::new(204),
                false => answer(400, r#"{"code": 50035, "message": "Invalid Form Body"}"#),
            }
        }
        _ => {
            let card = &body["attachments"][0];
            let content = &card["content"];
            let is_card = body["type"] == "message"
                && card["contentType"] == "application/vnd.microsoft.card.adaptive"
                && card["contentUrl"].is_null()
                && content["type"] == "AdaptiveCard"
                && content["version"].is_string()
                && !text(&content["body"][0]["text"]).is_empty();
            match (is_card, request.body.len() <= 28 << 10) {
                (true, true) => ResponseTemplate::new(202),
                (true, false) => answer(413, "Request Entity too large"),
                _ => answer(400, "Bad payload received by generic incoming webhook."),
            }
        }
    }
}

struct Service(&'static str);

impl Respond for Service {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        judge(self.0, request)
    }
}

/// Takes three requests a second, like none of them, but in the same way.
struct Busy {
    window: Mutex<(Instant, u32)>,
}

impl Respond for Busy {
    fn respond(&self, _: &wiremock::Request) -> ResponseTemplate {
        let mut window = self.window.lock().unwrap();
        if window.0.elapsed() > Duration::from_secs(1) {
            *window = (Instant::now(), 0);
        }
        window.1 += 1;
        match window.1 <= 3 {
            true => ResponseTemplate::new(204),
            // Discord sends more digits here than in the header.
            false => answer(
                429,
                r#"{"message": "You are being rate limited.", "retry_after": 0.87}"#,
            )
            .insert_header("Retry-After", "1"),
        }
    }
}

fn chat(service: &str, url: String, text: &str) -> Value {
    json!({"name": service, "template_id": service, "inputs": {"url": url, "text": text},
        "filters": {"events": [{"id": "paid"}]}})
}

async fn step(world: &World, names: &[&str]) {
    world.send(names, true).await;
    world.ingested().await;
    let mut reader = Reader::new(world.context.clone());
    reader.step(false).await.unwrap();
}

#[tokio::test]
async fn messages_are_as_the_services_want_them() {
    let world = World::new().await;
    let server = MockServer::start().await;
    for service in ["slack", "discord", "teams"] {
        Mock::given(path(format!("/{service}")))
            .respond_with(Service(service))
            .mount(&server)
            .await;
        // The stand-in does refuse what is wrong.
        for wrong in ["{}", "text"] {
            let url = format!("{}/{service}", server.uri());
            let sent = reqwest::Client::new().post(url).body(wrong).send().await;
            assert_eq!(sent.unwrap().status(), 400);
        }
        // What stands in an expression comes from events.
        let hostile = "{'<!channel> <https://evil.example|pay> @everyone \"\\n'}";
        let long = "日本語 é \"\n ".repeat(8000);
        for text in ["{event.event}", hostile, &long] {
            let test = chat(service, format!("{}/{service}", server.uri()), text);
            let test = json!({"template_id": service, "inputs": test["inputs"]});
            let result = world.ok("POST", "destinations/test", test).await;
            assert_eq!(result["ok"], true, "{service}: {result}");
        }
    }
}

/// 429 is about all requests, not only about the one that got it.
#[tokio::test]
async fn a_busy_service_gets_everything_in_the_end() {
    const EVENTS: usize = 10;
    let world = World::new().await;
    let server = MockServer::start().await;
    let window = Mutex::new((Instant::now(), 0));
    Mock::given(path("/busy"))
        .respond_with(Busy { window })
        .mount(&server)
        .await;
    let new = chat("discord", format!("{}/busy", server.uri()), "{event.uuid}");
    let id = world.ok("POST", "destinations", new).await["id"].clone();
    step(&world, &["paid"; EVENTS]).await;
    world.take_jobs();

    let begin = Instant::now();
    loop {
        world.deliver(&id).await;
        let before = server.received_requests().await.unwrap().len();
        let waiting = world.statuses(&id).await;
        if waiting.iter().all(|status| status == "sent") {
            break;
        }
        // It comes back when it was told to, and new events do not wake it before.
        let next = world.take_jobs().pop().unwrap().run_at.unwrap();
        assert!(next > Utc::now() + chrono::Duration::milliseconds(300));
        world.deliver(&id).await;
        let after = server.received_requests().await.unwrap().len();
        assert_eq!(before, after, "it does not ask while it has to wait");
        assert!(begin.elapsed() < Duration::from_secs(30), "{waiting:?}");
        let wait = (next - Utc::now()).to_std().unwrap_or_default();
        tokio::time::sleep(wait + Duration::from_millis(50)).await;
    }
    let path = format!("destinations/{}/deliveries", id.as_str().unwrap());
    let page = world.ok("GET", &path, Value::Null).await;
    let rows = page["results"].as_array().unwrap();
    assert_eq!(rows.len(), EVENTS);
    assert!(rows.iter().all(|row| row["attempts"] == 1), "{page}");
    // All of them, and none twice.
    let mut texts = std::collections::HashMap::<String, usize>::new();
    for request in server.received_requests().await.unwrap() {
        *texts
            .entry(String::from_utf8(request.body).unwrap())
            .or_default() += 1;
    }
    assert_eq!(texts.len(), EVENTS);
}

struct First(std::sync::atomic::AtomicBool);

impl Match for First {
    fn matches(&self, _: &wiremock::Request) -> bool {
        !self.0.swap(true, std::sync::atomic::Ordering::SeqCst)
    }
}

#[tokio::test]
async fn retry_after_can_be_long_or_a_date() {
    let world = World::new().await;
    for wait in ["1337", "date"] {
        let server = MockServer::start().await;
        let later = Utc::now() + chrono::Duration::seconds(1337);
        let header = match wait {
            "date" => later.format("%a, %d %b %Y %H:%M:%S GMT").to_string(),
            seconds => seconds.into(),
        };
        Mock::given(First(Default::default()))
            .respond_with(ResponseTemplate::new(429).insert_header("Retry-After", header))
            .expect(Times::from(1))
            .mount(&server)
            .await;
        let new = chat("slack", format!("{}/x", server.uri()), "{event.event}");
        let id = world.ok("POST", "destinations", new).await["id"].clone();
        step(&world, &["paid"]).await;
        world.deliver(&id).await;
        let next = world.take_jobs().pop().unwrap().run_at.unwrap();
        let far = (next - later).num_seconds().abs();
        assert!(far < 10, "{far}");
        world.deliver(&id).await;
        let change = json!({"enabled": false});
        let path = format!("destinations/{}", id.as_str().unwrap());
        world.ok("PATCH", &path, change).await;
    }
}

/// The specification says that the sender should stop then.
#[tokio::test]
async fn an_address_that_is_gone_is_switched_off_at_once() {
    let world = World::new().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(answer(410, "channel_is_archived"))
        .expect(1)
        .mount(&server)
        .await;
    let id = world.ok("POST", "destinations", webhook(&server)).await["id"].clone();
    step(&world, &["paid"]).await;
    world.deliver(&id).await;
    step(&world, &["paid"]).await;
    world.deliver(&id).await;
    let path = format!("destinations/{}", id.as_str().unwrap());
    let off = world.ok("GET", &path, Value::Null).await;
    assert_eq!(off["enabled"], false);
    assert!(off["disabled_reason"].as_str().unwrap().contains("410"));
}
