//! Invites that someone who is signed in sees in the app.

use serde_json::{Value, json};
use uuid::Uuid;

use crate::support::{Person, Server};

const MINE: &str = "/api/users/@me/invites/";

async fn confirm(server: &Server, person: &Person) {
    let confirm = sqlx::query("UPDATE users SET email_verified_at = now() WHERE id = $1");
    let confirm = confirm.bind(person.id).execute(&server.pool);
    confirm.await.unwrap();
}

/// Its id.
async fn invite(server: &Server, organization: Uuid, host: &Person, email: &str) -> String {
    let path = format!("/api/organizations/{organization}/invites/");
    let body = json!({ "target_email": email, "level": 8 });
    let made = server.post(&host.cookie, &path, body).await.expect(201);
    made.body["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn an_invite_is_seen_and_accepted_in_the_app() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let host = server.member(organization, 15).await;
    let guest = server.member(server.organization().await, 15).await;
    let other = server.person().await;
    confirm(&server, &other).await;
    let id = invite(&server, organization, &host, &guest.email.to_uppercase()).await;

    // Nobody knows yet that the address is theirs.
    let mine = server.get(&guest.cookie, MINE).await.expect(200);
    assert_eq!(mine.body, json!([]));
    let path = format!("{MINE}{id}/");
    server
        .post(&guest.cookie, &path, Value::Null)
        .await
        .expect(404);

    confirm(&server, &guest).await;
    let mine = server.get(&guest.cookie, MINE).await.expect(200).body;
    assert_eq!((&mine[0]["id"], &mine[0]["level"]), (&json!(id), &json!(8)));
    assert_eq!(mine[0]["organization_id"], json!(organization));
    assert_eq!(server.get(&other.cookie, MINE).await.body, json!([]));
    server
        .post(&other.cookie, &path, Value::Null)
        .await
        .expect(404);
    server
        .call(&other.cookie, "DELETE", &path, Value::Null)
        .await
        .expect(404);

    server
        .post(&guest.cookie, &path, Value::Null)
        .await
        .expect(200);
    let me = server
        .get(&guest.cookie, "/api/users/@me/")
        .await
        .expect(200);
    assert_eq!(me.body["organization"]["id"], json!(organization));
    assert_eq!(me.body["organization"]["membership_level"], 8);
    // It works once.
    server
        .post(&guest.cookie, &path, Value::Null)
        .await
        .expect(404);
    assert_eq!(server.get(&guest.cookie, MINE).await.body, json!([]));
}

/// As with the link in the mail: the projects of the invite come with it, and others hear of it.
#[tokio::test]
async fn an_invite_that_is_accepted_in_the_app_gives_its_projects() {
    let server = Server::new(true).await;
    let organization = server.organization().await;
    let host = server.member(organization, 15).await;
    let guest = server.member(server.organization().await, 15).await;
    confirm(&server, &host).await;
    confirm(&server, &guest).await;
    // Nobody gets these mails without a choice.
    let on = json!({ "settings": { "notifications": { "member_joined": [organization] } } });
    server
        .call(&host.cookie, "PATCH", "/api/users/@me/", on)
        .await
        .expect(200);
    let (run, _) = server.project(organization, true, 1).await;
    let (read, _) = server.project(organization, true, 1).await;
    let (hidden, _) = server.project(organization, true, 1).await;
    let body = json!({
        "target_email": guest.email,
        "projects": [{ "id": run, "is_admin": true }, { "id": read }],
    });
    let path = format!("/api/organizations/{organization}/invites/");
    let made = server.post(&host.cookie, &path, body).await.expect(201);
    let path = format!("{MINE}{}/", made.body["id"].as_str().unwrap());
    server
        .post(&guest.cookie, &path, Value::Null)
        .await
        .expect(200);

    let theirs: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT project_id, is_admin FROM project_members
         WHERE organization_id = $1 AND user_id = $2 ORDER BY project_id",
    )
    .bind(organization)
    .bind(guest.id)
    .fetch_all(&server.pool)
    .await
    .unwrap();
    assert_eq!(theirs, [(run, true), (read, false)]);
    for (project, status) in [(run, 200), (read, 200), (hidden, 404)] {
        let path = format!("/api/projects/{project}/");
        server.get(&guest.cookie, &path).await.expect(status);
    }
    let detail: Value = sqlx::query_scalar(
        "SELECT detail FROM activity_log WHERE organization_id = $1 AND action = 'joined'",
    )
    .bind(organization)
    .fetch_one(&server.pool)
    .await
    .unwrap();
    assert_eq!(detail, json!({ "name": "Somebody", "level": 1 }));
    let mail = server.mail_to(&host.email).await;
    assert_eq!(
        mail.subject,
        format!("Somebody ({}) joined Acme", guest.email)
    );
}

#[tokio::test]
async fn an_invite_can_be_declined_and_ends() {
    let server = Server::new(false).await;
    let organization = server.organization().await;
    let host = server.member(organization, 15).await;
    let guest = server.person().await;
    confirm(&server, &guest).await;
    let id = invite(&server, organization, &host, &guest.email).await;
    let path = format!("{MINE}{id}/");
    server
        .call(&guest.cookie, "DELETE", &path, Value::Null)
        .await
        .expect(204);
    server
        .post(&guest.cookie, &path, Value::Null)
        .await
        .expect(404);

    let id = invite(&server, organization, &host, &guest.email).await;
    sqlx::query("UPDATE organization_invites SET expires_at = now() WHERE id = $1::uuid")
        .bind(&id)
        .execute(&server.pool)
        .await
        .unwrap();
    assert_eq!(server.get(&guest.cookie, MINE).await.body, json!([]));
    let path = format!("{MINE}{id}/");
    server
        .post(&guest.cookie, &path, Value::Null)
        .await
        .expect(404);
}
