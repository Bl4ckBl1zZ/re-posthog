//! Comments on the things of a project.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{Person, Server};

struct Room {
    server: Server,
    organization: Uuid,
    project: i64,
    ann: Person,
    ben: Person,
    /// Of the first environment.
    path: String,
    /// Of the second one.
    beside: String,
}

async fn room() -> Room {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let ann = server.member(organization, 8).await;
    let ben = server.member(organization, 1).await;
    let (project, teams) = server.project(organization, true, 2).await;
    server
        .project_member(organization, project, ben.id, false)
        .await;
    sqlx::query("UPDATE users SET email_verified_at = now() WHERE id = ANY($1)")
        .bind([ann.id, ben.id])
        .execute(&server.pool)
        .await
        .unwrap();
    let path = |team| format!("/api/projects/{team}/comments/");
    Room {
        path: path(teams[0]),
        beside: path(teams[1]),
        server,
        organization,
        project,
        ann,
        ben,
    }
}

fn about(content: &str) -> Value {
    json!({ "scope": "Insight", "item_id": "12", "content": content })
}

impl Room {
    async fn write(&self, who: &Person, body: Value) -> Value {
        let made = self.server.post(&who.cookie, &self.path, body).await;
        made.expect(201).body
    }

    async fn list(&self, who: &Person, path: &str, more: &str) -> Value {
        let path = format!("{path}?scope=Insight&item_id=12{more}");
        self.server.get(&who.cookie, &path).await.expect(200).body
    }

    async fn count(&self) -> i64 {
        let path = format!("{}count/?scope=Insight&item_id=12", self.path);
        let reply = self.server.get(&self.ann.cookie, &path).await;
        reply.expect(200).body["count"].as_i64().unwrap()
    }

    fn one(&self, comment: &Value, end: &str) -> String {
        format!("{}{}/{end}", self.path, comment["id"].as_str().unwrap())
    }
}

fn contents(list: &Value) -> Vec<&str> {
    let all = list["results"].as_array().unwrap().iter();
    all.map(|comment| comment["content"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn threads_with_their_answers() {
    let room = room().await;
    let first = room.write(&room.ann, about("first")).await;
    let second = room.write(&room.ben, about("second")).await;
    let mut answer = about("answer");
    answer["source_comment"] = first["id"].clone();
    let answer = room.write(&room.ben, answer).await;
    assert_eq!(answer["source_comment"], first["id"]);
    // An answer to an answer is in the same thread.
    let mut again = about("again");
    again["source_comment"] = answer["id"].clone();
    let again = room.write(&room.ann, again).await;
    assert_eq!(again["source_comment"], first["id"]);
    // Of something else, and somewhere else.
    let mut other = about("other");
    other["item_id"] = json!("13");
    let other = room.write(&room.ann, other).await;
    let mut wrong = about("x");
    wrong["source_comment"] = other["id"].clone();
    let wrong = room.server.post(&room.ann.cookie, &room.path, wrong).await;
    assert_eq!(wrong.expect(400).body["attr"], "source_comment");

    for path in [&room.path, &room.beside] {
        let all = room.list(&room.ben, path, "").await;
        assert_eq!(contents(&all), ["first", "answer", "again", "second"]);
        assert_eq!(all["older"], 0);
    }
    let newest = room.list(&room.ben, &room.path, "&limit=1").await;
    assert_eq!(contents(&newest), ["second"]);
    assert_eq!(newest["older"], 1);
    assert_eq!(room.count().await, 4);
    assert_eq!(second["created_by"]["uuid"], json!(room.ben.uuid));

    // With the first one, its answers are out of sight too, and come back with it.
    let gone = |deleted: bool| {
        let body = json!({ "deleted": deleted });
        let path = room.one(&first, "");
        room.server.call(&room.ann.cookie, "PATCH", &path, body)
    };
    gone(true).await.expect(200);
    let left = room.list(&room.ann, &room.path, "").await;
    assert_eq!(contents(&left), ["second"]);
    assert_eq!(room.count().await, 1);
    gone(false).await.expect(200);
    assert_eq!(room.count().await, 4);
}

#[tokio::test]
async fn recordings_with_comments() {
    let room = room().await;
    let write = async |item: &str, content: &str, time: Value| {
        let body = json!({ "scope": "Replay", "item_id": item, "content": content,
            "item_time": time });
        room.write(&room.ann, body).await
    };
    let moment = "2026-12-01T10:00:01.250Z";
    let first = write("a", "It hangs HERE 100%", json!(moment)).await;
    let time = |value: &Value| {
        let text = value["item_time"].as_str().unwrap();
        chrono::DateTime::parse_from_rfc3339(text).unwrap()
    };
    let expected = chrono::DateTime::parse_from_rfc3339(moment).unwrap();
    assert_eq!(time(&first), expected);
    assert!(write("b", "nice", Value::Null).await["item_time"].is_null());
    let answer = json!({ "scope": "Replay", "item_id": "a", "content": "me too",
        "source_comment": first["id"] });
    room.write(&room.ann, answer).await;
    write("a", "another", Value::Null).await;
    room.write(&room.ann, about("not a recording")).await;
    let bad = json!({ "scope": "Replay", "item_id": "a", "content": "x", "item_time": "1:23" });
    room.server
        .post(&room.ann.cookie, &room.path, bad)
        .await
        .expect(400);

    let items = async |who: &Person, path: &str, more: &str| {
        let path = format!("{path}items/?scope=Replay{more}");
        room.server.get(&who.cookie, &path).await
    };
    let short = |body: &Value| -> Vec<Value> {
        let all = body["results"].as_array().unwrap().iter();
        all.map(|one| json!([one["item_id"], one["count"]]))
            .collect()
    };
    // From all environments of the project, and the newest first.
    for path in [&room.path, &room.beside] {
        let all = items(&room.ben, path, "").await.expect(200).body;
        assert_eq!(short(&all), [json!(["a", 3]), json!(["b", 1])]);
        assert_eq!(all["has_more"], false);
    }
    let page = items(&room.ben, &room.path, "&limit=1")
        .await
        .expect(200)
        .body;
    assert_eq!(
        (short(&page), &page["has_more"]),
        (vec![json!(["a", 3])], &json!(true))
    );
    let next = items(&room.ben, &room.path, "&limit=1&offset=1").await;
    assert_eq!(short(&next.expect(200).body), [json!(["b", 1])]);
    for (search, found) in [("here", 1), ("100%25", 1), ("1%25", 0), ("_", 0)] {
        let more = format!("&search={search}");
        let body = items(&room.ben, &room.path, &more).await.expect(200).body;
        assert_eq!(short(&body).len(), found, "{search}");
    }
    // Answers go with their thread.
    let path = room.one(&first, "");
    let gone = json!({ "deleted": true });
    let gone = room
        .server
        .call(&room.ann.cookie, "PATCH", &path, gone)
        .await;
    gone.expect(200);
    let left = items(&room.ben, &room.path, "").await.expect(200).body;
    assert_eq!(short(&left), [json!(["a", 1]), json!(["b", 1])]);

    let stranger = room.server.organization().await;
    let stranger = room.server.member(stranger, 15).await;
    items(&stranger, &room.path, "").await.expect(404);
}

#[tokio::test]
async fn only_the_author_changes_a_comment() {
    let room = room().await;
    let comment = room.write(&room.ben, about("teh text")).await;
    let path = room.one(&comment, "");
    let patch = |who: &Person, body| room.server.call(&who.cookie, "PATCH", &path, body);
    // Not even an administrator.
    for body in [json!({ "content": "x" }), json!({ "deleted": true })] {
        patch(&room.ann, body).await.expect(403);
    }
    let same = patch(&room.ben, json!({ "content": "teh text" })).await;
    assert_eq!(same.expect(200).body["version"], 0);
    let new = patch(&room.ben, json!({ "content": " the text " })).await;
    let new = new.expect(200).body;
    assert_eq!(
        (&new["content"], &new["version"]),
        (&json!("the text"), &json!(1))
    );
    patch(&room.ben, json!({ "content": " " }))
        .await
        .expect(400);

    let stranger = room.server.organization().await;
    let stranger = room.server.member(stranger, 15).await;
    patch(&stranger, json!({ "deleted": true }))
        .await
        .expect(404);
    patch(&room.ben, json!({ "deleted": true }))
        .await
        .expect(200);
    // To all others it is gone.
    patch(&room.ann, json!({ "deleted": false }))
        .await
        .expect(404);
    patch(&room.ben, json!({ "content": "x" }))
        .await
        .expect(404);
}

#[tokio::test]
async fn tasks_and_reactions() {
    let room = room().await;
    let comment = room.write(&room.ann, about("not a task")).await;
    let post = |comment: &Value, end: &str, body| {
        let path = room.one(comment, end);
        room.server.post(&room.ben.cookie, &path, body)
    };
    post(&comment, "complete/", Value::Null).await.expect(409);
    let mut task = about("do it");
    task["is_task"] = json!(true);
    let task = room.write(&room.ann, task).await;
    let done = post(&task, "complete/", Value::Null).await.expect(200).body;
    assert_eq!(done["completed_by"]["uuid"], json!(room.ben.uuid));
    assert_eq!(room.count().await, 1, "a task that is done does not count");
    let open = post(&task, "reopen/", Value::Null).await.expect(200).body;
    assert!(open["completed_at"].is_null() && open["completed_by"].is_null());

    let react = |emoji: &str, on: bool| {
        let body = json!({ "emoji": emoji, "on": on });
        post(&comment, "reactions/", body)
    };
    for _ in 0..2 {
        let reply = react("👍", true).await.expect(200).body;
        assert_eq!(reply["reactions"][0]["emoji"], "👍");
        assert_eq!(reply["reactions"][0]["users"].as_array().unwrap().len(), 1);
    }
    let none = react("👍", false).await.expect(200).body;
    assert_eq!(none["reactions"], json!([]));
    for bad in ["", "ok", "<b>", "é"] {
        react(bad, true).await.expect(400);
    }
}

#[tokio::test]
async fn who_is_mentioned_gets_a_mail() {
    let room = room().await;
    let mut body = about("@Somebody look");
    body["mentions"] = json!([room.ben.uuid, room.ann.uuid, room.ben.uuid]);
    let comment = room.write(&room.ann, body.clone()).await;
    assert_eq!(comment["mentions"].as_array().unwrap().len(), 2);
    let mail = room.server.mail_to(&room.ben.email).await;
    assert!(mail.subject.contains("mentioned you"));
    let link = format!(
        "/insights/12#panel=discussion:{}",
        comment["id"].as_str().unwrap()
    );
    assert!(mail.text.contains(&link), "{}", mail.text);
    assert!(
        room.server.mails_to(&room.ann.email).is_empty(),
        "by themselves"
    );

    // Whoever is in it already gets no second one, and nobody who has turned them off.
    let path = room.one(&comment, "");
    let edit = json!({ "content": "again", "mentions": [room.ben.uuid] });
    let edit = room.server.call(&room.ann.cookie, "PATCH", &path, edit);
    edit.await.expect(200);
    let off = json!({ "settings": { "notifications": { "mentions": false } } });
    let off = room
        .server
        .call(&room.ben.cookie, "PATCH", "/api/users/@me/", off);
    off.await.expect(200);
    room.write(&room.ann, body.clone()).await;
    // By now a mail would be there: this one is sent after them.
    body["mentions"] = json!([room.ann.uuid]);
    room.write(&room.ben, body.clone()).await;
    room.server.mail_to(&room.ann.email).await;
    assert_eq!(room.server.mails_to(&room.ben.email).len(), 1);

    // Nobody who cannot open the project.
    let outside = room.server.member(room.organization, 1).await;
    body["mentions"] = json!([outside.uuid]);
    let refused = room.server.post(&room.ann.cookie, &room.path, body.clone());
    assert_eq!(refused.await.expect(400).body["attr"], "mentions");
    room.server
        .get(&outside.cookie, &format!("{}?scope=A&item_id=1", room.path))
        .await
        .expect(404);
    room.server
        .project_member(room.organization, room.project, outside.id, false)
        .await;
    room.write(&room.ann, body).await;
}

#[tokio::test]
async fn the_history_says_that_somebody_commented() {
    let room = room().await;
    let comment = room.write(&room.ben, about("a secret plan")).await;
    let path = format!(
        "/api/projects/{}/activity_log/?scope=Insight&item_id=12",
        room.project
    );
    let log = room
        .server
        .get(&room.ben.cookie, &path)
        .await
        .expect(200)
        .body;
    let entry = &log["results"][0];
    assert_eq!(entry["activity"], "commented");
    assert_eq!(entry["detail"], json!({ "comment": comment["id"] }));
}

/// Assistants look for comments without knowing what they are about.
#[tokio::test]
async fn comments_are_found_without_their_thing() {
    let room = room().await;
    let first = room.write(&room.ann, about("The dip in March")).await;
    let mut answer = about("A release");
    answer["source_comment"] = first["id"].clone();
    room.write(&room.ben, answer).await;
    let other = json!({ "scope": "Dashboard", "item_id": "3", "content": "Nice" });
    room.write(&room.ann, other).await;
    let get = async |end: &str| {
        let path = format!("{}{end}", room.path);
        room.server.get(&room.ben.cookie, &path).await
    };
    let all = get("").await.expect(200).body;
    assert_eq!(contents(&all), ["The dip in March", "A release", "Nice"]);
    // The whole thread, whoever of it has the text.
    let found = get("?search=RELEASE").await.expect(200).body;
    assert_eq!(contents(&found), ["The dip in March", "A release"]);
    let id = first["id"].as_str().unwrap();
    let thread = get(&format!("?source_comment={id}")).await.expect(200).body;
    assert_eq!(contents(&thread), ["The dip in March", "A release"]);
    assert_eq!(get("count/").await.expect(200).body["count"], 3);
    let one = get(&format!("{id}/")).await.expect(200).body;
    assert_eq!(one["content"], "The dip in March");
    // Not for strangers, and not by the address of another project.
    let stranger = room.server.person().await;
    let path = format!("{}{id}/", room.path);
    room.server.get(&stranger.cookie, &path).await.expect(404);
    let (_, teams) = room.server.project(room.organization, false, 1).await;
    let path = format!("/api/projects/{}/comments/{id}/", teams[0]);
    room.server.get(&room.ann.cookie, &path).await.expect(404);
}
